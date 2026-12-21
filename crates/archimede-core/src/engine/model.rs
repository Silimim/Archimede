//! Tipi dell'Operation Engine: richieste, piani (preflight), job, step e stato esposto
//! alla UI.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::adapters::ai::{AiMode, AiOptions};
use crate::errors::OpError;

/// Stato di un job (§8.1: ogni job termina con un esito esplicito).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// In esecuzione (alcuni step possono essere in coda).
    Running,
    /// Tutti gli step riusciti (o saltati per politica).
    Succeeded,
    /// Nessuno step riuscito.
    Failed,
    /// Alcuni step riusciti, altri falliti.
    PartiallyFailed,
    /// Annullato dall'utente.
    Cancelled,
    /// L'app si è chiusa (o è andata in crash) mentre il job era in corso.
    Interrupted,
}

impl JobStatus {
    /// Il job è concluso.
    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::Running)
    }
}

/// Stato di uno step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    /// In attesa delle dipendenze.
    Pending,
    /// In coda per una risorsa (semaforo o repository occupato).
    Queued,
    /// In esecuzione.
    Running,
    /// In attesa del prossimo tentativo (errore transitorio).
    Retrying,
    /// Riuscito.
    Succeeded,
    /// Fallito.
    Failed,
    /// Saltato (politica, dipendenza fallita, niente da fare).
    Skipped,
    /// Annullato (dall'utente o da "fail fast").
    Cancelled,
    /// Interrotto dalla chiusura dell'app.
    Interrupted,
}

impl StepStatus {
    /// Lo step è concluso.
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Skipped | Self::Cancelled | Self::Interrupted
        )
    }

    /// Lo step sta occupando o aspettando una risorsa.
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Retrying)
    }
}

/// Politica di esecuzione multi-servizio (§7.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionPolicy {
    /// Esegue tutto e raccoglie tutti i fallimenti.
    ContinueOnError,
    /// Al primo errore annulla gli step non ancora partiti.
    FailFast,
    /// Preflight rigoroso (un solo problema blocca tutto), fail fast e rollback offerto
    /// (o automatico, se richiesto) se qualcosa fallisce.
    AllOrNothing,
}

/// Risorsa limitata da un semaforo (§11.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Resource {
    /// Comandi git.
    Git,
    /// Build Docker (Fase 4).
    DockerBuild,
    /// Push Docker (Fase 4).
    DockerPush,
    /// Analisi AI (Fase 5).
    Ai,
    /// API di GitHub (Fase 6: log dei run di CI falliti).
    Github,
}

/// Cosa fare con un servizio con modifiche non committate (§7.1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum DirtyPolicy {
    /// Il servizio blocca l'operazione (`GIT_DIRTY_WORKTREE`).
    #[default]
    Block,
    /// Stash automatico `archimede:auto:<jobId>`, ripristinabile.
    Stash,
    /// Il servizio viene saltato.
    Skip,
    /// Si procede: git rifiuta da solo se le modifiche sarebbero sovrascritte.
    Proceed,
}

/// Cosa fare dove il branch richiesto non esiste (§7.1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MissingBranchPolicy {
    /// Il servizio viene saltato.
    #[default]
    Skip,
    /// Il branch viene creato dal branch di default del repository.
    CreateFromDefault,
    /// L'intera operazione viene annullata prima di toccare qualcosa.
    Abort,
}

/// Tipo di operazione (per titoli, icone e regole della UI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    /// `git fetch`.
    Fetch,
    /// `git pull --ff-only`.
    Pull,
    /// `git push` dei commit locali sul branch remoto (mai forzato), con commit
    /// facoltativo delle modifiche.
    GitPush,
    /// Cambio branch.
    SwitchBranch,
    /// Ritorno ai branch di partenza di un cambio branch.
    Rollback,
    /// Ripristino degli stash automatici.
    RestoreStashes,
    /// Build delle immagini Docker.
    DockerBuild,
    /// Push delle immagini già costruite.
    DockerPush,
    /// Build e push (il push di un'immagine parte appena la sua build riesce).
    DockerBuildPush,
    /// Analisi AI di uno o più errori (Fase 5).
    AiAnalyze,
    /// Fix proposto dall'AI su un branch dedicato.
    AiFix,
    /// Scarta un fix: ritorno al branch di partenza, branch di fix eliminato.
    AiDiscard,
    /// Run di GitHub Actions fallito, importato come errore (Fase 6).
    GithubCi,
}

/// Cosa fare con le immagini Docker (§7.3, §7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum DockerMode {
    /// Solo build.
    Build,
    /// Solo push delle immagini già costruite per il commit corrente.
    Push,
    /// Build, poi push di ogni immagine appena la sua build riesce.
    BuildPush,
}

impl DockerMode {
    /// Comprende la build.
    pub const fn builds(self) -> bool {
        matches!(self, Self::Build | Self::BuildPush)
    }

    /// Comprende il push.
    pub const fn pushes(self) -> bool {
        matches!(self, Self::Push | Self::BuildPush)
    }

    /// Nome dell'operazione.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Build => "Build",
            Self::Push => "Push",
            Self::BuildPush => "Build & push",
        }
    }
}

/// Servizio su cui opera uno step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceRef {
    /// Id del servizio (path normalizzato).
    pub id: String,
    /// Nome mostrato.
    pub name: String,
    /// Percorso del repository.
    pub path: String,
    /// Nome del progetto.
    pub project: String,
}

/// Un nodo risolto nei servizi discendenti.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedNode {
    /// Nome del nodo (per i titoli).
    pub label: String,
    /// Servizi discendenti.
    pub services: Vec<ServiceRef>,
}

/// Risolve un nodo dell'albero nei suoi servizi (implementato dal workspace).
pub trait ServiceResolver: Send + Sync {
    /// Servizi discendenti del nodo.
    ///
    /// # Errors
    ///
    /// `NODE_NOT_FOUND` se il nodo non esiste.
    fn resolve(&self, node_id: &str) -> crate::Result<ResolvedNode>;

    /// Target Docker dei servizi, con le impostazioni effettive del loro progetto (Fase
    /// 4). Un servizio senza target o non più presente non compare.
    fn docker_services(&self, services: &[ServiceRef]) -> Vec<crate::model::DockerServiceInfo> {
        let _ = services;
        Vec::new()
    }
}

/// Messaggio del commit di un servizio (push con commit).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceCommitMessage {
    /// Servizio.
    pub service_id: String,
    /// Messaggio (oggetto, riga vuota, corpo).
    pub message: String,
}

/// Commit delle modifiche prima del push (§7.2.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitOptions {
    /// Messaggio per ogni servizio con modifiche (un servizio con modifiche e senza
    /// messaggio è bloccato dal preflight: `GIT_COMMIT_MESSAGE_MISSING`).
    #[serde(default)]
    pub messages: Vec<ServiceCommitMessage>,
    /// Comprende i file non tracciati (`git add -A`); altrimenti solo le modifiche ai
    /// file già tracciati (`git add -u`).
    #[serde(default)]
    pub include_untracked: bool,
}

impl CommitOptions {
    /// Il messaggio del servizio, se non vuoto.
    pub fn message_for(&self, service_id: &str) -> Option<&str> {
        self.messages
            .iter()
            .find(|m| m.service_id == service_id)
            .map(|m| m.message.trim())
            .filter(|m| !m.is_empty())
    }
}

/// Ritorno di un servizio al suo stato di partenza.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RollbackTarget {
    /// Servizio.
    pub service_id: String,
    /// Branch di partenza (assente se si partiva da un HEAD staccato).
    pub branch: Option<String>,
    /// Commit di partenza (per un HEAD staccato).
    pub head: Option<String>,
    /// Si deve tornare indietro (il cambio è avvenuto).
    pub switch_back: bool,
    /// Stash automatico da ripristinare.
    pub stash: Option<String>,
}

/// Operazione con i parametri risolti (salvata nel journal: "riprova" e "riprendi" la
/// ripianificano sugli stessi servizi).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Operation {
    /// `git fetch`.
    Fetch,
    /// `git pull --ff-only`.
    Pull {
        /// Politica per le modifiche non committate.
        dirty: DirtyPolicy,
    },
    /// `git push` del branch corrente (mai forzato), con commit facoltativo delle
    /// modifiche prima del push.
    Push {
        /// Senza upstream: push sul remote predefinito impostandolo come upstream.
        set_upstream: bool,
        /// Commit delle modifiche prima del push (assente nei job precedenti).
        #[serde(default)]
        commit: Option<CommitOptions>,
    },
    /// Cambio branch.
    SwitchBranch {
        /// Branch di destinazione.
        branch: String,
        /// Politica per il branch mancante.
        missing: MissingBranchPolicy,
        /// Politica per le modifiche non committate.
        dirty: DirtyPolicy,
        /// Rollback automatico se qualcosa fallisce.
        auto_rollback: bool,
    },
    /// Ritorno ai branch di partenza.
    Rollback {
        /// Job di cambio branch da annullare.
        source_job: String,
        /// Cosa ripristinare per servizio.
        targets: Vec<RollbackTarget>,
    },
    /// Ripristino degli stash automatici.
    RestoreStashes {
        /// Job che ha creato gli stash.
        source_job: String,
        /// `(servizio, messaggio dello stash)`.
        targets: Vec<RollbackTarget>,
    },
    /// Build e/o push delle immagini Docker.
    Docker {
        /// Cosa fare.
        mode: DockerMode,
    },
    /// Sessione AI (analisi o fix, §9.2).
    Ai {
        /// Cosa chiedere all'agente.
        spec: Box<crate::engine::ai_session::AiJobSpec>,
    },
    /// Scarta il fix di una sessione AI.
    AiDiscard {
        /// Sessione.
        session_id: String,
    },
    /// Importa i run di CI falliti di un branch come errore `GH_CI_FAILED` (Fase 6).
    GithubCi {
        /// Repository e run falliti.
        import: Box<CiImport>,
    },
}

/// Run di GitHub Actions falliti da importare (salvati nel journal).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CiImport {
    /// Proprietario del repository.
    pub owner: String,
    /// Repository.
    pub repo: String,
    /// Branch.
    pub branch: String,
    /// HEAD locale al momento del controllo.
    pub local_head: Option<String>,
    /// Ultimi run falliti (uno per workflow).
    pub runs: Vec<crate::adapters::github::model::CiRun>,
}

impl Operation {
    /// Tipo dell'operazione.
    pub fn kind(&self) -> OperationKind {
        match self {
            Self::Fetch => OperationKind::Fetch,
            Self::Pull { .. } => OperationKind::Pull,
            Self::Push { .. } => OperationKind::GitPush,
            Self::SwitchBranch { .. } => OperationKind::SwitchBranch,
            Self::Rollback { .. } => OperationKind::Rollback,
            Self::RestoreStashes { .. } => OperationKind::RestoreStashes,
            Self::Docker { mode } => match mode {
                DockerMode::Build => OperationKind::DockerBuild,
                DockerMode::Push => OperationKind::DockerPush,
                DockerMode::BuildPush => OperationKind::DockerBuildPush,
            },
            Self::Ai { spec } => match spec.mode {
                AiMode::Analyze => OperationKind::AiAnalyze,
                AiMode::Fix => OperationKind::AiFix,
            },
            Self::AiDiscard { .. } => OperationKind::AiDiscard,
            Self::GithubCi { .. } => OperationKind::GithubCi,
        }
    }

    /// Politica predefinita (§7.5).
    pub fn default_policy(&self) -> ExecutionPolicy {
        match self {
            Self::SwitchBranch { .. } => ExecutionPolicy::AllOrNothing,
            _ => ExecutionPolicy::ContinueOnError,
        }
    }
}

/// Richiesta della UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum JobRequest {
    /// Fetch di tutti i servizi del nodo.
    Fetch {
        /// Nodo (gruppo, progetto o servizio).
        node_id: String,
        /// Politica (default: continua sugli errori).
        policy: Option<ExecutionPolicy>,
    },
    /// Pull fast-forward di tutti i servizi del nodo.
    Pull {
        /// Nodo.
        node_id: String,
        /// Modifiche non committate.
        dirty: DirtyPolicy,
        /// Politica (default: continua sugli errori).
        policy: Option<ExecutionPolicy>,
    },
    /// Push dei commit locali del branch corrente di tutti i servizi del nodo.
    Push {
        /// Nodo.
        node_id: String,
        /// Senza upstream: push sul remote predefinito impostandolo come upstream.
        set_upstream: bool,
        /// Commit delle modifiche prima del push (assente: solo i commit esistenti).
        #[serde(default)]
        commit: Option<CommitOptions>,
        /// Politica (default: continua sugli errori).
        policy: Option<ExecutionPolicy>,
    },
    /// Cambio branch.
    SwitchBranch {
        /// Nodo.
        node_id: String,
        /// Branch di destinazione.
        branch: String,
        /// Branch mancante.
        missing: MissingBranchPolicy,
        /// Modifiche non committate.
        dirty: DirtyPolicy,
        /// Rollback automatico se qualcosa fallisce.
        auto_rollback: bool,
        /// Politica (default: tutto o niente).
        policy: Option<ExecutionPolicy>,
    },
    /// Riprova solo gli step falliti di un job.
    RetryFailed {
        /// Job di origine.
        job_id: String,
    },
    /// Riprende gli step non completati di un job interrotto o annullato.
    Resume {
        /// Job di origine.
        job_id: String,
    },
    /// Riporta i servizi al branch di partenza e ripristina gli stash.
    Rollback {
        /// Job di cambio branch.
        job_id: String,
    },
    /// Ripristina soltanto gli stash automatici.
    RestoreStashes {
        /// Job che li ha creati.
        job_id: String,
    },
    /// Build e/o push delle immagini Docker dei servizi del nodo.
    Docker {
        /// Nodo.
        node_id: String,
        /// Cosa fare.
        mode: DockerMode,
        /// Politica (default: continua sugli errori).
        policy: Option<ExecutionPolicy>,
    },
    /// Analisi AI dell'errore di uno step fallito (sola lettura).
    AiAnalyze {
        /// Job fallito.
        job_id: String,
        /// Step fallito.
        step_id: String,
        /// Modello, timeout, permessi.
        options: AiOptions,
    },
    /// Analisi AI di tutti gli errori aperti dei servizi di un nodo, in una sessione.
    AiAnalyzeNode {
        /// Nodo (progetto o gruppo; un servizio equivale a un'analisi singola).
        node_id: String,
        /// Modello, timeout, permessi.
        options: AiOptions,
    },
    /// Fix proposto dall'AI su `archimede/fix-<jobId>`, a partire da un'analisi.
    AiFix {
        /// Sessione di analisi (di un solo servizio).
        session_id: String,
        /// Modifiche non committate: blocca (default) o stash automatico confermato.
        dirty: DirtyPolicy,
        /// Modello, timeout, permessi.
        options: AiOptions,
    },
    /// Nuova iterazione di un fix (stessa conversazione, stesso branch).
    AiIterate {
        /// Sessione di fix.
        session_id: String,
        /// Indicazioni per l'agente.
        feedback: String,
        /// Modello, timeout, permessi.
        options: AiOptions,
    },
    /// Scarta un fix: torna al branch di partenza, elimina il branch di fix e ripristina
    /// lo stash automatico.
    AiDiscard {
        /// Sessione di fix.
        session_id: String,
    },
}

/// Esito di un controllo preliminare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    /// Superato.
    Pass,
    /// Non bloccante (gestito da una politica).
    Warn,
    /// Bloccante.
    Fail,
}

/// Un controllo preliminare su un servizio (§8.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PreflightCheck {
    /// Identificativo stabile (`git`, `repo`, `operation`, `lock`, `worktree`, `branch`,
    /// `upstream`, `remote`).
    pub id: String,
    /// Esito.
    pub status: CheckStatus,
    /// Descrizione leggibile.
    pub message: String,
}

/// Esito pianificato per un servizio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PlannedOutcome {
    /// Verrà eseguito.
    Run {
        /// Cosa verrà fatto.
        description: String,
    },
    /// Già a posto: niente da fare.
    Noop {
        /// Perché.
        reason: String,
    },
    /// Saltato per politica.
    Skip {
        /// Perché.
        reason: String,
    },
    /// Bloccato da un controllo preliminare.
    Fail {
        /// Errore.
        error: OpError,
    },
}

/// Un'immagine Docker nel piano (anteprima del dialog).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlannedImage {
    /// Target.
    pub target: String,
    /// Dockerfile, relativo al repository.
    pub dockerfile: String,
    /// Contesto, relativo al repository.
    pub context: String,
    /// Riferimenti completi prodotti (`registry/immagine:tag`).
    pub references: Vec<String>,
    /// Piattaforme (vuoto: quella del daemon).
    pub platforms: Vec<String>,
    /// Target costruiti prima di questo (`servizio/target`).
    pub after: Vec<String>,
}

/// Commit previsto per un servizio (push con commit).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlannedCommit {
    /// File che entreranno nel commit (i primi 50).
    pub files: Vec<String>,
    /// Numero totale di file.
    pub total: u32,
    /// File non tracciati rimasti fuori (senza «includi i non tracciati»).
    pub untracked_excluded: u32,
}

/// Piano per un servizio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServicePlan {
    /// Servizio.
    pub service: ServiceRef,
    /// Branch corrente.
    pub current_branch: Option<String>,
    /// Modifiche non committate.
    pub dirty: Option<bool>,
    /// Verrà creato uno stash automatico.
    pub will_stash: bool,
    /// Controlli eseguiti.
    pub checks: Vec<PreflightCheck>,
    /// Immagini Docker (solo per build e push).
    #[serde(default)]
    pub images: Vec<PlannedImage>,
    /// Commit da creare prima del push (anche se manca ancora il messaggio).
    #[serde(default)]
    pub commit: Option<PlannedCommit>,
    /// Esito previsto.
    pub outcome: PlannedOutcome,
}

/// Anteprima di un job con l'esito dei controlli preliminari (§6.2, §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct JobPlan {
    /// Tipo.
    pub kind: OperationKind,
    /// Titolo del job.
    pub title: String,
    /// Politica di esecuzione.
    pub policy: ExecutionPolicy,
    /// Piano per servizio.
    pub services: Vec<ServicePlan>,
    /// Controlli comuni a tutti i servizi (es. daemon Docker, buildx, spazio su disco).
    #[serde(default)]
    pub checks: Vec<PreflightCheck>,
    /// Avvisi sul piano (es. dipendenze circolari tra le build).
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Servizi che verranno eseguiti.
    pub runnable: u32,
    /// Il job non può partire: il motivo (es. preflight fallito con "tutto o niente").
    pub blocked: Option<String>,
}

/// Dati registrati da uno step durante l'esecuzione (servono a rollback e ripristino).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StepData {
    /// Branch prima dello step.
    pub start_branch: Option<String>,
    /// HEAD prima dello step.
    pub start_head: Option<String>,
    /// Il cambio di branch è avvenuto.
    pub switched: bool,
    /// Messaggio dello stash automatico creato (ancora da ripristinare).
    pub stash: Option<String>,
    /// Lo stash è già stato ripristinato.
    pub stash_restored: bool,
    /// Immagini pubblicate dal push (riferimenti completi).
    #[serde(default)]
    pub pushed: Vec<String>,
    /// Digest dell'immagine pubblicata.
    #[serde(default)]
    pub digest: Option<String>,
    /// Step non eseguito perché la sua dipendenza (questo step) non è riuscita.
    #[serde(default)]
    pub blocked_by: Option<String>,
}

/// Uno step come lo vede la UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StepSummary {
    /// Id dello step (unico nel job).
    pub id: String,
    /// Servizio.
    pub service: ServiceRef,
    /// Descrizione.
    pub label: String,
    /// Risorsa.
    pub resource: Resource,
    /// Step da cui dipende.
    pub depends_on: Vec<String>,
    /// Stato.
    pub status: StepStatus,
    /// Tentativi eseguiti.
    pub attempts: u32,
    /// Nota sull'esito (es. "già aggiornato", "riuscito al 2° tentativo").
    pub note: Option<String>,
    /// Errore, se fallito.
    pub error: Option<OpError>,
    /// Dati registrati.
    pub data: StepData,
    /// Inizio (ms dall'epoca).
    pub started_at: Option<f64>,
    /// Fine (ms dall'epoca).
    pub finished_at: Option<f64>,
}

/// Numero di step per stato.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StepCounts {
    /// In attesa.
    pub pending: u32,
    /// In coda.
    pub queued: u32,
    /// In esecuzione.
    pub running: u32,
    /// In attesa di un nuovo tentativo.
    pub retrying: u32,
    /// Riusciti.
    pub succeeded: u32,
    /// Falliti.
    pub failed: u32,
    /// Saltati.
    pub skipped: u32,
    /// Annullati.
    pub cancelled: u32,
    /// Interrotti.
    pub interrupted: u32,
}

impl StepCounts {
    /// Aggiunge uno step.
    pub fn add(&mut self, status: StepStatus) {
        let slot = match status {
            StepStatus::Pending => &mut self.pending,
            StepStatus::Queued => &mut self.queued,
            StepStatus::Running => &mut self.running,
            StepStatus::Retrying => &mut self.retrying,
            StepStatus::Succeeded => &mut self.succeeded,
            StepStatus::Failed => &mut self.failed,
            StepStatus::Skipped => &mut self.skipped,
            StepStatus::Cancelled => &mut self.cancelled,
            StepStatus::Interrupted => &mut self.interrupted,
        };
        *slot += 1;
    }

    /// Step conclusi.
    pub fn done(&self) -> u32 {
        self.succeeded + self.failed + self.skipped + self.cancelled + self.interrupted
    }

    /// Step totali.
    pub fn total(&self) -> u32 {
        self.done() + self.pending + self.queued + self.running + self.retrying
    }
}

/// Job successivi collegati (rollback, ripristino stash).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Followups {
    /// Job di rollback avviato da questo job.
    pub rollback: Option<String>,
    /// Job di ripristino degli stash avviato da questo job.
    pub restore_stashes: Option<String>,
}

/// Un job come lo vede la UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct JobSummary {
    /// Id.
    pub id: String,
    /// Tipo.
    pub kind: OperationKind,
    /// Titolo.
    pub title: String,
    /// Nodo da cui è partito.
    pub node_id: Option<String>,
    /// Stato.
    pub status: JobStatus,
    /// Politica.
    pub policy: ExecutionPolicy,
    /// Job di origine (riprova, riprendi, rollback).
    pub parent_id: Option<String>,
    /// Creazione (ms dall'epoca).
    pub created_at: f64,
    /// Inizio.
    pub started_at: Option<f64>,
    /// Fine.
    pub finished_at: Option<f64>,
    /// Step per stato.
    pub counts: StepCounts,
    /// Step.
    pub steps: Vec<StepSummary>,
    /// Job collegati.
    pub followups: Followups,
    /// Ci sono step falliti da riprovare.
    pub can_retry_failed: bool,
    /// Ci sono step non completati da riprendere.
    pub can_resume: bool,
    /// È possibile tornare ai branch di partenza.
    pub can_rollback: bool,
    /// Stash automatici ancora da ripristinare.
    pub pending_stashes: u32,
    /// I log sono stati eliminati dalla retention.
    pub logs_purged: bool,
}

/// Un errore aperto su un servizio (§8.7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenError {
    /// Servizio.
    pub service_id: String,
    /// Tipo di operazione (`git_fetch`, `git_pull`, `git_branch`, `git_stash`,
    /// `docker_build`, `docker_push`).
    pub slot: String,
    /// Job.
    pub job_id: String,
    /// Step.
    pub step_id: String,
    /// Codice.
    pub code: String,
    /// Messaggio.
    pub message: String,
    /// Quando (ms dall'epoca).
    pub created_at: f64,
}

/// Stato delle operazioni sovrapposto alla salute dei servizi.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpsOverlay {
    /// Servizi con step in corso o in coda.
    pub running: std::collections::BTreeSet<String>,
    /// Errori aperti per servizio.
    pub errors: std::collections::BTreeMap<String, Vec<OpenError>>,
    /// Servizi su cui lavora una sessione AI (§4: `analyzing`).
    pub analyzing: std::collections::BTreeSet<String>,
}

/// Disponibilità di un branch nei servizi (dialog di cambio branch, §7.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BranchAvailability {
    /// Nome del branch.
    pub name: String,
    /// Servizi in cui esiste in locale.
    pub local: Vec<String>,
    /// Servizi in cui esiste solo su un remote.
    pub remote_only: Vec<String>,
    /// Servizi in cui è il branch corrente.
    pub current: Vec<String>,
}

/// Branch di un servizio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceBranches {
    /// Servizio.
    pub service: ServiceRef,
    /// Branch corrente.
    pub current: Option<String>,
    /// Branch di default (`origin/HEAD`, `main`, `master`).
    pub default_branch: Option<String>,
    /// Errore di lettura del repository.
    pub error: Option<String>,
}

/// Unione dei branch dei servizi di un nodo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BranchUnion {
    /// Nome del nodo.
    pub label: String,
    /// Servizi.
    pub services: Vec<ServiceBranches>,
    /// Branch, dal più diffuso.
    pub branches: Vec<BranchAvailability>,
}
