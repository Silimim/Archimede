//! Operation Engine (§7, §11.4): job come DAG di step, semafori per risorsa,
//! politiche di esecuzione, retry, journal su SQLite.
//!
//! - [`Engine::plan`] fa il preflight di tutti i servizi e restituisce l'anteprima;
//! - [`Engine::start`] ripete il preflight, registra job e step nel journal e li esegue;
//! - ogni transizione è scritta nel journal prima di essere applicata e notificata;
//! - al riavvio i job rimasti in corso diventano `interrupted` e si possono riprendere.
//!
//! Le azioni sono descritte da [`steps::StepAction`] con una [`model::Resource`]: git
//! (Fase 3), Docker (Fase 4, build e push con il DAG delle dipendenze) e le sessioni AI
//! (Fase 5, semaforo AI = 1, [`ai_session`]).

mod ai_ops;
mod ai_plan;
pub mod ai_session;
pub mod clock;
pub mod commit_message;
pub mod config;
mod docker_ops;
mod docker_plan;
mod git_ops;
mod github_ops;
pub mod journal;
pub mod model;
pub mod plan;
mod runner;
pub mod steps;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rayon::prelude::*;
use tokio::runtime::Handle;
use tokio::sync::{Semaphore, broadcast};
use tokio_util::sync::CancellationToken;

pub use config::EngineConfig;
pub use runner::{EngineEvent, EngineSink};

use self::clock::{new_job_id, now_ms};
use self::model::{
    BranchAvailability, BranchUnion, CiImport, ExecutionPolicy, JobPlan, JobRequest, JobStatus,
    JobSummary, Operation, OperationKind, OpsOverlay, PlannedOutcome, ResolvedNode, Resource,
    RollbackTarget, ServiceBranches, ServiceRef, ServiceResolver, StepData, StepStatus,
};
use self::plan::{PlannedJob, plan_operation};
use self::runner::{ActiveJob, Inner, lock};
use self::steps::{JobRecord, StepAction, StepRecord, SwitchMode};
use crate::adapters::ai::{AiProvider, AntigravityProvider, ProviderHealth};
use crate::adapters::docker::settings::{KeyringStore, SecretStore};
use crate::adapters::git::cli::stale_lock;
use crate::adapters::git::inspect;
use crate::adapters::github::api::GithubApi;
use crate::adapters::github::monitor::CiFailure;
use crate::errors::OpError;
use crate::logs::{LogLine, LogPage, LogStore, Redactor};
use crate::{Database, Error, Result};

/// Righe per step lette dal disco quando il job non è più in memoria.
const BACKLOG_PER_STEP: usize = 2000;
/// Validità dello stato del provider AI usato dal preflight (se era pronto).
const AI_HEALTH_TTL: Duration = Duration::from_secs(600);
/// Dimensione massima del diff di un fix mostrato nella UI.
const MAX_DIFF_BYTES: usize = 4 * 1024 * 1024;

/// Operation Engine.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine").finish_non_exhaustive()
    }
}

/// Richiesta risolta in operazione e servizi.
struct Resolved {
    operation: Operation,
    title: String,
    policy: ExecutionPolicy,
    node_id: Option<String>,
    parent_id: Option<String>,
    services: Vec<ServiceRef>,
}

impl Engine {
    /// Apre l'engine: i job rimasti in corso diventano `interrupted` (con pulizia dei lock
    /// lasciati dai loro processi), gli errori aperti vengono ricaricati, la retention dei
    /// log parte in background.
    ///
    /// I valori dei build arg segreti vengono letti dal keyring di sistema.
    ///
    /// # Errors
    ///
    /// Errori del database o delle espressioni di redazione configurate.
    pub fn open(
        db: Database,
        runs_dir: PathBuf,
        config: EngineConfig,
        resolver: Arc<dyn ServiceResolver>,
        sink: EngineSink,
        rt: Handle,
    ) -> Result<Self> {
        Self::open_with_secrets(
            db,
            runs_dir,
            config,
            resolver,
            sink,
            rt,
            Arc::new(KeyringStore),
        )
    }

    /// Come [`Engine::open`], con un archivio dei segreti diverso dal keyring (test).
    ///
    /// # Errors
    ///
    /// Errori del database o delle espressioni di redazione configurate.
    pub fn open_with_secrets(
        mut db: Database,
        runs_dir: PathBuf,
        config: EngineConfig,
        resolver: Arc<dyn ServiceResolver>,
        sink: EngineSink,
        rt: Handle,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Self> {
        let (interrupted, steps) = journal::mark_interrupted(db.connection_mut(), now_ms())?;
        if !interrupted.is_empty() {
            tracing::warn!(jobs = ?interrupted, "job interrotti alla chiusura precedente");
        }
        ai_session::mark_interrupted(db.connection(), now_ms())?;
        cleanup_interrupted_locks(&steps);
        let mut open_errors: BTreeMap<String, Vec<_>> = BTreeMap::new();
        for error in journal::load_open_errors(db.connection())? {
            open_errors
                .entry(error.service_id.clone())
                .or_default()
                .push(error);
        }
        let redactor = Redactor::new(&config.logs.redact_patterns)
            .map_err(|e| Error::invalid("CONFIG_INVALID", format!("redact_patterns: {e}")))?;
        let data_dir = runs_dir.clone();
        let logs = LogStore::new(runs_dir, redactor, config.logs.ring_lines);
        let semaphores = [
            Resource::Git,
            Resource::DockerBuild,
            Resource::DockerPush,
            Resource::Ai,
            Resource::Github,
        ]
        .into_iter()
        .map(|r| (r, Arc::new(Semaphore::new(config.concurrency.of(r)))))
        .collect();
        let inner = Arc::new(Inner {
            db: Arc::new(Mutex::new(db)),
            config,
            logs,
            resolver,
            secrets,
            data_dir,
            sink,
            rt,
            semaphores,
            repo_locks: Mutex::default(),
            active: Mutex::default(),
            open_errors: Mutex::new(open_errors),
            git: tokio::sync::Mutex::new(None),
            shutting_down: AtomicBool::new(false),
            dirty_jobs: Mutex::default(),
            flush_scheduled: AtomicBool::new(false),
            last_overlay: Mutex::default(),
            ai: std::sync::RwLock::new(Arc::new(AntigravityProvider::new())),
            github: std::sync::RwLock::new(None),
            ai_health: tokio::sync::Mutex::new(None),
        });
        let engine = Self { inner };
        let background = engine.clone();
        engine.inner.rt.spawn_blocking(move || {
            for id in &interrupted {
                background.inner.logs.finish_job(id);
            }
            background.apply_retention();
        });
        Ok(engine)
    }

    /// Anteprima con il preflight su tutti i servizi (nessuna modifica).
    ///
    /// # Errors
    ///
    /// Nodo o job inesistente, richiesta non valida.
    pub async fn plan(&self, request: JobRequest) -> Result<JobPlan> {
        let resolved = self.resolve(&request)?;
        let planned = self.preflight(&resolved, "<jobId>").await?;
        Ok(planned.plan)
    }

    /// Avvia un job: preflight, registrazione nel journal, esecuzione in background.
    ///
    /// # Errors
    ///
    /// `PREFLIGHT_BLOCKED` se il piano non può partire; nodo o job inesistente; errori
    /// del database.
    pub async fn start(&self, request: JobRequest) -> Result<JobSummary> {
        if self.inner.shutting_down.load(Ordering::SeqCst) {
            return Err(Error::invalid("ENGINE_STOPPED", "l'engine è in chiusura"));
        }
        let resolved = self.resolve(&request)?;
        self.launch(resolved, Some(&request)).await
    }

    /// Avvia un job già risolto (da una richiesta della UI o, per la CI, dal monitor di
    /// GitHub).
    async fn launch(&self, resolved: Resolved, request: Option<&JobRequest>) -> Result<JobSummary> {
        let job_id = self.unique_job_id();
        let planned = self.preflight(&resolved, &job_id).await?;
        if let Some(reason) = planned.plan.blocked.clone() {
            return Err(Error::invalid("PREFLIGHT_BLOCKED", reason));
        }
        let record = build_record(&job_id, &resolved, &planned);
        let is_ai = matches!(record.operation, Operation::Ai { .. });

        // Rollback e ripristino vengono annotati nel job di origine.
        let followup = match (request, &resolved.parent_id) {
            (Some(JobRequest::Rollback { .. }), Some(parent)) => Some((parent.clone(), true)),
            (Some(JobRequest::RestoreStashes { .. }), Some(parent)) => {
                Some((parent.clone(), false))
            }
            _ => None,
        };
        {
            let mut db = lock(&self.inner.db);
            journal::insert_job(db.connection_mut(), &record)?;
            if let Some((parent, rollback)) = &followup {
                let mut source = journal::load_job(db.connection(), parent)?;
                if *rollback {
                    source.followups.rollback = Some(job_id.clone());
                } else {
                    source.followups.restore_stashes = Some(job_id.clone());
                }
                journal::update_job(db.connection(), &source)?;
            }
        }
        if let Some((parent, _)) = followup {
            self.inner.touch(&parent);
        }
        if is_ai {
            ai_ops::create_session(&self.inner, &record);
        }

        let logs = self
            .inner
            .logs
            .open_job(&job_id)
            .map_err(|e| Error::io(self.inner.logs.job_dir(&job_id).unwrap_or_default(), e))?;
        // I servizi bloccati dal preflight hanno un log con l'esito dei controlli.
        for (step, service_plan) in record.steps.iter().zip(planned.plan.services.iter()) {
            if step.status == StepStatus::Failed
                && let Ok(log) = logs.step(&step.id, 1, self.inner.logs.redactor().clone())
            {
                log.system(&format!(
                    "Preflight · {}/{} · {}",
                    step.service.project, step.service.name, step.service.path
                ));
                for check in &service_plan.checks {
                    log.system(&format!(
                        "[{:?}] {}: {}",
                        check.status, check.id, check.message
                    ));
                }
                if let Some(error) = &step.error {
                    log.system(&format!("Bloccato: {error}"));
                }
                log.close();
            }
        }
        let job = Arc::new(ActiveJob {
            record: Mutex::new(record),
            cancel: CancellationToken::new(),
            logs,
        });
        lock(&self.inner.active).insert(job_id.clone(), Arc::clone(&job));
        // Gli errori dei servizi bloccati dal preflight restano aperti.
        {
            let record = lock(&job.record).clone();
            for step in record
                .steps
                .iter()
                .filter(|s| s.status == StepStatus::Failed)
            {
                if let Some(error) = &step.error {
                    self.inner.open_error(&record.id, step, error);
                }
            }
        }
        let summary = lock(&job.record).summary();
        self.inner.touch(&job_id);
        self.inner.rt.spawn(supervise(self.clone(), job));
        Ok(summary)
    }

    /// Annulla un job in corso: gli step in coda non partono, i processi vengono
    /// terminati con tutto il loro albero. Restituisce `false` se il job non è attivo.
    pub fn cancel(&self, job_id: &str) -> bool {
        match lock(&self.inner.active).get(job_id) {
            Some(job) => {
                job.cancel.cancel();
                true
            }
            None => false,
        }
    }

    /// Gli ultimi job, dal più recente.
    ///
    /// # Errors
    ///
    /// Errori del database.
    pub fn list_jobs(&self, limit: u32) -> Result<Vec<JobSummary>> {
        let records = {
            let db = lock(&self.inner.db);
            journal::list_jobs(db.connection(), limit)?
        };
        let active = lock(&self.inner.active).clone();
        Ok(records
            .into_iter()
            .map(|r| match active.get(&r.id) {
                Some(job) => lock(&job.record).summary(),
                None => r.summary(),
            })
            .collect())
    }

    /// Un job.
    ///
    /// # Errors
    ///
    /// `JOB_NOT_FOUND`; errori del database.
    pub fn job(&self, job_id: &str) -> Result<JobSummary> {
        self.inner
            .summary_of(job_id)
            .ok_or_else(|| Error::not_found("JOB_NOT_FOUND", format!("job {job_id} non trovato")))
    }

    /// Le righe già prodotte da un job e, se è in corso, il canale delle nuove righe
    /// (aperto prima di leggere lo storico: qualche riga può arrivare due volte, la UI
    /// le distingue per step, tentativo e numero).
    pub fn subscribe_logs(
        &self,
        job_id: &str,
    ) -> (Vec<LogLine>, Option<broadcast::Receiver<LogLine>>) {
        let active = lock(&self.inner.active).get(job_id).cloned();
        match active {
            Some(job) => {
                let rx = job.logs.subscribe();
                (job.logs.backlog(), Some(rx))
            }
            None => (self.inner.logs.backlog(job_id, BACKLOG_PER_STEP), None),
        }
    }

    /// Log di un tentativo di uno step (dal file).
    ///
    /// # Errors
    ///
    /// File assente o illeggibile.
    pub fn read_log(
        &self,
        job_id: &str,
        step_id: &str,
        attempt: u32,
        max_lines: usize,
    ) -> std::io::Result<LogPage> {
        self.inner
            .logs
            .read_step(job_id, step_id, attempt, max_lines)
    }

    /// Report Markdown di uno step fallito: `(percorso, contenuto)`.
    ///
    /// # Errors
    ///
    /// `REPORT_NOT_FOUND` se lo step non ha un report.
    pub fn error_report(&self, job_id: &str, step_id: &str) -> Result<(PathBuf, String)> {
        let path = self
            .inner
            .logs
            .report_path(job_id, step_id)
            .map_err(|e| Error::invalid("REPORT_NOT_FOUND", e.to_string()))?;
        let text = std::fs::read_to_string(&path).map_err(|_| {
            Error::not_found(
                "REPORT_NOT_FOUND",
                format!("nessun report per {job_id}/{step_id}"),
            )
        })?;
        Ok((path, text))
    }

    /// Cartella dei log di un job.
    ///
    /// # Errors
    ///
    /// Id non valido.
    pub fn job_dir(&self, job_id: &str) -> Result<PathBuf> {
        let dir = self
            .inner
            .logs
            .job_dir(job_id)
            .map_err(|e| Error::invalid("JOB_NOT_FOUND", e.to_string()))?;
        if dir.is_dir() {
            Ok(dir)
        } else {
            Err(Error::not_found(
                "JOB_NOT_FOUND",
                format!("nessun log per {job_id}"),
            ))
        }
    }

    /// Archivia gli errori aperti dei servizi di un nodo. Restituisce quanti ne ha chiusi.
    ///
    /// # Errors
    ///
    /// Nodo inesistente; errori del database.
    pub fn archive_errors(&self, node_id: &str) -> Result<usize> {
        let ids: Vec<String> = self
            .inner
            .resolver
            .resolve(node_id)?
            .services
            .into_iter()
            .map(|s| s.id)
            .collect();
        let closed = {
            let db = lock(&self.inner.db);
            journal::archive_open_errors(db.connection(), &ids)?
        };
        {
            let mut errors = lock(&self.inner.open_errors);
            for id in &ids {
                errors.remove(id);
            }
        }
        self.inner.flush_overlay();
        Ok(closed)
    }

    /// Servizi in esecuzione ed errori aperti.
    pub fn overlay(&self) -> OpsOverlay {
        self.inner.overlay()
    }

    /// Ci sono job in corso.
    pub fn is_busy(&self) -> bool {
        !lock(&self.inner.active).is_empty()
    }

    /// Unione dei branch dei servizi di un nodo, con la disponibilità per servizio (§7.1).
    ///
    /// # Errors
    ///
    /// Nodo inesistente.
    pub async fn list_branches(&self, node_id: &str) -> Result<BranchUnion> {
        let node = self.inner.resolver.resolve(node_id)?;
        tokio::task::spawn_blocking(move || branch_union(node))
            .await
            .map_err(|e| Error::invalid("INTERNAL_PANIC", e.to_string()))
    }

    /// Imposta (o toglie) il client GitHub usato per scaricare i log della CI.
    pub fn set_github(&self, api: Option<Arc<GithubApi>>) {
        *self
            .inner
            .github
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = api;
    }

    /// Importa i run di CI falliti di un servizio come errore `GH_CI_FAILED` (§10): un job
    /// scarica i log dei job falliti, lo step fallisce con il report e l'errore resta
    /// aperto sul servizio, analizzabile con lo stesso flusso AI degli altri.
    ///
    /// Restituisce `None` se lo stesso fallimento è già stato importato (anche in una
    /// sessione precedente, o se l'errore è stato archiviato).
    ///
    /// # Errors
    ///
    /// Servizio inesistente; errori del database.
    pub async fn import_ci_failure(&self, failure: CiFailure) -> Result<Option<JobSummary>> {
        if failure.runs.is_empty() {
            return Ok(None);
        }
        let key = failure.key();
        let known = {
            let db = lock(&self.inner.db);
            journal::ci_import_exists(db.connection(), &key)?
        };
        if known {
            return Ok(None);
        }
        let node = self.inner.resolver.resolve(&failure.service_id)?;
        let Some(service) = node
            .services
            .into_iter()
            .find(|s| s.id == failure.service_id)
        else {
            return Err(Error::not_found(
                "NODE_NOT_FOUND",
                format!("servizio {} non trovato", failure.service_id),
            ));
        };
        let workflows: Vec<String> = failure
            .runs
            .iter()
            .map(|r| format!("{} #{}", r.workflow, r.number))
            .collect();
        let resolved = Resolved {
            title: format!(
                "CI GitHub · {} · {}/{}",
                workflows.join(", "),
                service.project,
                service.name
            ),
            operation: Operation::GithubCi {
                import: Box::new(CiImport {
                    owner: failure.owner.clone(),
                    repo: failure.repo.clone(),
                    branch: failure.branch.clone(),
                    local_head: failure.local_head.clone(),
                    runs: failure.runs.clone(),
                }),
            },
            policy: ExecutionPolicy::ContinueOnError,
            node_id: Some(service.id.clone()),
            parent_id: None,
            services: vec![service],
        };
        let summary = self.launch(resolved, None).await?;
        {
            let db = lock(&self.inner.db);
            journal::record_ci_import(
                db.connection(),
                &key,
                &failure.service_id,
                &summary.id,
                now_ms(),
            )?;
        }
        Ok(Some(summary))
    }

    /// La CI del servizio è tornata verde: chiude l'errore `GH_CI_FAILED` aperto.
    pub fn resolve_ci(&self, service_id: &str) {
        let open = lock(&self.inner.open_errors)
            .get(service_id)
            .is_some_and(|list| list.iter().any(|e| e.slot == github_ops::SLOT));
        if open {
            self.inner.clear_errors(service_id, &[github_ops::SLOT]);
            self.inner.flush_overlay();
        }
    }

    /// Chiusura dell'app: niente più scritture nel journal (i job in corso restano
    /// `running` e diventano `interrupted` alla prossima apertura, con pulizia dei lock)
    /// e i processi in corso vengono terminati.
    pub fn shutdown(&self) {
        self.inner.shutting_down.store(true, Ordering::SeqCst);
        for job in lock(&self.inner.active).values() {
            job.cancel.cancel();
        }
    }

    // --- AI (Fase 5) ---------------------------------------------------------------------

    /// Sostituisce il provider AI (test: un `agy` finto; in futuro altri provider).
    pub fn set_ai_provider(&self, provider: Arc<dyn AiProvider>) {
        *self
            .inner
            .ai
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = provider;
        if let Ok(mut cached) = self.inner.ai_health.try_lock() {
            *cached = None;
        }
    }

    /// Stato del provider AI. Senza `refresh` riusa l'ultima verifica (se recente e, con
    /// `models`, se aveva già i modelli). Nessun polling: lo chiede la UI all'avvio, al
    /// ritorno del focus e dalle impostazioni.
    pub async fn ai_health(&self, models: bool, refresh: bool) -> ProviderHealth {
        let mut cached = self.inner.ai_health.lock().await;
        if !refresh
            && let Some((at, health)) = cached.as_ref()
            && at.elapsed() < AI_HEALTH_TTL
            && (!models || health.models.is_some())
        {
            return health.clone();
        }
        let provider = self.inner.ai_provider();
        let mut health = provider.health(models).await;
        if !models
            && health.models.is_none()
            && let Some((_, previous)) = cached.as_ref()
        {
            health.models.clone_from(&previous.models);
        }
        *cached = Some((std::time::Instant::now(), health.clone()));
        health
    }

    /// Stato del provider per il preflight: l'ultima verifica se era pronto, altrimenti
    /// una nuova (l'utente può aver appena fatto l'accesso).
    async fn ai_health_for_preflight(&self) -> ProviderHealth {
        {
            let cached = self.inner.ai_health.lock().await;
            if let Some((at, health)) = cached.as_ref()
                && health.ready()
                && at.elapsed() < AI_HEALTH_TTL
            {
                return health.clone();
            }
        }
        self.ai_health(false, true).await
    }

    /// Messaggio di commit proposto dall'AI per le modifiche di un servizio (push con
    /// commit, §7.2.1). Non è un job: legge il diff, chiede una sola risposta al modello
    /// più leggero disponibile (o a quello scelto) e non tocca il repository.
    ///
    /// # Errors
    ///
    /// `NODE_NOT_FOUND`; `AI_COMMIT_SERVICE` se il nodo non è un solo servizio;
    /// `AI_NOTHING_TO_COMMIT` senza modifiche; codici `AI_*`, `GIT_*` ed `ENV_GIT_MISSING`
    /// della tassonomia (§8.3).
    pub async fn ai_commit_message(
        &self,
        node_id: &str,
        options: commit_message::CommitMessageOptions,
    ) -> Result<commit_message::CommitMessageDraft> {
        let node = self.inner.resolver.resolve(node_id)?;
        let [service] = node.services.as_slice() else {
            return Err(Error::invalid(
                "AI_COMMIT_SERVICE",
                "il messaggio di commit si genera per un servizio alla volta",
            ));
        };
        let health = self.ai_health_for_preflight().await;
        if !health.ready() {
            return Err(op_error(
                health
                    .error
                    .unwrap_or_else(|| OpError::new(crate::errors::codes::AI_UNKNOWN)),
            ));
        }
        let git = self.inner.git_cli().await.map_err(op_error)?;
        let repo = PathBuf::from(&service.path);
        let inspection = {
            let repo = repo.clone();
            tokio::task::spawn_blocking(move || crate::adapters::git::inspect::inspect(&repo))
                .await
                .map_err(|e| Error::invalid("INTERNAL_PANIC", e.to_string()))?
                .map_err(|m| {
                    op_error(OpError::new(crate::errors::codes::GIT_REPO_INVALID).with_detail(m))
                })?
        };
        let changes = commit_message::collect(
            &git,
            &repo,
            &service.name,
            inspection.branch.clone(),
            inspection.unborn,
            options.include_untracked,
            self.inner.logs.redactor(),
        )
        .await
        .map_err(op_error)?;
        if changes.empty {
            return Err(Error::invalid(
                "AI_NOTHING_TO_COMMIT",
                "non ci sono modifiche da committare",
            ));
        }
        let model = match options.model.filter(|m| !m.trim().is_empty()) {
            Some(model) => Some(model),
            None => self.light_model().await,
        };
        let timeout = options
            .timeout_secs
            .map_or(commit_message::DEFAULT_TIMEOUT, |s| {
                Duration::from_secs(u64::from(s.max(10)))
            });
        let request = commit_message::request(&repo, &changes, model, timeout);
        let outcome = self
            .inner
            .ai_provider()
            .analyze(request, commit_message::run())
            .await
            .map_err(op_error)?;
        let message = outcome.commit_message.ok_or_else(|| {
            Error::invalid(
                "AI_UNKNOWN",
                "Antigravity non ha proposto un messaggio di commit",
            )
        })?;
        Ok(commit_message::CommitMessageDraft {
            message: message.text(),
            model: outcome.model,
            usage: outcome.usage,
            truncated: changes.input.truncated,
        })
    }

    /// Il modello più leggero offerto dal provider (dai modelli della verifica, letti una
    /// volta e tenuti per 10 minuti); `None`: nessun candidato, decide la CLI.
    async fn light_model(&self) -> Option<String> {
        let health = self.ai_health(true, false).await;
        health
            .models
            .as_deref()
            .and_then(crate::adapters::ai::light_model)
            .map(|m| m.id.clone())
    }

    /// Le ultime sessioni AI, dalla più recente.
    ///
    /// # Errors
    ///
    /// Errori del database.
    pub fn ai_sessions(&self, limit: u32) -> Result<Vec<ai_session::AiSession>> {
        let db = lock(&self.inner.db);
        ai_session::list(db.connection(), limit)
    }

    /// Una sessione AI.
    ///
    /// # Errors
    ///
    /// `AI_SESSION_NOT_FOUND`; errori del database.
    pub fn ai_session(&self, id: &str) -> Result<ai_session::AiSession> {
        self.load_session(id)
    }

    /// Accetta il fix di una sessione: il repository resta sul branch di fix (merge
    /// manuale); lo stash automatico, se c'è, resta da ripristinare dal job del fix.
    ///
    /// # Errors
    ///
    /// `AI_FIX_NOT_PENDING` se non c'è un fix da decidere.
    pub fn ai_accept(&self, id: &str) -> Result<ai_session::AiSession> {
        let session = self.load_session(id)?;
        if !session.fix_pending() {
            return Err(Error::invalid(
                "AI_FIX_NOT_PENDING",
                "nessun fix da accettare in questa sessione",
            ));
        }
        ai_ops::update_session(&self.inner, id, |s| {
            if let Some(fix) = s.fix.as_mut() {
                fix.state = ai_session::FixState::Accepted;
            }
        })
        .ok_or_else(|| Error::invalid("INTERNAL_DB", "sessione non aggiornata"))
    }

    /// Diff del fix di una sessione: da git finché il branch esiste, altrimenti dalla
    /// copia salvata alla fine della sessione.
    ///
    /// # Errors
    ///
    /// `AI_NO_FIX` se la sessione non ha un fix; `AI_DIFF_UNAVAILABLE` se il branch non
    /// esiste più e la copia è stata eliminata dalla retention.
    pub async fn ai_diff(&self, id: &str) -> Result<String> {
        let session = self.load_session(id)?;
        let fix = session
            .fix
            .ok_or_else(|| Error::invalid("AI_NO_FIX", "la sessione non ha un fix"))?;
        if let Ok(git) = self.inner.git_cli().await {
            let repo = PathBuf::from(&fix.service.path);
            let branch = format!("refs/heads/{}", fix.branch);
            let spec = git
                .command(
                    &repo,
                    [
                        "diff",
                        "--no-ext-diff",
                        fix.base_head.as_str(),
                        branch.as_str(),
                    ],
                    Duration::from_secs(60),
                )
                .capture_stdout();
            if let Ok(out) = crate::process::run(
                &spec,
                Arc::new(crate::process::NullSink),
                &CancellationToken::new(),
            )
            .await
                && out.success()
            {
                return Ok(limit_diff(out.stdout.join("\n")));
            }
        }
        let path = self
            .inner
            .logs
            .job_dir(id)
            .map_err(|e| Error::invalid("AI_DIFF_UNAVAILABLE", e.to_string()))?
            .join("fix.diff");
        std::fs::read_to_string(&path).map(limit_diff).map_err(|_| {
            Error::not_found(
                "AI_DIFF_UNAVAILABLE",
                "il branch di fix non esiste più e il diff salvato non è disponibile",
            )
        })
    }

    fn apply_retention(&self) {
        let keep: HashSet<String> = lock(&self.inner.active).keys().cloned().collect();
        let cfg = &self.inner.config.logs;
        let outcome = self
            .inner
            .logs
            .apply_retention(cfg.max_age(), cfg.max_bytes(), &keep);
        if !outcome.purged.is_empty() {
            tracing::info!(
                jobs = outcome.purged.len(),
                bytes = outcome.freed_bytes,
                "log dei job eliminati dalla retention"
            );
            self.inner
                .journal(|db| journal::mark_logs_purged(db.connection(), &outcome.purged));
        }
    }

    fn unique_job_id(&self) -> String {
        let db = lock(&self.inner.db);
        loop {
            let id = new_job_id();
            if journal::load_job(db.connection(), &id).is_err() {
                return id;
            }
        }
    }

    fn source_job(&self, job_id: &str) -> Result<JobRecord> {
        if lock(&self.inner.active).contains_key(job_id) {
            return Err(Error::invalid("JOB_RUNNING", "il job è ancora in corso"));
        }
        let db = lock(&self.inner.db);
        journal::load_job(db.connection(), job_id)
    }

    fn node(&self, node_id: &str) -> Result<ResolvedNode> {
        let node = self.inner.resolver.resolve(node_id)?;
        if node.services.is_empty() {
            return Err(Error::invalid(
                "NO_SERVICES",
                "il nodo non contiene servizi",
            ));
        }
        Ok(node)
    }

    fn resolve(&self, request: &JobRequest) -> Result<Resolved> {
        let simple = |node_id: &String,
                      operation: Operation,
                      title: &str,
                      policy: Option<ExecutionPolicy>| {
            let node = self.node(node_id)?;
            Ok::<_, Error>(Resolved {
                policy: policy.unwrap_or_else(|| operation.default_policy()),
                operation,
                title: format!("{title} · {}", node.label),
                node_id: Some(node_id.clone()),
                parent_id: None,
                services: node.services,
            })
        };
        match request {
            JobRequest::Fetch { node_id, policy } => {
                simple(node_id, Operation::Fetch, "Fetch", *policy)
            }
            JobRequest::Pull {
                node_id,
                dirty,
                policy,
            } => simple(node_id, Operation::Pull { dirty: *dirty }, "Pull", *policy),
            JobRequest::Push {
                node_id,
                set_upstream,
                commit,
                policy,
            } => simple(
                node_id,
                Operation::Push {
                    set_upstream: *set_upstream,
                    commit: commit.clone(),
                },
                if commit.is_some() {
                    "Commit & push"
                } else {
                    "Git push"
                },
                *policy,
            ),
            JobRequest::SwitchBranch {
                node_id,
                branch,
                missing,
                dirty,
                auto_rollback,
                policy,
            } => {
                crate::errors::git::validate_branch_name(branch)
                    .map_err(|e| Error::invalid("GIT_BRANCH_INVALID", e.message))?;
                simple(
                    node_id,
                    Operation::SwitchBranch {
                        branch: branch.clone(),
                        missing: *missing,
                        dirty: *dirty,
                        auto_rollback: *auto_rollback,
                    },
                    &format!("Cambio branch → {branch}"),
                    *policy,
                )
            }
            JobRequest::Docker {
                node_id,
                mode,
                policy,
            } => simple(
                node_id,
                Operation::Docker { mode: *mode },
                mode.label(),
                *policy,
            ),
            JobRequest::AiAnalyze { .. }
            | JobRequest::AiAnalyzeNode { .. }
            | JobRequest::AiFix { .. }
            | JobRequest::AiIterate { .. }
            | JobRequest::AiDiscard { .. } => self.resolve_ai(request),
            JobRequest::RetryFailed { job_id } => {
                let source = self.source_job(job_id)?;
                if source.kind() == OperationKind::GithubCi {
                    return Err(Error::invalid(
                        "NOTHING_TO_RETRY",
                        "un run di CI si riesegue da GitHub",
                    ));
                }
                // Anche i servizi saltati perché una loro dipendenza è fallita.
                let services = services_where(&source, |s| {
                    s.status == StepStatus::Failed || s.data.blocked_by.is_some()
                });
                if services.is_empty() {
                    return Err(Error::invalid("NOTHING_TO_RETRY", "nessuno step fallito"));
                }
                Ok(Resolved {
                    title: format!("Riprova falliti · {}", base_title(&source.title)),
                    operation: source.operation.clone(),
                    policy: source.policy,
                    node_id: source.node_id.clone(),
                    parent_id: Some(source.id.clone()),
                    services,
                })
            }
            JobRequest::Resume { job_id } => {
                let source = self.source_job(job_id)?;
                let services = services_where(&source, |s| {
                    matches!(
                        s.status,
                        StepStatus::Interrupted | StepStatus::Cancelled | StepStatus::Pending
                    )
                });
                if services.is_empty() {
                    return Err(Error::invalid(
                        "NOTHING_TO_RESUME",
                        "nessuno step da riprendere",
                    ));
                }
                Ok(Resolved {
                    title: format!("Riprendi · {}", base_title(&source.title)),
                    operation: source.operation.clone(),
                    policy: source.policy,
                    node_id: source.node_id.clone(),
                    parent_id: Some(source.id.clone()),
                    services,
                })
            }
            JobRequest::Rollback { job_id } => {
                let source = self.source_job(job_id)?;
                if source.kind() != OperationKind::SwitchBranch {
                    return Err(Error::invalid(
                        "ROLLBACK_UNAVAILABLE",
                        "solo per i cambi di branch",
                    ));
                }
                let targets: Vec<(ServiceRef, RollbackTarget)> = source
                    .rollback_candidates()
                    .into_iter()
                    .map(|s| (s.service.clone(), rollback_target(s, true)))
                    .collect();
                if targets.is_empty() {
                    return Err(Error::invalid(
                        "ROLLBACK_UNAVAILABLE",
                        "nessun servizio da riportare indietro",
                    ));
                }
                let (services, targets) = targets.into_iter().unzip();
                Ok(Resolved {
                    operation: Operation::Rollback {
                        source_job: source.id.clone(),
                        targets,
                    },
                    title: format!("Rollback · {}", base_title(&source.title)),
                    policy: ExecutionPolicy::ContinueOnError,
                    node_id: source.node_id.clone(),
                    parent_id: Some(source.id.clone()),
                    services,
                })
            }
            JobRequest::RestoreStashes { job_id } => {
                let source = self.source_job(job_id)?;
                let targets: Vec<(ServiceRef, RollbackTarget)> = source
                    .pending_stashes()
                    .into_iter()
                    .map(|(s, _)| (s.service.clone(), rollback_target(s, false)))
                    .collect();
                if targets.is_empty() {
                    return Err(Error::invalid(
                        "NOTHING_TO_RESTORE",
                        "nessuno stash da ripristinare",
                    ));
                }
                let (services, targets) = targets.into_iter().unzip();
                Ok(Resolved {
                    operation: Operation::RestoreStashes {
                        source_job: source.id.clone(),
                        targets,
                    },
                    title: format!("Ripristino stash · {}", base_title(&source.title)),
                    policy: ExecutionPolicy::ContinueOnError,
                    node_id: source.node_id.clone(),
                    parent_id: Some(source.id.clone()),
                    services,
                })
            }
        }
    }

    async fn preflight(&self, resolved: &Resolved, job_id: &str) -> Result<PlannedJob> {
        if matches!(
            resolved.operation,
            Operation::Ai { .. } | Operation::AiDiscard { .. }
        ) {
            return self.preflight_ai(resolved, job_id).await;
        }
        if let Operation::Docker { mode } = resolved.operation {
            let resolver = Arc::clone(&self.inner.resolver);
            let services = resolved.services.clone();
            let infos = tokio::task::spawn_blocking(move || resolver.docker_services(&services))
                .await
                .map_err(|e| Error::invalid("INTERNAL_PANIC", e.to_string()))?;
            let input = docker_plan::DockerPlanInput {
                mode,
                operation: resolved.operation.clone(),
                title: resolved.title.clone(),
                policy: resolved.policy,
                services: resolved.services.clone(),
                infos,
                secrets: Arc::clone(&self.inner.secrets),
                min_free_mib: self.inner.config.docker.min_free_disk_mib,
                data_dir: self.inner.data_dir.clone(),
            };
            return Ok(docker_plan::plan_docker(input).await);
        }
        let git = self.inner.git_cli().await;
        let operation = resolved.operation.clone();
        let title = resolved.title.clone();
        let policy = resolved.policy;
        let services = resolved.services.clone();
        let job_id = job_id.to_owned();
        tokio::task::spawn_blocking(move || {
            plan_operation(&operation, title, policy, &services, git.as_ref(), &job_id)
        })
        .await
        .map_err(|e| Error::invalid("INTERNAL_PANIC", e.to_string()))
    }
}

fn limit_diff(mut text: String) -> String {
    if text.len() > MAX_DIFF_BYTES {
        let mut cut = MAX_DIFF_BYTES;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n[diff troncato]\n");
    }
    text
}

/// Il titolo senza i prefissi di riprova/ripresa già presenti.
fn base_title(title: &str) -> &str {
    ["Riprova falliti · ", "Riprendi · "]
        .iter()
        .fold(title, |t, p| t.strip_prefix(p).unwrap_or(t))
}

/// Servizi (una volta sola, in ordine) con almeno uno step che soddisfa `pred`.
fn services_where(job: &JobRecord, pred: impl Fn(&StepRecord) -> bool) -> Vec<ServiceRef> {
    let mut seen = HashSet::new();
    job.steps
        .iter()
        .filter(|s| pred(s))
        .filter(|s| seen.insert(s.service.id.clone()))
        .map(|s| s.service.clone())
        .collect()
}

/// Un errore della tassonomia (§8.3) verso la UI: codice stabile e messaggio con il
/// dettaglio dello strumento.
fn op_error(err: OpError) -> Error {
    let code = crate::errors::lookup(&err.code).map_or("INTERNAL_UNKNOWN", |s| s.code);
    let message = match err.detail.as_deref().filter(|d| !d.is_empty()) {
        Some(detail) => format!("{}: {detail}", err.message),
        None => err.message,
    };
    Error::invalid(code, message)
}

fn rollback_target(step: &StepRecord, switch_back: bool) -> RollbackTarget {
    RollbackTarget {
        service_id: step.service.id.clone(),
        branch: step.data.start_branch.clone(),
        head: step.data.start_head.clone(),
        switch_back: switch_back && step.data.switched,
        stash: step
            .data
            .stash
            .clone()
            .filter(|_| !step.data.stash_restored),
    }
}

/// Azione mostrata per i servizi senza step da eseguire (niente da fare, saltati,
/// bloccati dal preflight).
fn placeholder_action(operation: &Operation) -> StepAction {
    match operation {
        Operation::Fetch => StepAction::GitFetch,
        Operation::Pull { .. } => StepAction::GitPull { stash: None },
        Operation::Push { set_upstream, .. } => StepAction::GitPush {
            source: None,
            remote: String::new(),
            branch: String::new(),
            set_upstream: *set_upstream,
        },
        Operation::SwitchBranch { branch, .. } => StepAction::GitSwitch {
            branch: branch.clone(),
            mode: SwitchMode::Local,
            stash: None,
        },
        Operation::Rollback { .. } | Operation::RestoreStashes { .. } => {
            StepAction::GitRestoreStash {
                message: String::new(),
            }
        }
        Operation::Docker { mode } if mode.builds() => StepAction::DockerBuild {
            project_id: String::new(),
            target: String::new(),
            dockerfile: String::new(),
            context: String::new(),
            references: Vec::new(),
            platforms: Vec::new(),
            build_args: Vec::new(),
        },
        Operation::Docker { .. } => StepAction::DockerPush {
            target: String::new(),
            references: Vec::new(),
        },
        Operation::Ai { spec } => StepAction::AiSession {
            mode: spec.mode,
            services: Vec::new(),
        },
        Operation::AiDiscard { session_id } => StepAction::AiDiscard {
            session_id: session_id.clone(),
        },
        Operation::GithubCi { import } => StepAction::GithubCi {
            import: import.clone(),
        },
    }
}

fn placeholder_label(operation: &Operation) -> String {
    match operation {
        Operation::Fetch => "Fetch".into(),
        Operation::Pull { .. } => "Pull".into(),
        Operation::Push { commit: None, .. } => "Git push".into(),
        Operation::Push {
            commit: Some(_), ..
        } => "Commit & push".into(),
        Operation::SwitchBranch { branch, .. } => format!("Cambio branch → {branch}"),
        Operation::Rollback { .. } => "Rollback".into(),
        Operation::RestoreStashes { .. } => "Ripristino stash".into(),
        Operation::Docker { mode } => mode.label().into(),
        Operation::Ai { spec } => match spec.mode {
            crate::adapters::ai::AiMode::Analyze => "Analisi AI".into(),
            crate::adapters::ai::AiMode::Fix => "Fix AI".into(),
        },
        Operation::AiDiscard { .. } => "Scarta fix".into(),
        Operation::GithubCi { .. } => "CI GitHub".into(),
    }
}

/// Step del job dal piano: i servizi da eseguire hanno i loro step, gli altri uno step
/// già concluso con l'esito del preflight.
fn build_record(job_id: &str, resolved: &Resolved, planned: &PlannedJob) -> JobRecord {
    let now = now_ms();
    let mut steps = Vec::new();
    let mut seq = 0u32;
    let mut next_id = || {
        seq += 1;
        (format!("s{seq}"), seq)
    };
    // Step per nome (dipendenze tra servizi) e step di ogni servizio non eseguito.
    let mut by_key: HashMap<String, String> = HashMap::new();
    let mut placeholder_of: HashMap<usize, String> = HashMap::new();
    let mut pending_needs: Vec<(usize, Vec<String>)> = Vec::new();
    for (index, (plan, planned_steps)) in
        planned.plan.services.iter().zip(&planned.steps).enumerate()
    {
        let base = |id: String, seq: u32, label: String, action: StepAction| StepRecord {
            id,
            seq,
            service: plan.service.clone(),
            label,
            action,
            depends_on: Vec::new(),
            status: StepStatus::Pending,
            attempts: 0,
            note: None,
            error: None,
            data: StepData::default(),
            started_at: None,
            finished_at: None,
        };
        match &plan.outcome {
            PlannedOutcome::Run { .. } => {
                let mut previous: Option<String> = None;
                for step in planned_steps {
                    let (id, seq) = next_id();
                    let mut record = base(id.clone(), seq, step.label.clone(), step.action.clone());
                    if step.after_previous
                        && let Some(prev) = &previous
                    {
                        record.depends_on.push(prev.clone());
                    }
                    if let Some(key) = &step.key {
                        by_key.insert(key.clone(), id.clone());
                    }
                    if !step.needs.is_empty() {
                        pending_needs.push((steps.len(), step.needs.clone()));
                    }
                    previous = Some(id);
                    steps.push(record);
                }
            }
            outcome => {
                let (id, seq) = next_id();
                let mut record = base(
                    id,
                    seq,
                    placeholder_label(&resolved.operation),
                    placeholder_action(&resolved.operation),
                );
                record.finished_at = Some(now);
                match outcome {
                    PlannedOutcome::Noop { reason } => {
                        record.status = StepStatus::Succeeded;
                        record.note = Some(reason.clone());
                    }
                    PlannedOutcome::Skip { reason } => {
                        record.status = StepStatus::Skipped;
                        record.note = Some(reason.clone());
                    }
                    PlannedOutcome::Fail { error } => {
                        record.status = StepStatus::Failed;
                        record.note = Some("bloccato dal preflight".into());
                        record.error = Some(error.clone());
                    }
                    PlannedOutcome::Run { .. } => {}
                }
                placeholder_of.insert(index, record.id.clone());
                steps.push(record);
            }
        }
    }
    // Una dipendenza da un servizio non eseguito punta al suo step concluso (fallito o
    // saltato): chi ne dipende viene saltato. Una dipendenza fuori dal job (es. riprova
    // dei soli falliti) è già soddisfatta.
    for (position, needs) in pending_needs {
        for key in needs {
            let id = by_key.get(&key).cloned().or_else(|| {
                planned
                    .provides
                    .get(&key)
                    .and_then(|i| placeholder_of.get(i).cloned())
            });
            if let Some(id) = id
                && !steps[position].depends_on.contains(&id)
            {
                steps[position].depends_on.push(id);
            }
        }
    }
    JobRecord {
        id: job_id.to_owned(),
        title: resolved.title.clone(),
        node_id: resolved.node_id.clone(),
        operation: resolved.operation.clone(),
        policy: resolved.policy,
        status: JobStatus::Running,
        parent_id: resolved.parent_id.clone(),
        followups: model::Followups::default(),
        created_at: now,
        started_at: Some(now),
        finished_at: None,
        logs_purged: false,
        steps,
    }
}

/// Esegue un job, recupera un eventuale panic del driver, avvia il rollback automatico e
/// applica la retention dei log.
fn supervise(
    engine: Engine,
    job: Arc<ActiveJob>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
    Box::pin(async move {
        let inner = Arc::clone(&engine.inner);
        let handle = inner
            .rt
            .spawn(runner::drive(Arc::clone(&inner), Arc::clone(&job)));
        if let Err(err) = handle.await {
            let message = if err.is_panic() {
                let payload = err.into_panic();
                payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic senza messaggio".to_owned())
            } else {
                "driver interrotto".to_owned()
            };
            tracing::error!(%message, "panic nel driver di un job");
            if !inner.shutting_down.load(Ordering::SeqCst) {
                runner::recover_from_panic(Arc::clone(&inner), Arc::clone(&job), message).await;
            }
        }
        if inner.shutting_down.load(Ordering::SeqCst) {
            return;
        }
        let record = lock(&job.record).clone();
        let auto_rollback = match &record.operation {
            Operation::SwitchBranch { auto_rollback, .. } => {
                *auto_rollback || record.policy == ExecutionPolicy::AllOrNothing
            }
            _ => false,
        };
        if auto_rollback
            && matches!(
                record.status,
                JobStatus::Failed | JobStatus::PartiallyFailed
            )
            && !record.rollback_candidates().is_empty()
        {
            tracing::info!(job = %record.id, "rollback automatico");
            let request = JobRequest::Rollback {
                job_id: record.id.clone(),
            };
            if let Err(err) = engine.start(request).await {
                tracing::warn!(%err, job = %record.id, "rollback automatico non avviato");
            }
        }
        let retention = engine.clone();
        let _ = inner
            .rt
            .spawn_blocking(move || retention.apply_retention())
            .await;
    })
}

/// Al riavvio: i lock creati dai processi interrotti (dopo l'inizio dello step) vengono
/// rimossi; quelli più vecchi appartengono ad altri e non si toccano (§8.8).
fn cleanup_interrupted_locks(steps: &[journal::InterruptedStep]) {
    for step in steps {
        let Some(started) = step.started_at.and_then(|ms| u64::try_from(ms).ok()) else {
            continue;
        };
        let since = SystemTime::UNIX_EPOCH + Duration::from_millis(started);
        if let Ok(lock_path) = inspect::index_lock_path(Path::new(&step.service_path))
            && stale_lock(&lock_path, since)
        {
            match std::fs::remove_file(&lock_path) {
                Ok(()) => {
                    tracing::warn!(path = %lock_path.display(), job = %step.job_id, "rimosso index.lock del job interrotto")
                }
                Err(err) => {
                    tracing::warn!(%err, path = %lock_path.display(), "index.lock non rimosso")
                }
            }
        }
    }
}

/// Unione dei branch (letti con gix, in parallelo).
fn branch_union(node: ResolvedNode) -> BranchUnion {
    let inspected: Vec<(
        ServiceRef,
        std::result::Result<inspect::RepoInspection, String>,
    )> = node
        .services
        .into_par_iter()
        .map(|s| {
            let repo = inspect::inspect(Path::new(&s.path));
            (s, repo)
        })
        .collect();
    let mut branches: HashMap<String, BranchAvailability> = HashMap::new();
    let mut services = Vec::new();
    let mut table: Vec<(String, String, u8)> = Vec::new();
    for (service, repo) in inspected {
        match repo {
            Ok(repo) => {
                for name in &repo.local_branches {
                    table.push((name.clone(), service.id.clone(), 0));
                }
                let mut remote_seen = HashSet::new();
                for rb in &repo.remote_branches {
                    if rb.branch != "HEAD"
                        && !repo.has_local(&rb.branch)
                        && remote_seen.insert(rb.branch.clone())
                    {
                        table.push((rb.branch.clone(), service.id.clone(), 1));
                    }
                }
                if let Some(current) = &repo.branch {
                    table.push((current.clone(), service.id.clone(), 2));
                }
                services.push(ServiceBranches {
                    service,
                    current: repo.branch.clone(),
                    default_branch: repo.default_branch.clone(),
                    error: None,
                });
            }
            Err(error) => services.push(ServiceBranches {
                service,
                current: None,
                default_branch: None,
                error: Some(error),
            }),
        }
    }
    for (name, service, kind) in table {
        let item = branches
            .entry(name.clone())
            .or_insert_with(|| BranchAvailability {
                name,
                local: Vec::new(),
                remote_only: Vec::new(),
                current: Vec::new(),
            });
        match kind {
            0 => item.local.push(service),
            1 => item.remote_only.push(service),
            _ => item.current.push(service),
        }
    }
    let mut branches: Vec<BranchAvailability> = branches.into_values().collect();
    branches.sort_by(|a, b| {
        let count = |x: &BranchAvailability| x.local.len() + x.remote_only.len();
        count(b)
            .cmp(&count(a))
            .then(b.current.len().cmp(&a.current.len()))
            .then(a.name.cmp(&b.name))
    });
    BranchUnion {
        label: node.label,
        services,
        branches,
    }
}

#[cfg(test)]
mod tests {
    use super::model::{DockerMode, JobPlan, ServicePlan};
    use super::plan::PlannedStep;
    use super::*;
    use crate::errors::codes;

    fn service(id: &str) -> ServiceRef {
        ServiceRef {
            id: id.into(),
            name: id.into(),
            path: format!("/ws/{id}"),
            project: "p".into(),
        }
    }

    fn plan(id: &str, outcome: PlannedOutcome) -> ServicePlan {
        ServicePlan {
            service: service(id),
            current_branch: None,
            dirty: None,
            will_stash: false,
            checks: Vec::new(),
            images: Vec::new(),
            commit: None,
            outcome,
        }
    }

    fn build(key: &str, needs: &[&str]) -> PlannedStep {
        PlannedStep {
            label: format!("Build {key}"),
            action: StepAction::DockerPush {
                target: key.into(),
                references: Vec::new(),
            },
            after_previous: false,
            key: Some(key.into()),
            needs: needs.iter().map(|n| (*n).to_owned()).collect(),
        }
    }

    #[test]
    fn cross_service_dependencies_become_step_edges() {
        let run = || PlannedOutcome::Run {
            description: String::new(),
        };
        let operation = Operation::Docker {
            mode: DockerMode::BuildPush,
        };
        let planned = PlannedJob {
            plan: JobPlan {
                kind: operation.kind(),
                title: "t".into(),
                policy: ExecutionPolicy::ContinueOnError,
                services: vec![
                    plan("base", run()),
                    plan("api", run()),
                    plan(
                        "rotto",
                        PlannedOutcome::Fail {
                            error: OpError::new(codes::DOCKER_DOCKERFILE_NOT_FOUND),
                        },
                    ),
                    plan("web", run()),
                ],
                checks: Vec::new(),
                warnings: Vec::new(),
                runnable: 3,
                blocked: None,
            },
            steps: vec![
                vec![build("b:base", &[])],
                // Dipende da base (nel job) e da un target fuori dal job (già costruito).
                vec![build("b:api", &["b:base", "b:altrove"])],
                vec![],
                // Dipende da un servizio bloccato dal preflight.
                vec![build("b:web", &["b:rotto"])],
            ],
            provides: HashMap::from([
                ("b:base".to_owned(), 0),
                ("b:api".to_owned(), 1),
                ("b:rotto".to_owned(), 2),
                ("b:web".to_owned(), 3),
            ]),
        };
        let resolved = Resolved {
            operation,
            title: "t".into(),
            policy: ExecutionPolicy::ContinueOnError,
            node_id: None,
            parent_id: None,
            services: Vec::new(),
        };
        let record = build_record("j1", &resolved, &planned);
        let id_of = |service: &str| {
            record
                .steps
                .iter()
                .find(|s| s.service.id == service)
                .unwrap()
                .id
                .clone()
        };
        let step = |service: &str| {
            record
                .steps
                .iter()
                .find(|s| s.service.id == service)
                .unwrap()
        };
        assert!(step("base").depends_on.is_empty());
        assert_eq!(step("api").depends_on, vec![id_of("base")]);
        assert_eq!(step("rotto").status, StepStatus::Failed);
        assert_eq!(step("web").depends_on, vec![id_of("rotto")]);
    }
}
