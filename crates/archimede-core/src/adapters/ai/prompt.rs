//! Template del prompt (§9.3) e schema dell'output strutturato.
//!
//! Il prompt non contiene il report: indica dove leggerlo (i file sono copiati in una
//! cartella della sessione, leggibile dall'agente). Così il prompt resta corto e il
//! contenuto dei log non passa negli argomenti del processo.

use std::fmt::Write as _;
use std::path::PathBuf;

use super::{AiDiagnosis, AiMode};

/// Schema JSON dell'output strutturato (`--json-schema`): la card del pannello AI.
pub const DIAGNOSIS_SCHEMA: &str = r#"{"type":"object","properties":{"rootCause":{"type":"string","description":"Causa radice del fallimento"},"files":{"type":"array","items":{"type":"string"},"description":"File coinvolti, relativi al repository (con la riga se nota)"},"proposedFix":{"type":"string","description":"Correzione proposta o, in modalità fix, modifiche fatte"},"confidence":{"type":"string","enum":["bassa","media","alta"]}},"required":["rootCause","files","proposedFix","confidence"]}"#;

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
