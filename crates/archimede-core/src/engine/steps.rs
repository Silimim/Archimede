//! Azioni degli step (salvate nel journal) e record di job e step.
//!
//! Un job è un DAG di step: ogni step dichiara gli step da cui dipende (es. nel rollback
//! "ripristina lo stash" dipende da "torna al branch di partenza"; nella Fase 4 "push"
//! dipenderà da "build"). Le nuove operazioni (Docker, AI) aggiungono varianti a
//! [`StepAction`] e un esecutore, senza toccare lo scheduler.

use serde::{Deserialize, Serialize};

use super::model::{
    ExecutionPolicy, Followups, JobStatus, JobSummary, Operation, OperationKind, Resource,
    ServiceRef, StepCounts, StepData, StepStatus, StepSummary,
};
use crate::errors::OpError;

/// Come passare a un branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SwitchMode {
    /// Il branch esiste in locale.
    Local,
    /// Il branch esiste solo sul remote: si crea il branch locale che lo traccia.
    Track {
        /// Remote.
        remote: String,
    },
    /// Il branch non esiste: lo si crea da `start_point` (branch di default).
    Create {
        /// Punto di partenza.
        start_point: String,
    },
    /// HEAD staccato su un commit (rollback di un servizio che partiva così).
    Detach {
        /// Commit.
        commit: String,
    },
}

/// Build arg di uno step di build. Il valore dei segreti non è mai qui: viene letto
/// dal keyring al momento dell'esecuzione (o ereditato dall'ambiente).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepBuildArg {
    /// Nome.
    pub name: String,
    /// Valore in chiaro (assente: segreto o ereditato dall'ambiente).
    pub value: Option<String>,
    /// Segreto.
    pub secret: bool,
}

/// Cosa fa uno step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum StepAction {
    /// `git fetch`.
    GitFetch,
    /// `git pull --no-rebase --ff-only`, con stash automatico facoltativo (messo da parte
    /// prima del pull e ripristinato subito dopo).
    GitPull {
        /// Messaggio dello stash automatico da creare se ci sono modifiche.
        #[serde(default)]
        stash: Option<String>,
    },
    /// `git add -A` (o `-u`) e `git commit -m <messaggio>` prima del push. Gli hook del
    /// repository restano attivi.
    GitCommit {
        /// Messaggio.
        message: String,
        /// Comprende i file non tracciati.
        include_untracked: bool,
        /// Branch visto dal preflight, lo stesso che il push pubblica: se HEAD si è spostato
        /// il commit non parte. Assente (job del journal precedenti): nessun controllo.
        #[serde(default)]
        branch: Option<String>,
    },
    /// `git push -- <remote> refs/heads/<source>:refs/heads/<branch>` (mai forzato).
    GitPush {
        /// Branch locale visto dal preflight: si pubblica quello anche se nel frattempo
        /// HEAD si è spostato (es. un cambio di branch tra commit e push). Assente (job
        /// del journal precedenti): `HEAD`.
        #[serde(default)]
        source: Option<String>,
        /// Remote.
        remote: String,
        /// Branch remoto.
        branch: String,
        /// Imposta il branch remoto come upstream (`--set-upstream`).
        set_upstream: bool,
    },
    /// Cambio branch, con stash automatico facoltativo.
    GitSwitch {
        /// Branch (o descrizione del commit per `Detach`).
        branch: String,
        /// Modalità.
        mode: SwitchMode,
        /// Messaggio dello stash automatico da creare se ci sono modifiche.
        stash: Option<String>,
    },
    /// Ripristino (`pop`) di uno stash automatico.
    GitRestoreStash {
        /// Messaggio dello stash.
        message: String,
    },
    /// `docker buildx build` di un target.
    DockerBuild {
        /// Progetto (chiave dei segreti nel keyring).
        project_id: String,
        /// Target.
        target: String,
        /// Dockerfile, relativo al repository.
        dockerfile: String,
        /// Contesto, relativo al repository.
        context: String,
        /// Riferimenti completi da produrre (`-t`).
        references: Vec<String>,
        /// Piattaforme.
        platforms: Vec<String>,
        /// Build arg.
        build_args: Vec<StepBuildArg>,
    },
    /// `docker push` dei riferimenti di un target.
    DockerPush {
        /// Target.
        target: String,
        /// Riferimenti completi da pubblicare.
        references: Vec<String>,
    },
    /// Sessione AI (i dettagli sono nell'operazione del job).
    AiSession {
        /// Analisi o fix.
        mode: crate::adapters::ai::AiMode,
        /// Servizi su cui lavora l'agente (stato `analyzing`).
        services: Vec<String>,
    },
    /// Scarta il fix di una sessione AI.
    AiDiscard {
        /// Sessione.
        session_id: String,
    },
    /// Scarica i log dei job falliti di uno o più run di GitHub Actions e fallisce con
    /// `GH_CI_FAILED` (l'errore diventa analizzabile come gli altri, Fase 6).
    GithubCi {
        /// Repository e run.
        import: Box<super::model::CiImport>,
    },
}

impl StepAction {
    /// Risorsa usata.
    pub fn resource(&self) -> Resource {
        match self {
            Self::DockerBuild { .. } => Resource::DockerBuild,
            Self::DockerPush { .. } => Resource::DockerPush,
            Self::AiSession { .. } => Resource::Ai,
            Self::GithubCi { .. } => Resource::Github,
            _ => Resource::Git,
        }
    }

    /// Lo step modifica il repository (accesso esclusivo) o lo legge soltanto (build:
    /// accesso condiviso con le altre build dello stesso repository). Il push non lo
    /// tocca.
    pub fn repo_access(&self) -> RepoAccess {
        match self {
            Self::DockerBuild { .. }
            | Self::AiSession {
                mode: crate::adapters::ai::AiMode::Analyze,
                ..
            } => RepoAccess::Shared,
            Self::DockerPush { .. } | Self::GithubCi { .. } => RepoAccess::None,
            _ => RepoAccess::Exclusive,
        }
    }

    /// Tipo di errore aperto prodotto da un fallimento (§8.7).
    pub fn slot(&self) -> &'static str {
        match self {
            Self::GitFetch => "git_fetch",
            Self::GitPull { .. } => "git_pull",
            Self::GitCommit { .. } => "git_commit",
            Self::GitPush { .. } => "git_push",
            Self::GitSwitch { .. } => "git_branch",
            Self::GitRestoreStash { .. } => "git_stash",
            Self::DockerBuild { .. } => "docker_build",
            Self::DockerPush { .. } => "docker_push",
            Self::AiSession { .. } | Self::AiDiscard { .. } => "ai",
            Self::GithubCi { .. } => "github_ci",
        }
    }

    /// Un fallimento apre un errore sul servizio (§8.7). Le sessioni AI no: il servizio
    /// ha già il suo errore, e l'esito della sessione si vede nel pannello AI.
    pub fn opens_errors(&self) -> bool {
        !matches!(self, Self::AiSession { .. } | Self::AiDiscard { .. })
    }

    /// Errori aperti chiusi da un successo: un pull riuscito chiude anche un fetch
    /// fallito (il pull fa anche il fetch).
    pub fn clears(&self) -> &'static [&'static str] {
        match self {
            Self::GitFetch => &["git_fetch"],
            Self::GitPull { .. } => &["git_fetch", "git_pull"],
            Self::GitCommit { .. } => &["git_commit"],
            Self::GitPush { .. } => &["git_push"],
            Self::GitSwitch { .. } => &["git_branch"],
            Self::GitRestoreStash { .. } => &["git_stash"],
            Self::DockerBuild { .. } => &["docker_build"],
            Self::DockerPush { .. } => &["docker_push"],
            Self::GithubCi { .. } => &["github_ci"],
            Self::AiSession { .. } | Self::AiDiscard { .. } => &[],
        }
    }
}

/// Accesso al repository richiesto da uno step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoAccess {
    /// Nessun altro step sullo stesso repository nel frattempo.
    Exclusive,
    /// Insieme ad altri step in sola lettura.
    Shared,
    /// Nessun vincolo.
    None,
}

/// Uno step nel journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRecord {
    /// Id (unico nel job: `s1`, `s2`…).
    pub id: String,
    /// Ordine.
    pub seq: u32,
    /// Servizio.
    pub service: ServiceRef,
    /// Descrizione.
    pub label: String,
    /// Azione.
    pub action: StepAction,
    /// Dipendenze.
    pub depends_on: Vec<String>,
    /// Stato.
    pub status: StepStatus,
    /// Tentativi.
    pub attempts: u32,
    /// Nota.
    pub note: Option<String>,
    /// Errore.
    pub error: Option<OpError>,
    /// Dati registrati.
    pub data: StepData,
    /// Inizio (ms).
    pub started_at: Option<i64>,
    /// Fine (ms).
    pub finished_at: Option<i64>,
}

/// Un job nel journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRecord {
    /// Id.
    pub id: String,
    /// Titolo.
    pub title: String,
    /// Nodo di partenza.
    pub node_id: Option<String>,
    /// Operazione.
    pub operation: Operation,
    /// Politica.
    pub policy: ExecutionPolicy,
    /// Stato.
    pub status: JobStatus,
    /// Job di origine.
    pub parent_id: Option<String>,
    /// Job collegati.
    pub followups: Followups,
    /// Creazione (ms).
    pub created_at: i64,
    /// Inizio (ms).
    pub started_at: Option<i64>,
    /// Fine (ms).
    pub finished_at: Option<i64>,
    /// Log eliminati dalla retention.
    pub logs_purged: bool,
    /// Step in ordine.
    pub steps: Vec<StepRecord>,
}

#[allow(clippy::cast_precision_loss)]
fn ms(v: i64) -> f64 {
    v as f64
}

impl JobRecord {
    /// Tipo dell'operazione.
    pub fn kind(&self) -> OperationKind {
        self.operation.kind()
    }

    /// Step per id.
    pub fn step(&self, id: &str) -> Option<&StepRecord> {
        self.steps.iter().find(|s| s.id == id)
    }

    /// Step per id (modificabile).
    pub fn step_mut(&mut self, id: &str) -> Option<&mut StepRecord> {
        self.steps.iter_mut().find(|s| s.id == id)
    }

    /// Conteggi per stato.
    pub fn counts(&self) -> StepCounts {
        let mut counts = StepCounts::default();
        for step in &self.steps {
            counts.add(step.status);
        }
        counts
    }

    /// Stash automatici creati e non ancora ripristinati.
    pub fn pending_stashes(&self) -> Vec<(&StepRecord, &str)> {
        self.steps
            .iter()
            .filter(|s| !s.data.stash_restored)
            .filter_map(|s| s.data.stash.as_deref().map(|m| (s, m)))
            .collect()
    }

    /// Servizi da riportare indietro con un rollback.
    pub fn rollback_candidates(&self) -> Vec<&StepRecord> {
        if self.kind() != OperationKind::SwitchBranch {
            return Vec::new();
        }
        self.steps
            .iter()
            .filter(|s| {
                (s.data.switched && (s.data.start_branch.is_some() || s.data.start_head.is_some()))
                    || (s.data.stash.is_some() && !s.data.stash_restored)
            })
            .collect()
    }

    /// Vista per la UI.
    pub fn summary(&self) -> JobSummary {
        let counts = self.counts();
        let terminal = self.status.is_terminal();
        let pending_stashes = u32::try_from(self.pending_stashes().len()).unwrap_or(u32::MAX);
        JobSummary {
            id: self.id.clone(),
            kind: self.kind(),
            title: self.title.clone(),
            node_id: self.node_id.clone(),
            status: self.status,
            policy: self.policy,
            parent_id: self.parent_id.clone(),
            created_at: ms(self.created_at),
            started_at: self.started_at.map(ms),
            finished_at: self.finished_at.map(ms),
            counts,
            steps: self
                .steps
                .iter()
                .map(|s| StepSummary {
                    id: s.id.clone(),
                    service: s.service.clone(),
                    label: s.label.clone(),
                    resource: s.action.resource(),
                    depends_on: s.depends_on.clone(),
                    status: s.status,
                    attempts: s.attempts,
                    note: s.note.clone(),
                    error: s.error.clone(),
                    data: s.data.clone(),
                    started_at: s.started_at.map(ms),
                    finished_at: s.finished_at.map(ms),
                })
                .collect(),
            followups: self.followups.clone(),
            // Un run di CI si riesegue da GitHub, non da qui.
            can_retry_failed: terminal
                && counts.failed > 0
                && self.kind() != OperationKind::GithubCi,
            can_resume: terminal
                && (counts.interrupted + counts.cancelled > 0)
                && self
                    .steps
                    .iter()
                    .any(|s| matches!(s.status, StepStatus::Interrupted | StepStatus::Cancelled)),
            can_rollback: terminal
                && self.followups.rollback.is_none()
                && !self.rollback_candidates().is_empty(),
            pending_stashes,
            logs_purged: self.logs_purged,
        }
    }
}
