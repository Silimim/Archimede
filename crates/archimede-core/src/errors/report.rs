//! `ErrorReport`: diagnosi strutturata di uno step fallito (§8.6), salvata anche come
//! Markdown accanto al log (`<data>/runs/<jobId>/<stepId>.report.md`) per essere letta
//! da una persona o passata ad Antigravity (Fase 5).
//!
//! Il report contiene tutto il necessario per capire l'accaduto senza rieseguire
//! (principio 4, §8.1): comando, exit code, durata, tentativi, stato del repository,
//! versioni degli strumenti, estratto del log e percorso del log completo.

use serde::{Deserialize, Serialize};
use specta::Type;

use super::OpError;

/// Righe di contesto prima e dopo la prima riga di errore nell'estratto.
const EXCERPT_BEFORE: usize = 10;
const EXCERPT_AFTER: usize = 30;
/// Righe dell'estratto quando non c'è una riga di errore riconoscibile.
const EXCERPT_TAIL: usize = 40;

/// Report di uno step fallito.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ErrorReport {
    /// Errore classificato.
    pub error: OpError,
    /// Nome leggibile del servizio, con il progetto (`Shop/api`).
    pub service: String,
    /// Titolo del job.
    pub job_title: String,
    /// Data e ora di inizio del job (testo già formattato, UTC).
    pub job_started: String,
    /// Durata dello step in millisecondi.
    pub duration_ms: Option<u64>,
    /// Tentativi eseguiti.
    pub attempts: u32,
    /// Percorso del repository.
    pub repo_path: String,
    /// Branch al momento dell'errore.
    pub branch: Option<String>,
    /// HEAD abbreviato.
    pub head: Option<String>,
    /// Modifiche non committate.
    pub dirty: Option<bool>,
    /// Strumenti e versioni (es. `git 2.51.2`, `windows`).
    pub tools: Vec<String>,
    /// Righe rilevanti del log (già redatte).
    pub excerpt: Vec<String>,
    /// Percorso del log completo.
    pub log_path: String,
}

impl ErrorReport {
    /// Il report in Markdown.
    pub fn to_markdown(&self) -> String {
        use std::fmt::Write as _;
        let mut md = String::new();
        let e = &self.error;
        let _ = writeln!(md, "# Errore: {} — {}", e.code, self.service);
        let _ = writeln!(md, "- Job: {} · {}", self.job_title, self.job_started);
        if let Some(command) = &e.command {
            let _ = writeln!(md, "- Comando: {command}");
        }
        let exit = e
            .exit_code
            .map_or_else(|| "—".to_owned(), |c| c.to_string());
        let duration = self.duration_ms.map_or_else(|| "—".to_owned(), format_ms);
        let _ = writeln!(
            md,
            "- Exit code: {exit} · Durata: {duration} · Tentativi: {}",
            self.attempts
        );
        let dirty = match self.dirty {
            Some(true) => "sì",
            Some(false) => "no",
            None => "—",
        };
        let _ = writeln!(
            md,
            "- Repo: {} · Branch: {} · HEAD: {} · Dirty: {dirty}",
            self.repo_path,
            self.branch.as_deref().unwrap_or("—"),
            self.head.as_deref().unwrap_or("—"),
        );
        if !self.tools.is_empty() {
            let _ = writeln!(md, "- Strumenti: {}", self.tools.join(", "));
        }
        let _ = writeln!(
            md,
            "- Categoria: {:?} · Ritentabile: {}",
            e.category,
            if e.retryable { "sì" } else { "no" }
        );

        let _ = writeln!(md, "\n## Diagnosi\n{}", capitalize(&e.message));
        if let Some(detail) = &e.detail {
            let _ = writeln!(
                md,
                "\nMessaggio dello strumento: `{}`",
                detail.replace('`', "'")
            );
        }
        let _ = writeln!(md, "\nSuggerimento: {}", e.suggestion);

        if let Some(location) = &e.location
            && (location.step.is_some() || location.line.is_some())
        {
            let _ = writeln!(md, "\n## Step fallito");
            let step = location.step.as_deref().unwrap_or("—");
            match location.file_line() {
                Some(at) => {
                    let _ = writeln!(md, "{step}   ({at})");
                }
                None => {
                    let _ = writeln!(md, "{step}");
                }
            }
        }

        let _ = writeln!(md, "\n## Estratto del log (righe rilevanti)");
        if self.excerpt.is_empty() {
            let _ = writeln!(md, "(nessun output)");
        } else {
            let fence = if self.excerpt.iter().any(|l| l.contains("```")) {
                "~~~~"
            } else {
                "```"
            };
            let _ = writeln!(md, "{fence}text");
            for line in &self.excerpt {
                let _ = writeln!(md, "{line}");
            }
            let _ = writeln!(md, "{fence}");
        }

        let located = e.location.as_ref().and_then(|l| {
            l.file.as_ref().map(|file| match l.line {
                Some(line) => format!("{file} (riga {line})"),
                None => file.clone(),
            })
        });
        if !e.files.is_empty() || located.is_some() {
            let _ = writeln!(md, "\n## File coinvolti");
            if let Some(located) = &located {
                let _ = writeln!(md, "- {located}");
            }
            for file in &e.files {
                if e.location.as_ref().and_then(|l| l.file.as_ref()) != Some(file) {
                    let _ = writeln!(md, "- {file}");
                }
            }
        }

        let _ = writeln!(md, "\n## Log completo\n{}", self.log_path);
        md
    }
}

/// Righe rilevanti del log: attorno alla prima riga di errore (`fatal:`, `error:`,
/// `ERROR`), altrimenti le ultime righe.
pub fn excerpt(lines: &[String]) -> Vec<String> {
    let first_error = lines.iter().position(|l| {
        let t = l.trim_start();
        t.starts_with("fatal:")
            || t.starts_with("error:")
            || t.starts_with("##[error]")
            || t.contains("ERROR")
    });
    match first_error {
        Some(i) => {
            let start = i.saturating_sub(EXCERPT_BEFORE);
            let end = (i + EXCERPT_AFTER).min(lines.len());
            lines[start..end].to_vec()
        }
        None => lines[lines.len().saturating_sub(EXCERPT_TAIL)..].to_vec(),
    }
}

/// Durata leggibile (`850 ms`, `1,2 s`, `2 min 5 s`).
pub fn format_ms(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        let tenths = ms / 100;
        format!("{},{} s", tenths / 10, tenths % 10)
    } else {
        format!("{} min {} s", ms / 60_000, (ms % 60_000) / 1000)
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errors::codes;

    fn report() -> ErrorReport {
        let mut error = OpError::new(codes::GIT_CHECKOUT_CONFLICT)
            .with_detail("Your local changes would be overwritten")
            .with_files(vec!["a.txt".into()]);
        error.command = Some("git switch develop".into());
        error.exit_code = Some(1);
        ErrorReport {
            error,
            service: "Shop/api".into(),
            job_title: "Cambio branch → develop · Shop".into(),
            job_started: "2026-12-10 14:32 UTC".into(),
            duration_ms: Some(1234),
            attempts: 1,
            repo_path: "C:\\Projects\\Shop\\api".into(),
            branch: Some("main".into()),
            head: Some("1a2b3c4".into()),
            dirty: Some(true),
            tools: vec!["git 2.51.2".into(), "windows".into()],
            excerpt: vec!["error: Your local changes…".into(), "\ta.txt".into()],
            log_path: "C:\\data\\runs\\j1\\s1.a1.log.gz".into(),
        }
    }

    #[test]
    fn markdown_has_all_sections() {
        let md = report().to_markdown();
        for needle in [
            "# Errore: GIT_CHECKOUT_CONFLICT — Shop/api",
            "- Job: Cambio branch → develop · Shop · 2026-12-10 14:32 UTC",
            "- Comando: git switch develop",
            "- Exit code: 1 · Durata: 1,2 s · Tentativi: 1",
            "Branch: main · HEAD: 1a2b3c4 · Dirty: sì",
            "## Diagnosi",
            "Suggerimento:",
            "## Estratto del log",
            "```text",
            "## File coinvolti\n- a.txt",
            "## Log completo\nC:\\data\\runs\\j1\\s1.a1.log.gz",
        ] {
            assert!(md.contains(needle), "manca «{needle}» in:\n{md}");
        }
    }

    #[test]
    fn markdown_shows_the_failed_step_and_line() {
        let mut r = report();
        r.error = OpError::new(codes::DOCKER_BUILD_STEP_FAILED).with_location(
            crate::errors::ErrorLocation {
                step: Some("#12 [build 5/7] RUN npm ci".into()),
                file: Some("Dockerfile".into()),
                line: Some(14),
            },
        );
        let md = r.to_markdown();
        assert!(md.contains("## Step fallito\n#12 [build 5/7] RUN npm ci   (Dockerfile:14)"));
        assert!(md.contains("## File coinvolti\n- Dockerfile (riga 14)"));
    }

    #[test]
    fn excerpt_centers_on_the_first_error() {
        let lines: Vec<String> = (0..100).map(|i| format!("riga {i}")).collect();
        assert_eq!(excerpt(&lines).len(), EXCERPT_TAIL);
        assert_eq!(excerpt(&lines)[0], "riga 60");

        let mut with_error = lines.clone();
        with_error[50] = "fatal: rotto".into();
        let ex = excerpt(&with_error);
        assert_eq!(ex[0], "riga 40");
        assert_eq!(ex.len(), EXCERPT_BEFORE + EXCERPT_AFTER);
        assert!(excerpt(&[]).is_empty());
    }

    #[test]
    fn durations_are_readable() {
        assert_eq!(format_ms(850), "850 ms");
        assert_eq!(format_ms(1234), "1,2 s");
        assert_eq!(format_ms(125_000), "2 min 5 s");
    }
}
