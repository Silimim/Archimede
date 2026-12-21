//! Messaggio di commit generato dall'AI per il push con commit (§7.2.1, §9).
//!
//! Non è un job: è una richiesta breve e in sola lettura, che la UI fa dal dialog del push
//! mentre l'utente scrive il messaggio. Per consumare poca quota:
//!
//! - il diff (rispetto a HEAD, con poche righe di contesto, redatto e limitato a
//!   [`COMMIT_DIFF_MAX_CHARS`]) è **nel prompt**: una sola risposta, nessuna lettura di
//!   file, nessun comando (`--settings` vieta tutto);
//! - il modello è quello scelto per i commit nelle impostazioni o, in automatico, il più
//!   leggero tra quelli che `agy models` offre ([`light_model`]: un Claude Haiku se c'è).
//!
//! I file che contengono di solito segreti (`.env`, chiavi, senza distinguere maiuscole e
//! minuscole) compaiono nel riepilogo ma non nel diff; dei file nuovi non si leggono mai i
//! link simbolici. I comandi git girano senza driver di diff esterni né `textconv`; i filtri
//! `clean` configurati nel repository possono comunque essere eseguiti da git. Il prompt intero resta entro
//! [`COMMIT_PROMPT_MAX_COST`]: oltre, si tolgono anteprime, diff ed elenchi.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use specta::Type;
use tokio_util::sync::CancellationToken;

use crate::adapters::ai::prompt::{
    COMMIT_DIFF_MAX_CHARS, COMMIT_PROMPT_MAX_COST, CommitPromptInput, build_commit_prompt,
    command_line_cost,
};
use crate::adapters::ai::{AiMode, AiOutput, AiRequest, AiRun, AiUsage};
use crate::adapters::git::cli::GitCli;
use crate::errors::{OpError, codes};
use crate::logs::{Redactor, Stream};
use crate::process::{self, LineSink, NullSink};

/// Tempo massimo predefinito della generazione.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
/// Albero vuoto di git (SHA-1): base del diff di un branch senza commit.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Tempo massimo dei comandi git di lettura.
const GIT_TIMEOUT: Duration = Duration::from_secs(30);
/// Lunghezza massima del riepilogo `--stat` nel prompt.
const STAT_MAX_CHARS: usize = 4_000;
/// File non tracciati elencati, e di quanti si mostra l'inizio del contenuto.
const UNTRACKED_LISTED: usize = 40;
const UNTRACKED_PREVIEWED: usize = 5;
/// Inizio di un file non tracciato: righe e byte, e dimensione massima del file.
const PREVIEW_LINES: usize = 30;
const PREVIEW_BYTES: usize = 1_500;
const PREVIEW_MAX_FILE: u64 = 64 * 1024;
/// File il cui contenuto non va mai all'AI (di solito contengono segreti).
const SECRET_GLOBS: [&str; 8] = [
    ".env",
    ".env.*",
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "id_rsa*",
    "id_ed25519*",
];

/// Opzioni della generazione.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitMessageOptions {
    /// Modello scelto per i commit; assente: il più leggero disponibile.
    #[serde(default)]
    pub model: Option<String>,
    /// Il commit comprenderà i file non tracciati.
    #[serde(default)]
    pub include_untracked: bool,
    /// Tempo massimo in secondi (assente: 120).
    #[serde(default)]
    pub timeout_secs: Option<u32>,
}

/// Messaggio proposto.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitMessageDraft {
    /// Messaggio completo (oggetto, riga vuota, corpo).
    pub message: String,
    /// Modello usato (assente: quello predefinito della CLI).
    pub model: Option<String>,
    /// Token usati.
    pub usage: Option<AiUsage>,
    /// Il diff mandato all'AI era tagliato (modifiche molto grandi).
    pub truncated: bool,
}

/// Le modifiche lette dal repository, pronte per il prompt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub input: CommitPromptInput,
    /// Nessuna modifica da committare.
    pub empty: bool,
}

/// Comando git di lettura: righe di stdout.
async fn git_lines(git: &GitCli, repo: &Path, args: &[&str]) -> Result<Vec<String>, OpError> {
    let spec = git
        .command(repo, args.iter().copied(), GIT_TIMEOUT)
        .capture_stdout();
    let out = process::run(&spec, Arc::new(NullSink), &CancellationToken::new())
        .await
        .map_err(|e| OpError::new(codes::PROCESS_SPAWN_FAILED).with_detail(e.to_string()))?;
    if out.end == process::ProcessEnd::TimedOut {
        return Err(OpError::new(codes::PROCESS_TIMEOUT));
    }
    if !out.success() {
        let mut err = crate::errors::git::classify(
            crate::errors::git::GitOp::Other,
            out.exit_code(),
            &out.tail,
        );
        err.command = Some(out.command.clone());
        return Err(err);
    }
    Ok(out.stdout)
}

/// Taglia un testo a `max` caratteri, a fine riga.
fn truncate_lines(text: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_owned(), false);
    }
    let mut out = String::new();
    for line in text.lines() {
        if out.chars().count() + line.chars().count() + 1 > max {
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, true)
}

fn is_secret_name(path: &str) -> bool {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    name == ".env"
        || name.starts_with(".env.")
        || [".pem", ".key", ".p12", ".pfx"]
            .iter()
            .any(|ext| name.ends_with(ext))
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
}

/// L'inizio di un file di testo piccolo (niente binari, niente segreti).
fn preview(repo: &Path, path: &str, redactor: &Redactor) -> Option<String> {
    if is_secret_name(path) {
        return None;
    }
    let full: PathBuf = repo.join(path);
    // `symlink_metadata`: di un link git committa il link, non il file a cui punta (che
    // potrebbe essere un segreto fuori dal repository).
    let meta = std::fs::symlink_metadata(&full).ok()?;
    if !meta.file_type().is_file() || meta.len() > PREVIEW_MAX_FILE {
        return None;
    }
    let bytes = std::fs::read(&full).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    let mut head = String::new();
    for line in text.lines().take(PREVIEW_LINES) {
        if head.len() + line.len() > PREVIEW_BYTES {
            break;
        }
        head.push_str(line);
        head.push('\n');
    }
    Some(redactor.redact(&head).into_owned())
}

/// Legge modifiche, file nuovi e ultimi commit del repository.
pub(crate) async fn collect(
    git: &GitCli,
    repo: &Path,
    service: &str,
    branch: Option<String>,
    unborn: bool,
    include_untracked: bool,
    redactor: &Redactor,
) -> Result<Changes, OpError> {
    let base = if unborn { EMPTY_TREE } else { "HEAD" };
    let excludes: Vec<String> = SECRET_GLOBS
        .iter()
        .map(|g| format!(":(exclude,glob,icase)**/{g}"))
        .collect();

    let stat = git_lines(
        git,
        repo,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--stat=120",
            base,
            "--",
        ],
    )
    .await?
    .join("\n");
    let mut diff_args = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "-U2",
        base,
        "--",
        ".",
    ];
    diff_args.extend(excludes.iter().map(String::as_str));
    let diff = git_lines(git, repo, &diff_args).await?.join("\n");
    let untracked = if include_untracked {
        git_lines(git, repo, &["ls-files", "--others", "--exclude-standard"]).await?
    } else {
        Vec::new()
    };
    let recent_subjects = if unborn {
        Vec::new()
    } else {
        git_lines(git, repo, &["log", "-n", "8", "--no-merges", "--format=%s"])
            .await
            .unwrap_or_default()
    };

    let empty = stat.trim().is_empty() && untracked.is_empty();
    let diff = redactor.redact(&diff).into_owned();
    let (diff, truncated) = truncate_lines(&diff, COMMIT_DIFF_MAX_CHARS);
    let (stat, _) = truncate_lines(&stat, STAT_MAX_CHARS);
    let untracked_more = untracked.len().saturating_sub(UNTRACKED_LISTED);
    let untracked = untracked
        .iter()
        .take(UNTRACKED_LISTED)
        .enumerate()
        .map(|(i, path)| {
            let head = (i < UNTRACKED_PREVIEWED)
                .then(|| preview(repo, path, redactor))
                .flatten();
            (path.clone(), head)
        })
        .collect();
    let mut input = CommitPromptInput {
        service: service.to_owned(),
        branch,
        stat,
        diff,
        truncated,
        untracked,
        untracked_more,
        recent_subjects: recent_subjects
            .into_iter()
            .map(|s| redactor.redact(&s).into_owned())
            .collect(),
    };
    fit_prompt(&mut input, COMMIT_PROMPT_MAX_COST);
    Ok(Changes { input, empty })
}

/// Riduce il prompt finché il suo costo sulla riga di comando sta in `max`: prima le
/// anteprime dei file nuovi (dall'ultima), poi metà del diff alla volta, poi l'elenco dei
/// file nuovi, il riepilogo e gli ultimi commit.
fn fit_prompt(input: &mut CommitPromptInput, max: usize) {
    while command_line_cost(&build_commit_prompt(input)) > max {
        if input
            .untracked
            .iter_mut()
            .rev()
            .any(|(_, head)| head.take().is_some())
        {
            continue;
        } else if !input.diff.is_empty() {
            let half = input.diff.chars().count() / 2;
            let (cut, _) = truncate_lines(&input.diff, half);
            input.diff = cut;
            input.truncated = true;
        } else if input.untracked.pop().is_some() {
            input.untracked_more += 1;
        } else if !input.stat.is_empty() {
            let half = input.stat.chars().count() / 2;
            input.stat = truncate_lines(&input.stat, half).0;
        } else if input.recent_subjects.pop().is_none() {
            // Restano solo le istruzioni: non c'è altro da togliere.
            break;
        }
    }
}

/// La richiesta per il provider: nessuna cartella leggibile, niente comandi, output
/// strutturato `subject`/`body`.
pub(crate) fn request(
    repo: &Path,
    changes: &Changes,
    model: Option<String>,
    timeout: Duration,
) -> AiRequest {
    AiRequest {
        mode: AiMode::Analyze,
        cwd: repo.to_path_buf(),
        repos: Vec::new(),
        read_dirs: Vec::new(),
        prompt: build_commit_prompt(&changes.input),
        model,
        timeout,
        conversation: None,
        output: AiOutput::CommitMessage,
        skip_permissions: false,
        raw_log: None,
    }
}

/// Il log della generazione va solo nei log di Archimede (livello debug).
struct TraceSink;

impl LineSink for TraceSink {
    fn line(&self, stream: Stream, text: &str) {
        tracing::debug!(?stream, "{text}");
    }
}

/// Dove scrive il provider durante la generazione.
pub(crate) fn run() -> AiRun {
    AiRun {
        log: Arc::new(TraceSink),
        cancel: CancellationToken::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_files_are_recognized() {
        for path in [".env", "app/.env.local", "certs/server.pem", "id_rsa.pub"] {
            assert!(is_secret_name(path), "{path}");
        }
        for path in ["src/env.rs", "README.md", "keys.ts"] {
            assert!(!is_secret_name(path), "{path}");
        }
    }

    #[test]
    fn the_whole_prompt_fits_the_command_line() {
        let line = format!("+{}\n", "x".repeat(70));
        let mut input = CommitPromptInput {
            service: "web".into(),
            stat: line.repeat(50),
            diff: line.repeat(400),
            untracked: (0..40)
                .map(|i| {
                    let path = format!("cartella/{}{i}.txt", "n".repeat(170));
                    (path, (i < 5).then(|| "\"testo\"\n".repeat(150)))
                })
                .collect(),
            recent_subjects: vec!["Aggiunge il supporto ai commit".into(); 8],
            ..CommitPromptInput::default()
        };
        assert!(command_line_cost(&build_commit_prompt(&input)) > COMMIT_PROMPT_MAX_COST);
        fit_prompt(&mut input, COMMIT_PROMPT_MAX_COST);
        assert!(command_line_cost(&build_commit_prompt(&input)) <= COMMIT_PROMPT_MAX_COST);
        assert!(input.truncated);
        // Le anteprime vanno via prima del diff.
        assert!(input.untracked.iter().all(|(_, head)| head.is_none()));

        let mut small = CommitPromptInput {
            service: "web".into(),
            diff: line.repeat(3),
            ..CommitPromptInput::default()
        };
        let before = small.clone();
        fit_prompt(&mut small, COMMIT_PROMPT_MAX_COST);
        assert_eq!(small, before);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_never_previewed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("segreto.txt"), "password").unwrap();
        std::os::unix::fs::symlink(dir.path().join("segreto.txt"), dir.path().join("note.txt"))
            .unwrap();
        let redactor = Redactor::default();
        assert_eq!(preview(dir.path(), "note.txt", &redactor), None);
        assert!(preview(dir.path(), "segreto.txt", &redactor).is_some());
    }

    #[test]
    fn long_text_is_cut_at_line_end() {
        let text = "aaaa\nbbbb\ncccc\n";
        assert_eq!(truncate_lines(text, 100), (text.to_owned(), false));
        let (cut, truncated) = truncate_lines(text, 11);
        assert!(truncated);
        assert_eq!(cut, "aaaa\nbbbb\n");
    }
}
