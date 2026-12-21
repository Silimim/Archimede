//! Template del prompt (§9.3), del messaggio di commit e schemi dell'output strutturato.
//!
//! Il prompt dell'analisi non contiene il report: indica dove leggerlo (i file sono
//! copiati in una cartella della sessione, leggibile dall'agente). Così il prompt resta
//! corto e il contenuto dei log non passa negli argomenti del processo.
//!
//! Il prompt del messaggio di commit invece contiene il diff (già redatto e limitato):
//! una sola risposta, senza letture né altri turni, è ciò che consuma meno quota.

use std::fmt::Write as _;
use std::path::PathBuf;

use super::{AiDiagnosis, AiMode};

/// Schema JSON dell'output strutturato (`--json-schema`): la card del pannello AI.
pub const DIAGNOSIS_SCHEMA: &str = r#"{"type":"object","properties":{"rootCause":{"type":"string","description":"Causa radice del fallimento"},"files":{"type":"array","items":{"type":"string"},"description":"File coinvolti, relativi al repository (con la riga se nota)"},"proposedFix":{"type":"string","description":"Correzione proposta o, in modalità fix, modifiche fatte"},"confidence":{"type":"string","enum":["bassa","media","alta"]}},"required":["rootCause","files","proposedFix","confidence"]}"#;

/// Schema JSON del messaggio di commit (`--json-schema`).
pub const COMMIT_SCHEMA: &str = r#"{"type":"object","properties":{"subject":{"type":"string","description":"Oggetto del commit: una riga, al massimo 72 caratteri, all'imperativo, senza punto finale"},"body":{"type":"string","description":"Corpo facoltativo: cosa cambia e perché, righe di al massimo 72 caratteri; stringa vuota se l'oggetto basta"}},"required":["subject","body"]}"#;

/// Lunghezza massima del diff nel prompt del messaggio di commit (caratteri): il prompt
/// passa negli argomenti del processo (limite di Windows: 32 767 caratteri in tutto).
pub const COMMIT_DIFF_MAX_CHARS: usize = 14_000;

/// Costo massimo del prompt intero del messaggio di commit sulla riga di comando (vedi
/// [`command_line_cost`]): lascia spazio agli altri argomenti (impostazioni, schema,
/// percorsi) entro i 32 767 caratteri di Windows.
pub const COMMIT_PROMPT_MAX_COST: usize = 20_000;

/// Quanto occupa un argomento sulla riga di comando di Windows, per eccesso: unità UTF-16,
/// virgolette esterne e un carattere di escape per ogni `"` e `\`.
pub fn command_line_cost(arg: &str) -> usize {
    arg.encode_utf16().count() + 2 + arg.chars().filter(|c| matches!(c, '"' | '\\')).count()
}

/// Dati del prompt del messaggio di commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitPromptInput {
    /// Nome del servizio.
    pub service: String,
    /// Branch corrente.
    pub branch: Option<String>,
    /// `git diff --stat` di tutte le modifiche (anche quelle tagliate dal diff).
    pub stat: String,
    /// Diff (già redatto e limitato).
    pub diff: String,
    /// Il diff è stato tagliato.
    pub truncated: bool,
    /// File non tracciati che entreranno nel commit, con l'inizio del contenuto.
    pub untracked: Vec<(String, Option<String>)>,
    /// Altri file non tracciati, non elencati.
    pub untracked_more: usize,
    /// Oggetti degli ultimi commit (lingua e convenzioni del repository).
    pub recent_subjects: Vec<String>,
}

/// Il prompt per il messaggio di commit.
pub fn build_commit_prompt(input: &CommitPromptInput) -> String {
    let mut p = String::new();
    let _ = writeln!(
        p,
        "Scrivi il messaggio di commit per le modifiche qui sotto del servizio \"{}\"{}.",
        input.service,
        input
            .branch
            .as_deref()
            .map(|b| format!(" (branch {b})"))
            .unwrap_or_default()
    );
    p.push_str(
        "Non usare strumenti e non leggere file: tutto quello che serve è in questo messaggio. \
         Rispondi solo con l'oggetto JSON richiesto.\n",
    );
    p.push_str(
        "Regole: oggetto di una riga (al massimo 72 caratteri) che dice cosa cambia, senza \
         punto finale; corpo facoltativo e breve con il perché, vuoto se l'oggetto basta. \
         Non inventare modifiche che non vedi nel diff.\n",
    );
    if input.recent_subjects.is_empty() {
        p.push_str("Scrivi in italiano.\n");
    } else {
        p.push_str(
            "Usa la stessa lingua e le stesse convenzioni (prefissi, maiuscole, tempo dei \
             verbi) degli ultimi commit del repository:\n",
        );
        for subject in &input.recent_subjects {
            let _ = writeln!(p, "- {subject}");
        }
    }
    let _ = writeln!(
        p,
        "\nRiepilogo (git diff --stat):\n{}",
        input.stat.trim_end()
    );
    if !input.untracked.is_empty() || input.untracked_more > 0 {
        p.push_str("\nFile nuovi (non ancora tracciati):\n");
        for (path, head) in &input.untracked {
            match head {
                Some(head) => {
                    let _ = writeln!(p, "--- {path} (inizio)\n{}", head.trim_end());
                }
                None => {
                    let _ = writeln!(p, "--- {path}");
                }
            }
        }
    }
    if input.untracked_more > 0 {
        let _ = writeln!(p, "... e altri {} file nuovi", input.untracked_more);
    }
    if !input.diff.trim().is_empty() {
        let _ = writeln!(
            p,
            "\nDiff{}:\n{}",
            if input.truncated {
                " (tagliato: il riepilogo sopra elenca tutti i file)"
            } else {
                ""
            },
            input.diff.trim_end()
        );
    }
    p
}

/// Un errore da analizzare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptReport {
    /// `progetto/servizio`.
    pub service: String,
    /// Codice dell'errore (§8.3).
    pub code: String,
    /// Report Markdown (§8.6).
    pub report_path: PathBuf,
    /// Log completo (testo).
    pub log_path: Option<PathBuf>,
    /// Repository del servizio.
    pub repo_path: String,
}

/// Dati del prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptInput {
    /// Modalità.
    pub mode: AiMode,
    /// Nome del progetto.
    pub project: String,
    /// Errori (uno per l'analisi di un servizio, tutti quelli aperti per un progetto).
    pub reports: Vec<PromptReport>,
    /// Iterazione di un fix: le indicazioni dell'utente.
    pub feedback: Option<String>,
    /// Fix: la diagnosi dell'analisi da cui si parte.
    pub previous: Option<AiDiagnosis>,
}

/// Il prompt per la CLI.
pub fn build_prompt(input: &PromptInput) -> String {
    let mut p = String::new();
    if let Some(feedback) = input.feedback.as_deref() {
        p.push_str(
            "Prosegui la correzione della conversazione precedente sullo stesso branch di fix.\n",
        );
        let feedback = feedback.trim();
        if feedback.is_empty() {
            p.push_str("La correzione precedente non basta: rivedila e completala.\n");
        } else {
            let _ = writeln!(p, "Indicazioni dell'utente: {feedback}");
        }
    } else if let [report] = input.reports.as_slice() {
        let service = report.service.rsplit('/').next().unwrap_or(&report.service);
        let _ = writeln!(
            p,
            "Sei incaricato di analizzare un'operazione fallita nel servizio \"{service}\" del progetto \"{}\".",
            input.project
        );
        let _ = write!(
            p,
            "Il report completo è in: {} (leggilo per primo).",
            report.report_path.display()
        );
        if let Some(log) = &report.log_path {
            let _ = write!(p, " Il log completo è in: {}.", log.display());
        }
        p.push('\n');
    } else {
        let _ = writeln!(
            p,
            "Sei incaricato di analizzare {} operazioni fallite nel progetto \"{}\": cerca prima una causa comune (es. un'immagine base o una dipendenza condivisa).",
            input.reports.len(),
            input.project
        );
        p.push_str("Report da leggere per primi, uno per errore:\n");
        for report in &input.reports {
            let _ = write!(
                p,
                "- {} ({}), repository {}: report {}",
                report.service,
                report.code,
                report.repo_path,
                report.report_path.display()
            );
            if let Some(log) = &report.log_path {
                let _ = write!(p, ", log {}", log.display());
            }
            p.push('\n');
        }
    }
    if input.feedback.is_none()
        && let Some(previous) = &input.previous
    {
        let _ = writeln!(
            p,
            "Diagnosi dell'analisi precedente (verificala): causa radice: {}; correzione suggerita: {}.",
            previous.root_cause.trim(),
            previous.proposed_fix.trim()
        );
    }
    p.push_str(match input.mode {
        AiMode::Analyze => {
            "Obiettivo: individua la causa radice senza modificare file e senza eseguire comandi che cambiano lo stato.\n"
        }
        AiMode::Fix => {
            "Obiettivo: correggi il problema con la modifica minima e spiega cosa hai cambiato.\n"
        }
    });
    p.push_str(
        "Rispondi con: causa radice, file coinvolti, correzione, confidenza (bassa/media/alta).\n",
    );
    p.push_str("Non eseguire push, non modificare la configurazione git, non toccare file fuori dal repository.");
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(service: &str, code: &str) -> PromptReport {
        PromptReport {
            service: service.into(),
            code: code.into(),
            report_path: PathBuf::from("/dati/runs/j1/ai/report-1.md"),
            log_path: Some(PathBuf::from("/dati/runs/j1/ai/log-1.txt")),
            repo_path: "/ws/shop/api".into(),
        }
    }

    #[test]
    fn analysis_prompt_follows_the_template() {
        let prompt = build_prompt(&PromptInput {
            mode: AiMode::Analyze,
            project: "shop".into(),
            reports: vec![report("shop/api", "DOCKER_BUILD_STEP_FAILED")],
            feedback: None,
            previous: None,
        });
        assert_eq!(
            prompt,
            "Sei incaricato di analizzare un'operazione fallita nel servizio \"api\" del progetto \"shop\".\n\
             Il report completo è in: /dati/runs/j1/ai/report-1.md (leggilo per primo). Il log completo è in: /dati/runs/j1/ai/log-1.txt.\n\
             Obiettivo: individua la causa radice senza modificare file e senza eseguire comandi che cambiano lo stato.\n\
             Rispondi con: causa radice, file coinvolti, correzione, confidenza (bassa/media/alta).\n\
             Non eseguire push, non modificare la configurazione git, non toccare file fuori dal repository."
        );
    }

    #[test]
    fn fix_and_project_prompts() {
        let fix = build_prompt(&PromptInput {
            mode: AiMode::Fix,
            project: "shop".into(),
            reports: vec![report("shop/api", "X")],
            feedback: None,
            previous: None,
        });
        assert!(fix.contains("correggi il problema con la modifica minima"));
        assert!(fix.contains("Non eseguire push"));

        let project = build_prompt(&PromptInput {
            mode: AiMode::Analyze,
            project: "shop".into(),
            reports: vec![report("shop/api", "A"), report("shop/web", "B")],
            feedback: None,
            previous: None,
        });
        assert!(project.contains("analizzare 2 operazioni fallite nel progetto \"shop\""));
        assert!(project.contains("- shop/web (B), repository /ws/shop/api"));

        let again = build_prompt(&PromptInput {
            mode: AiMode::Fix,
            project: "shop".into(),
            reports: vec![report("shop/api", "A")],
            feedback: Some("usa la versione 20 di node".into()),
            previous: None,
        });
        assert!(again.starts_with("Prosegui la correzione"));
        assert!(again.contains("Indicazioni dell'utente: usa la versione 20 di node"));
    }

    #[test]
    fn schema_is_valid_json() {
        let v: serde_json::Value = serde_json::from_str(DIAGNOSIS_SCHEMA).unwrap();
        assert_eq!(v["required"].as_array().unwrap().len(), 4);
    }
}
