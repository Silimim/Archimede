//! Tipi di GitHub: risposte dell'API (solo i campi usati) e viste per la UI (§10).

use serde::{Deserialize, Serialize};
use specta::Type;

// --- Risposte dell'API (deserializzate, campi minimi) ----------------------------------

/// `GET /repos/{o}/{r}/actions/runs`.
#[derive(Debug, Clone, Deserialize)]
pub struct RunsPage {
    /// Run, dal più recente.
    #[serde(default)]
    pub workflow_runs: Vec<ApiRun>,
}

/// Un run di un workflow.
#[derive(Debug, Clone, Deserialize)]
pub struct ApiRun {
    /// Id.
    pub id: u64,
    /// Nome del workflow.
    pub name: Option<String>,
    /// Workflow.
    pub workflow_id: u64,
    /// Numero progressivo del run nel workflow.
    pub run_number: u64,
    /// Tentativo (riesecuzioni).
    pub run_attempt: Option<u32>,
    /// Evento che l'ha avviato (`push`, `pull_request`…).
    #[serde(default)]
    pub event: String,
    /// `queued`, `in_progress`, `completed`, `waiting`, `requested`, `pending`.
    pub status: Option<String>,
    /// `success`, `failure`, `cancelled`, `skipped`, `timed_out`, `action_required`,
    /// `neutral`, `stale`, `startup_failure`.
    pub conclusion: Option<String>,
    /// Commit.
    #[serde(default)]
    pub head_sha: String,
    /// Pagina del run.
    #[serde(default)]
    pub html_url: String,
    /// File del workflow (`.github/workflows/ci.yml`).
    pub path: Option<String>,
    /// Titolo (messaggio del commit o della PR).
    pub display_title: Option<String>,
    /// Creazione (ISO 8601).
    #[serde(default)]
    pub created_at: String,
    /// Ultimo aggiornamento (ISO 8601).
    #[serde(default)]
    pub updated_at: String,
}

/// `GET /repos/{o}/{r}/actions/runs/{id}/jobs`.
#[derive(Debug, Clone, Deserialize)]
pub struct JobsPage {
    /// Job del run.
    #[serde(default)]
    pub jobs: Vec<ApiJob>,
}

/// Un job di un run.
#[derive(Debug, Clone, Deserialize)]
pub struct ApiJob {
    /// Id.
    pub id: u64,
    /// Nome.
    #[serde(default)]
    pub name: String,
    /// Stato.
    #[serde(default)]
    pub status: String,
    /// Esito.
    pub conclusion: Option<String>,
    /// Pagina del job.
    pub html_url: Option<String>,
    /// Step.
    #[serde(default)]
    pub steps: Vec<ApiStep>,
}

/// Uno step di un job.
#[derive(Debug, Clone, Deserialize)]
pub struct ApiStep {
    /// Nome.
    #[serde(default)]
    pub name: String,
    /// Esito.
    pub conclusion: Option<String>,
    /// Numero.
    #[serde(default)]
    pub number: u32,
}

/// Una pull request (`GET /repos/{o}/{r}/pulls`).
#[derive(Debug, Clone, Deserialize)]
pub struct ApiPull {
    /// Numero.
    pub number: u64,
    /// Titolo.
    #[serde(default)]
    pub title: String,
    /// `open` / `closed`.
    #[serde(default)]
    pub state: String,
    /// Bozza.
    #[serde(default)]
    pub draft: bool,
    /// Pagina della PR.
    #[serde(default)]
    pub html_url: String,
    /// Autore.
    pub user: Option<ApiUser>,
    /// Branch di destinazione.
    pub base: Option<ApiRef>,
    /// Ultimo aggiornamento.
    #[serde(default)]
    pub updated_at: String,
}

/// Utente.
#[derive(Debug, Clone, Deserialize)]
pub struct ApiUser {
    /// Login.
    pub login: String,
}

/// Riferimento di una PR.
#[derive(Debug, Clone, Deserialize)]
pub struct ApiRef {
    /// Nome del branch.
    #[serde(rename = "ref")]
    pub name: String,
}

// --- Viste per la UI -------------------------------------------------------------------

/// Stato sintetico della CI di un branch (badge).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum CiState {
    /// Nessun run per il branch.
    None,
    /// In coda o in attesa.
    Queued,
    /// In esecuzione.
    Running,
    /// Tutti i workflow riusciti.
    Success,
    /// Almeno un workflow fallito.
    Failure,
    /// Ultimo run annullato.
    Cancelled,
    /// Saltato o neutro.
    Neutral,
}

impl CiState {
    /// Stato di un singolo run.
    pub fn of_run(status: Option<&str>, conclusion: Option<&str>) -> Self {
        match status.unwrap_or("completed") {
            "in_progress" => Self::Running,
            "queued" | "waiting" | "requested" | "pending" => Self::Queued,
            _ => match conclusion.unwrap_or("") {
                "success" => Self::Success,
                "failure" | "timed_out" | "startup_failure" => Self::Failure,
                "cancelled" => Self::Cancelled,
                "action_required" => Self::Queued,
                _ => Self::Neutral,
            },
        }
    }

    /// Precedenza nel badge di più workflow: un fallimento resta in primo piano.
    pub const fn weight(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Neutral => 1,
            Self::Success => 2,
            Self::Cancelled => 3,
            Self::Queued => 4,
            Self::Running => 5,
            Self::Failure => 6,
        }
    }

    /// In corso (polling più frequente).
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

/// L'ultimo run di un workflow sul branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CiRun {
    /// Id del run (testo: gli id superano 2^53 in futuro).
    pub id: String,
    /// Nome del workflow.
    pub workflow: String,
    /// File del workflow.
    pub path: Option<String>,
    /// Numero del run.
    pub number: u32,
    /// Tentativo.
    pub attempt: u32,
    /// Stato.
    pub state: CiState,
    /// Evento.
    pub event: String,
    /// Commit.
    pub head_sha: String,
    /// Titolo.
    pub title: Option<String>,
    /// Pagina del run.
    pub url: String,
    /// Creazione (ISO 8601).
    pub created_at: String,
    /// Ultimo aggiornamento (ISO 8601).
    pub updated_at: String,
}

/// Una pull request aperta dal branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestInfo {
    /// Numero.
    pub number: u32,
    /// Titolo.
    pub title: String,
    /// `open` / `draft`.
    pub state: String,
    /// Link.
    pub url: String,
    /// Autore.
    pub author: Option<String>,
    /// Branch di destinazione.
    pub base: Option<String>,
    /// Ultimo aggiornamento (ISO 8601).
    pub updated_at: String,
}

/// Problema nel leggere GitHub per un servizio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GithubIssue {
    /// Codice stabile (`GH_AUTH`, `GH_RATE_LIMIT`, …).
    pub code: String,
    /// Messaggio.
    pub message: String,
    /// Prossimo tentativo (ms dall'epoca), se programmato.
    pub retry_at: Option<f64>,
}

/// Stato GitHub di un servizio per il suo branch corrente.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GithubServiceStatus {
    /// Servizio.
    pub service_id: String,
    /// `owner/repo`.
    pub repo: String,
    /// Branch controllato.
    pub branch: String,
    /// Stato sintetico della CI.
    pub ci: CiState,
    /// Ultimo run di ogni workflow sul branch, dal più recente.
    pub runs: Vec<CiRun>,
    /// Il commit dell'ultimo run coincide con HEAD locale (`None` se non noto).
    pub head_matches: Option<bool>,
    /// Pull request aperte dal branch.
    pub pulls: Vec<PullRequestInfo>,
    /// Ultimo controllo riuscito (ms dall'epoca).
    pub checked_at: Option<f64>,
    /// Ultimo errore (lo stato precedente resta valido).
    pub issue: Option<GithubIssue>,
}

/// Limite di richieste dell'API (risorsa `core`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitInfo {
    /// Richieste per finestra.
    pub limit: u32,
    /// Richieste rimaste.
    pub remaining: u32,
    /// Richieste usate.
    pub used: u32,
    /// Fine della finestra (ms dall'epoca).
    pub reset_at: f64,
}

/// L'ultimo run di ogni workflow, dal più recente. `runs` arriva da GitHub già ordinato
/// dal più recente.
pub fn latest_per_workflow(runs: &[ApiRun]) -> Vec<CiRun> {
    let mut seen = std::collections::HashSet::new();
    runs.iter()
        .filter(|r| seen.insert(r.workflow_id))
        .map(|r| CiRun {
            id: r.id.to_string(),
            workflow: r
                .name
                .clone()
                .unwrap_or_else(|| format!("workflow {}", r.workflow_id)),
            path: r.path.clone(),
            number: u32::try_from(r.run_number).unwrap_or(u32::MAX),
            attempt: r.run_attempt.unwrap_or(1),
            state: CiState::of_run(r.status.as_deref(), r.conclusion.as_deref()),
            event: r.event.clone(),
            head_sha: r.head_sha.clone(),
            title: r.display_title.clone(),
            url: r.html_url.clone(),
            created_at: r.created_at.clone(),
            updated_at: r.updated_at.clone(),
        })
        .collect()
}

/// Stato sintetico di più workflow.
pub fn overall(runs: &[CiRun]) -> CiState {
    runs.iter()
        .map(|r| r.state)
        .max_by_key(|s| s.weight())
        .unwrap_or(CiState::None)
}

/// Pull request per la UI.
pub fn pulls_view(pulls: &[ApiPull]) -> Vec<PullRequestInfo> {
    pulls
        .iter()
        .filter(|p| p.state == "open")
        .map(|p| PullRequestInfo {
            number: u32::try_from(p.number).unwrap_or(u32::MAX),
            title: p.title.clone(),
            state: if p.draft { "draft" } else { "open" }.to_owned(),
            url: p.html_url.clone(),
            author: p.user.as_ref().map(|u| u.login.clone()),
            base: p.base.as_ref().map(|b| b.name.clone()),
            updated_at: p.updated_at.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: u64, workflow: u64, status: &str, conclusion: Option<&str>) -> ApiRun {
        ApiRun {
            id,
            name: Some(format!("wf{workflow}")),
            workflow_id: workflow,
            run_number: id,
            run_attempt: Some(1),
            event: "push".into(),
            status: Some(status.into()),
            conclusion: conclusion.map(Into::into),
            head_sha: format!("sha{id}"),
            html_url: format!("https://github.com/a/b/actions/runs/{id}"),
            path: Some(".github/workflows/ci.yml".into()),
            display_title: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn run_states() {
        assert_eq!(CiState::of_run(Some("in_progress"), None), CiState::Running);
        assert_eq!(CiState::of_run(Some("queued"), None), CiState::Queued);
        assert_eq!(
            CiState::of_run(Some("completed"), Some("timed_out")),
            CiState::Failure
        );
        assert_eq!(
            CiState::of_run(Some("completed"), Some("skipped")),
            CiState::Neutral
        );
        assert_eq!(
            CiState::of_run(Some("completed"), Some("success")),
            CiState::Success
        );
    }

    #[test]
    fn only_the_latest_run_of_each_workflow_counts() {
        // Il workflow 1 è fallito in passato ma l'ultimo run è riuscito.
        let runs = [
            run(30, 1, "completed", Some("success")),
            run(29, 2, "in_progress", None),
            run(20, 1, "completed", Some("failure")),
        ];
        let latest = latest_per_workflow(&runs);
        assert_eq!(latest.len(), 2);
        assert_eq!(latest[0].id, "30");
        assert_eq!(overall(&latest), CiState::Running);

        let failing = [
            run(31, 2, "completed", Some("failure")),
            run(30, 1, "in_progress", None),
        ];
        assert_eq!(overall(&latest_per_workflow(&failing)), CiState::Failure);
        assert_eq!(overall(&[]), CiState::None);
    }
}
