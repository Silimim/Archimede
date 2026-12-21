//! Esecuzione dei job: DAG di step, semafori per risorsa, un solo step alla volta per
//! repository, retry con backoff, politiche, annullamento, isolamento dei panic e journal
//! scritto prima di ogni transizione (§8.4, §8.8, §11.4).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use super::ai_ops;
use super::clock::{format_utc, now_ms, random_unit};
use super::config::EngineConfig;
use super::docker_ops;
use super::git_ops;
use super::journal;
use super::model::{
    ExecutionPolicy, JobStatus, JobSummary, OpenError, OpsOverlay, Resource, ServiceRef,
    ServiceResolver, StepData, StepStatus,
};
use super::steps::{JobRecord, RepoAccess, StepAction, StepRecord};
use crate::Database;
use crate::adapters::ai::{AiProvider, ProviderHealth};
use crate::adapters::docker::settings::SecretStore;
use crate::adapters::git::cli::{GitCli, stale_lock};
use crate::adapters::git::inspect;
use crate::errors::report::{ErrorReport, excerpt, format_ms};
use crate::errors::{OpError, codes};
use crate::logs::{JobLogs, LogStore, Redactor, StepLog, Stream};
use crate::process::{self, LineSink, ProcessEnd, ProcessOutput, ProcessSpec};

/// Intervallo di raccolta degli aggiornamenti verso la UI.
const FLUSH_INTERVAL: Duration = Duration::from_millis(60);
/// Righe di log lette per l'estratto del report.
const REPORT_LINES: usize = 400;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Evento dell'engine verso la shell.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    /// Un job è cambiato (eventi raccolti a lotti, ~60 ms).
    JobUpdated(JobSummary),
    /// Un job è terminato (per le notifiche di sistema).
    JobFinished(JobSummary),
    /// Sono cambiati i servizi in esecuzione o gli errori aperti.
    Overlay(OpsOverlay),
    /// Una sessione AI è cambiata (creata, conclusa, fix accettato o scartato).
    AiSession(Box<super::ai_session::AiSession>),
}

/// Destinatario degli eventi dell'engine.
pub type EngineSink = Arc<dyn Fn(EngineEvent) + Send + Sync>;

/// Un job in esecuzione.
pub(crate) struct ActiveJob {
    pub record: Mutex<JobRecord>,
    pub cancel: CancellationToken,
    pub logs: Arc<JobLogs>,
}

/// Stato condiviso dell'engine.
pub(crate) struct Inner {
    pub db: Arc<Mutex<Database>>,
    pub config: EngineConfig,
    pub logs: LogStore,
    pub resolver: Arc<dyn ServiceResolver>,
    pub secrets: Arc<dyn SecretStore>,
    pub data_dir: std::path::PathBuf,
    pub sink: EngineSink,
    pub rt: Handle,
    pub semaphores: HashMap<Resource, Arc<Semaphore>>,
    pub repo_locks: Mutex<HashMap<String, Arc<tokio::sync::RwLock<()>>>>,
    pub active: Mutex<HashMap<String, Arc<ActiveJob>>>,
    pub open_errors: Mutex<BTreeMap<String, Vec<OpenError>>>,
    pub git: tokio::sync::Mutex<Option<GitCli>>,
    pub shutting_down: AtomicBool,
    pub dirty_jobs: Mutex<BTreeSet<String>>,
    pub flush_scheduled: AtomicBool,
    pub last_overlay: Mutex<Option<OpsOverlay>>,
    /// Provider AI (sostituibile: test con un `agy` finto).
    pub ai: std::sync::RwLock<Arc<dyn AiProvider>>,
    /// Client GitHub per i log della CI (Fase 6), se autenticato.
    pub github: std::sync::RwLock<Option<Arc<crate::adapters::github::api::GithubApi>>>,
    /// Ultimo stato del provider AI, con l'istante della verifica.
    pub ai_health: tokio::sync::Mutex<Option<(std::time::Instant, ProviderHealth)>>,
}

impl Inner {
    /// Scrive nel journal (niente scritture durante la chiusura dell'app: i job sono già
    /// stati registrati come interrotti).
    pub fn journal<T>(&self, f: impl FnOnce(&mut Database) -> crate::Result<T>) -> Option<T> {
        if self.shutting_down.load(Ordering::SeqCst) {
            return None;
        }
        let mut db = lock(&self.db);
        match f(&mut db) {
            Ok(value) => Some(value),
            Err(err) => {
                tracing::error!(%err, "journal non aggiornato");
                None
            }
        }
    }

    /// Provider AI corrente.
    pub fn ai_provider(&self) -> Arc<dyn AiProvider> {
        Arc::clone(&self.ai.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// git rilevato (riprovato a ogni richiesta finché non c'è).
    pub async fn git_cli(&self) -> Result<GitCli, OpError> {
        let mut cached = self.git.lock().await;
        if let Some(git) = cached.as_ref() {
            return Ok(git.clone());
        }
        let git = GitCli::detect().await?;
        *cached = Some(git.clone());
        Ok(git)
    }

    fn repo_lock(&self, service_id: &str) -> Arc<tokio::sync::RwLock<()>> {
        Arc::clone(
            lock(&self.repo_locks)
                .entry(service_id.to_owned())
                .or_default(),
        )
    }

    /// Modifica uno step: journal, poi memoria, poi notifica.
    pub fn update_step(
        self: &Arc<Self>,
        job: &ActiveJob,
        step_id: &str,
        f: impl FnOnce(&mut StepRecord),
    ) {
        let job_id = {
            let mut record = lock(&job.record);
            let job_id = record.id.clone();
            let Some(step) = record.step_mut(step_id) else {
                return;
            };
            let mut next = step.clone();
            f(&mut next);
            self.journal(|db| journal::update_step(db.connection(), &job_id, &next));
            *step = next;
            job_id
        };
        self.touch(&job_id);
    }

    /// Modifica un job: journal, poi memoria, poi notifica.
    pub fn update_job(self: &Arc<Self>, job: &ActiveJob, f: impl FnOnce(&mut JobRecord)) {
        let job_id = {
            let mut record = lock(&job.record);
            let mut next = record.clone();
            f(&mut next);
            self.journal(|db| journal::update_job(db.connection(), &next));
            *record = next;
            record.id.clone()
        };
        self.touch(&job_id);
    }

    fn finish_step(
        self: &Arc<Self>,
        job: &ActiveJob,
        step_id: &str,
        status: StepStatus,
        note: Option<String>,
        error: Option<OpError>,
    ) {
        self.update_step(job, step_id, |s| {
            s.status = status;
            s.note = note;
            s.error = error;
            s.finished_at = Some(now_ms());
        });
    }

    /// Segna un job da notificare e programma l'invio a lotti.
    pub fn touch(self: &Arc<Self>, job_id: &str) {
        lock(&self.dirty_jobs).insert(job_id.to_owned());
        if !self.flush_scheduled.swap(true, Ordering::SeqCst) {
            let inner = Arc::clone(self);
            self.rt.spawn(async move {
                tokio::time::sleep(FLUSH_INTERVAL).await;
                inner.flush_scheduled.store(false, Ordering::SeqCst);
                inner.flush();
            });
        }
    }

    /// Invia gli aggiornamenti in sospeso.
    pub fn flush(&self) {
        let ids = std::mem::take(&mut *lock(&self.dirty_jobs));
        for id in ids {
            if let Some(summary) = self.summary_of(&id) {
                (self.sink)(EngineEvent::JobUpdated(summary));
            }
        }
        self.flush_overlay();
    }

    /// Invia la sovrapposizione se è cambiata.
    pub fn flush_overlay(&self) {
        let overlay = self.overlay();
        let mut last = lock(&self.last_overlay);
        if last.as_ref() != Some(&overlay) {
            *last = Some(overlay.clone());
            drop(last);
            (self.sink)(EngineEvent::Overlay(overlay));
        }
    }

    /// Vista di un job (dalla memoria se attivo, altrimenti dal journal).
    pub fn summary_of(&self, job_id: &str) -> Option<JobSummary> {
        if let Some(job) = lock(&self.active).get(job_id).cloned() {
            return Some(lock(&job.record).summary());
        }
        let db = lock(&self.db);
        journal::load_job(db.connection(), job_id)
            .ok()
            .map(|j| j.summary())
    }

    /// Servizi in esecuzione ed errori aperti.
    pub fn overlay(&self) -> OpsOverlay {
        let mut running = BTreeSet::new();
        let mut analyzing = BTreeSet::new();
        let jobs: Vec<Arc<ActiveJob>> = lock(&self.active).values().cloned().collect();
        for job in jobs {
            for step in &lock(&job.record).steps {
                if !step.status.is_active() {
                    continue;
                }
                match &step.action {
                    StepAction::AiSession { services, .. } => {
                        analyzing.extend(services.iter().cloned());
                    }
                    _ => {
                        running.insert(step.service.id.clone());
                    }
                }
            }
        }
        OpsOverlay {
            running,
            errors: lock(&self.open_errors).clone(),
            analyzing,
        }
    }

    pub fn open_error(&self, job_id: &str, step: &StepRecord, err: &OpError) {
        if err.is_cancellation() || !step.action.opens_errors() {
            return;
        }
        let open = OpenError {
            service_id: step.service.id.clone(),
            slot: step.action.slot().to_owned(),
            job_id: job_id.to_owned(),
            step_id: step.id.clone(),
            code: err.code.clone(),
            message: err.message.clone(),
            #[allow(clippy::cast_precision_loss)]
            created_at: now_ms() as f64,
        };
        self.journal(|db| journal::set_open_error(db.connection(), &open));
        let mut errors = lock(&self.open_errors);
        let list = errors.entry(open.service_id.clone()).or_default();
        list.retain(|e| e.slot != open.slot);
        list.push(open);
    }

    pub(crate) fn clear_errors(&self, service_id: &str, slots: &[&str]) {
        self.journal(|db| journal::clear_open_errors(db.connection(), service_id, slots));
        let mut errors = lock(&self.open_errors);
        if let Some(list) = errors.get_mut(service_id) {
            list.retain(|e| !slots.contains(&e.slot.as_str()));
            if list.is_empty() {
                errors.remove(service_id);
            }
        }
    }

    /// Dopo un ripristino di stash riuscito, il job che l'aveva creato non lo propone più.
    pub(crate) fn mark_stash_restored(
        self: &Arc<Self>,
        source_job: &str,
        service_id: &str,
        message: &str,
    ) {
        let update = |record: &mut JobRecord| -> Vec<StepRecord> {
            let mut changed = Vec::new();
            for step in &mut record.steps {
                if step.service.id == service_id && step.data.stash.as_deref() == Some(message) {
                    step.data.stash_restored = true;
                    changed.push(step.clone());
                }
            }
            changed
        };
        let active = lock(&self.active).get(source_job).cloned();
        let changed = if let Some(job) = active {
            update(&mut lock(&job.record))
        } else {
            let db = lock(&self.db);
            match journal::load_job(db.connection(), source_job) {
                Ok(mut record) => update(&mut record),
                Err(_) => Vec::new(),
            }
        };
        for step in &changed {
            self.journal(|db| journal::update_step(db.connection(), source_job, step));
        }
        if !changed.is_empty() {
            self.touch(source_job);
        }
    }
}

/// Programma eseguito da uno step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    /// `git`: un processo interrotto può lasciare `index.lock`.
    Git,
    /// `docker`.
    Docker,
    /// Il provider AI (`agy`): usa anche git per lo stato e il branch di fix.
    Ai,
}

/// Contesto di esecuzione di un tentativo di uno step.
pub(crate) struct StepContext {
    pub inner: Arc<Inner>,
    pub job: Arc<ActiveJob>,
    pub step_id: String,
    pub service: ServiceRef,
    pub log: Arc<StepLog>,
    pub cancel: CancellationToken,
    pub timeout: Duration,
    pub git: Option<GitCli>,
    /// Redazione di questo step (con i segreti dei build arg).
    pub redactor: Redactor,
    /// Programma (per il codice di "non trovato" e la pulizia dei lock).
    pub tool: Tool,
}

pub(crate) struct LogSink(pub Arc<StepLog>);

impl LineSink for LogSink {
    fn line(&self, stream: Stream, text: &str) {
        self.0.push(stream, text);
    }
}

impl StepContext {
    /// Registra dati dello step (journal prima di proseguire).
    pub fn record(&self, f: impl FnOnce(&mut StepData)) {
        self.inner
            .update_step(&self.job, &self.step_id, |s| f(&mut s.data));
    }

    /// Esegue git nel repository del servizio.
    pub async fn git(&self, args: &[&str], capture: bool) -> Result<ProcessOutput, OpError> {
        let git = self
            .git
            .as_ref()
            .ok_or_else(|| OpError::new(codes::ENV_GIT_MISSING))?;
        let mut spec = git.command(
            Path::new(&self.service.path),
            args.iter().copied(),
            self.timeout,
        );
        if capture {
            spec = spec.capture_stdout();
        }
        self.run(spec).await
    }

    /// Esegue un processo con log, timeout e annullamento. `Err` solo per avvio fallito,
    /// timeout, annullamento o terminazione esterna; un exit code diverso da zero è un
    /// `Ok` da classificare.
    pub async fn run(&self, spec: ProcessSpec) -> Result<ProcessOutput, OpError> {
        let redactor = &self.redactor;
        let command = redactor.redact(&spec.display()).into_owned();
        self.log.system(&format!("$ {command}"));
        let sink: Arc<dyn LineSink> = Arc::new(LogSink(Arc::clone(&self.log)));
        let mut out = process::run(&spec, sink, &self.cancel).await.map_err(|e| {
            let code = if process::cwd_too_long(&e, &spec) {
                codes::ENV_PATH_TOO_LONG
            } else if e.kind() == std::io::ErrorKind::NotFound {
                match self.tool {
                    Tool::Git => codes::ENV_GIT_MISSING,
                    Tool::Docker => codes::ENV_DOCKER_MISSING,
                    Tool::Ai => codes::AI_CLI_MISSING,
                }
            } else {
                codes::PROCESS_SPAWN_FAILED
            };
            let mut err = OpError::new(code).with_detail(e.to_string());
            err.command = Some(command.clone());
            err
        })?;
        out.command.clone_from(&command);
        out.tail = out
            .tail
            .iter()
            .map(|l| redactor.redact(l).into_owned())
            .collect();
        if out.interrupted() && self.tool != Tool::Docker {
            self.cleanup_lock(out.started_at).await;
        }
        let duration = format_ms(u64::try_from(out.duration.as_millis()).unwrap_or(u64::MAX));
        let fail = |code: &str, detail: String| {
            let mut err = OpError::new(code).with_detail(detail);
            err.command = Some(command.clone());
            err
        };
        match out.end {
            ProcessEnd::Exited(code) => {
                self.log.system(&format!("exit {code} · {duration}"));
                Ok(out)
            }
            ProcessEnd::TimedOut => {
                self.log.system(&format!(
                    "Tempo massimo superato ({duration}): processo terminato"
                ));
                Err(fail(
                    codes::PROCESS_TIMEOUT,
                    format!("oltre {} s", self.timeout.as_secs()),
                ))
            }
            ProcessEnd::Cancelled => {
                self.log.system("Annullato: processo terminato");
                Err(fail(codes::CANCELLED, String::new()))
            }
            ProcessEnd::Killed => Err(fail(codes::PROCESS_KILLED, String::new())),
        }
    }

    /// Un processo interrotto può lasciare `index.lock`: se è nostro (creato dopo l'avvio
    /// del processo) lo si rimuove, altrimenti non si tocca (§8.8).
    async fn cleanup_lock(&self, since: std::time::SystemTime) {
        let path = std::path::PathBuf::from(&self.service.path);
        let log = Arc::clone(&self.log);
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(lock_path) = inspect::index_lock_path(&path)
                && stale_lock(&lock_path, since)
            {
                match std::fs::remove_file(&lock_path) {
                    Ok(()) => log.system(&format!(
                        "Rimosso {} lasciato dal processo interrotto",
                        lock_path.display()
                    )),
                    Err(err) => log.system(&format!(
                        "Impossibile rimuovere {}: {err}",
                        lock_path.display()
                    )),
                }
            }
        })
        .await;
    }
}

/// Guida un job fino alla fine.
pub(crate) async fn drive(inner: Arc<Inner>, job: Arc<ActiveJob>) {
    let policy = lock(&job.record).policy;
    let mut set: JoinSet<StepStatus> = JoinSet::new();
    let mut tasks: HashMap<tokio::task::Id, String> = HashMap::new();
    let mut halted = false;
    let mut cancel_seen = false;
    loop {
        // Step pronti, con la prima dipendenza non riuscita (se c'è).
        let ready: Vec<(String, Option<(String, String)>)> = {
            let record = lock(&job.record);
            record
                .steps
                .iter()
                .filter(|s| s.status == StepStatus::Pending)
                .filter_map(|s| {
                    let deps: Vec<&StepRecord> =
                        s.depends_on.iter().filter_map(|d| record.step(d)).collect();
                    deps.iter().all(|d| d.status.is_terminal()).then(|| {
                        let failed = deps
                            .iter()
                            .find(|d| d.status != StepStatus::Succeeded)
                            .map(|d| (d.id.clone(), dependency_name(s, d)));
                        (s.id.clone(), failed)
                    })
                })
                .collect()
        };
        let progressed = !ready.is_empty();
        for (step_id, failed_dep) in ready {
            if job.cancel.is_cancelled() {
                inner.finish_step(
                    &job,
                    &step_id,
                    StepStatus::Cancelled,
                    Some("annullato prima di partire".into()),
                    None,
                );
            } else if halted {
                inner.finish_step(
                    &job,
                    &step_id,
                    StepStatus::Cancelled,
                    Some("non eseguito: un altro step è fallito (fail fast)".into()),
                    None,
                );
            } else if let Some((dep_id, dep_name)) = failed_dep {
                inner.update_step(&job, &step_id, |s| {
                    s.status = StepStatus::Skipped;
                    s.note = Some(format!("saltato: {dep_name} non è riuscito"));
                    s.data.blocked_by = Some(dep_id);
                    s.finished_at = Some(now_ms());
                });
            } else {
                inner.update_step(&job, &step_id, |s| s.status = StepStatus::Queued);
                let handle = set.spawn(run_step(
                    Arc::clone(&inner),
                    Arc::clone(&job),
                    step_id.clone(),
                ));
                tasks.insert(handle.id(), step_id);
            }
        }
        if set.is_empty() {
            let leftover: Vec<String> = lock(&job.record)
                .steps
                .iter()
                .filter(|s| s.status == StepStatus::Pending)
                .map(|s| s.id.clone())
                .collect();
            if leftover.is_empty() {
                break;
            }
            if !progressed {
                // Dipendenze che non si concluderanno mai (non dovrebbe succedere).
                for step_id in leftover {
                    inner.finish_step(
                        &job,
                        &step_id,
                        StepStatus::Skipped,
                        Some("saltato: dipendenze non risolvibili".into()),
                        None,
                    );
                }
                break;
            }
            // Nuovi step pronti (dipendenze appena concluse): si ricomincia.
            continue;
        }
        tokio::select! {
            joined = set.join_next_with_id() => {
                let failed = match joined {
                    Some(Ok((id, status))) => {
                        tasks.remove(&id);
                        status == StepStatus::Failed
                    }
                    Some(Err(err)) => {
                        let step_id = tasks.remove(&err.id());
                        let message = panic_message(err);
                        tracing::error!(?step_id, %message, "panic in uno step");
                        if let Some(step_id) = step_id {
                            let error = OpError::new(codes::INTERNAL_PANIC).with_detail(message);
                            inner.finish_step(&job, &step_id, StepStatus::Failed, None, Some(error));
                        }
                        true
                    }
                    None => false,
                };
                if failed && policy != ExecutionPolicy::ContinueOnError && !halted {
                    halted = true;
                    // Fail fast: gli step in coda non partono, quelli in corso finiscono.
                }
            }
            () = job.cancel.cancelled(), if !cancel_seen => {
                cancel_seen = true;
            }
        }
    }
    finalize(inner, job).await;
}

/// Come chiamare la dipendenza non riuscita nella nota dello step saltato.
fn dependency_name(step: &StepRecord, dep: &StepRecord) -> String {
    if dep.service.id == step.service.id {
        "lo step precedente".to_owned()
    } else {
        format!("«{}» di {}", dep.label, dep.service.name)
    }
}

fn panic_message(err: tokio::task::JoinError) -> String {
    if !err.is_panic() {
        return "task interrotto".to_owned();
    }
    let payload = err.into_panic();
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic senza messaggio".to_owned())
}

async fn run_step(inner: Arc<Inner>, job: Arc<ActiveJob>, step_id: String) -> StepStatus {
    let (job_id, step) = {
        let record = lock(&job.record);
        match record.step(&step_id) {
            Some(step) => (record.id.clone(), step.clone()),
            None => return StepStatus::Skipped,
        }
    };
    let cancel = job.cancel.clone();
    let cancelled = |inner: &Arc<Inner>| {
        inner.finish_step(
            &job,
            &step_id,
            StepStatus::Cancelled,
            Some("annullato".into()),
            Some(OpError::new(codes::CANCELLED)),
        );
        StepStatus::Cancelled
    };

    let resource = step.action.resource();
    let timeout = inner.config.timeouts.of(resource);
    // Git modifica il repository (accesso esclusivo); le build lo leggono (accesso
    // condiviso: più build dello stesso repository insieme); il push non lo tocca.
    let repo_lock = inner.repo_lock(&step.service.id);
    let _repo: Option<Box<dyn Send>> = match step.action.repo_access() {
        RepoAccess::Exclusive => tokio::select! {
            guard = Arc::clone(&repo_lock).write_owned() => Some(Box::new(guard)),
            () = cancel.cancelled() => return cancelled(&inner),
        },
        RepoAccess::Shared => tokio::select! {
            guard = Arc::clone(&repo_lock).read_owned() => Some(Box::new(guard)),
            () = cancel.cancelled() => return cancelled(&inner),
        },
        RepoAccess::None => None,
    };
    let tool = match &step.action {
        StepAction::DockerBuild { .. } | StepAction::DockerPush { .. } => Tool::Docker,
        StepAction::AiSession { .. } => Tool::Ai,
        _ => Tool::Git,
    };
    let git = match tool {
        Tool::Git | Tool::Ai => inner.git_cli().await.ok(),
        Tool::Docker => None,
    };
    let semaphore = inner
        .semaphores
        .get(&resource)
        .cloned()
        .unwrap_or_else(|| Arc::new(Semaphore::new(1)));
    let retry = inner.config.retry;
    let mut attempt = step.attempts;
    loop {
        let permit = tokio::select! {
            permit = Arc::clone(&semaphore).acquire_owned() => permit.ok(),
            () = cancel.cancelled() => return cancelled(&inner),
        };
        attempt += 1;
        inner.update_step(&job, &step_id, |s| {
            s.status = StepStatus::Running;
            s.attempts = attempt;
            s.started_at.get_or_insert_with(now_ms);
        });
        // I valori segreti dei build arg (letti ora, mai salvati) sono redatti nei log.
        let (secret_env, redactor) = match &step.action {
            StepAction::DockerBuild {
                project_id,
                build_args,
                ..
            } => {
                let env = docker_ops::secret_values(&inner, project_id, build_args).await;
                let redactor = inner
                    .logs
                    .redactor()
                    .with_secrets(env.iter().map(|(_, v)| v.as_str()));
                (env, redactor)
            }
            _ => (Vec::new(), inner.logs.redactor().clone()),
        };
        let log = match job.logs.step(&step_id, attempt, redactor.clone()) {
            Ok(log) => log,
            Err(err) => {
                let error = OpError::new(codes::INTERNAL_IO).with_detail(err.to_string());
                inner.finish_step(
                    &job,
                    &step_id,
                    StepStatus::Failed,
                    None,
                    Some(error.clone()),
                );
                inner.open_error(&job_id, &step, &error);
                return StepStatus::Failed;
            }
        };
        log.system(&format!(
            "Tentativo {attempt} · {} · {}/{} · {}",
            step.label, step.service.project, step.service.name, step.service.path
        ));
        let ctx = StepContext {
            inner: Arc::clone(&inner),
            job: Arc::clone(&job),
            step_id: step_id.clone(),
            service: step.service.clone(),
            log: Arc::clone(&log),
            cancel: cancel.clone(),
            timeout,
            git: git.clone(),
            redactor,
            tool,
        };
        let result = match &step.action {
            StepAction::GitFetch
            | StepAction::GitPull { .. }
            | StepAction::GitCommit { .. }
            | StepAction::GitPush { .. }
            | StepAction::GitSwitch { .. }
            | StepAction::GitRestoreStash { .. } => git_ops::execute(&ctx, &step.action).await,
            StepAction::DockerBuild { .. } | StepAction::DockerPush { .. } => {
                docker_ops::execute(&ctx, &step.action, &secret_env).await
            }
            StepAction::AiSession { .. } | StepAction::AiDiscard { .. } => {
                ai_ops::execute(&ctx, &step.action).await
            }
            StepAction::GithubCi { import } => super::github_ops::execute(&ctx, import).await,
        };
        drop(permit);
        match result {
            Ok(note) => {
                log.system("Step completato");
                log.close();
                let note = match (attempt, note) {
                    (1, note) => note,
                    (n, Some(note)) => Some(format!("{note} · riuscito al {n}° tentativo")),
                    (n, None) => Some(format!("riuscito al {n}° tentativo")),
                };
                inner.finish_step(&job, &step_id, StepStatus::Succeeded, note, None);
                inner.clear_errors(&step.service.id, step.action.clears());
                if let StepAction::GitRestoreStash { message } = &step.action
                    && let Some(source) = source_job(&job)
                {
                    inner.mark_stash_restored(&source, &step.service.id, message);
                }
                return StepStatus::Succeeded;
            }
            Err(err) if err.is_cancellation() => {
                log.close();
                return cancelled(&inner);
            }
            Err(err) => {
                // Niente retry automatici per l'AI: ogni tentativo consuma quota (§9).
                let allowed = if resource == Resource::Ai {
                    0
                } else if err.code == codes::PROCESS_TIMEOUT {
                    retry.timeout_retries
                } else if err.retryable {
                    retry.max_retries
                } else {
                    0
                };
                if attempt <= allowed && !cancel.is_cancelled() {
                    let delay = retry.delay(attempt, err.retry_after_ms, random_unit());
                    let wait = format_ms(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX));
                    log.system(&format!(
                        "{}: errore transitorio, nuovo tentativo tra {wait} ({attempt}/{allowed})",
                        err.code
                    ));
                    log.close();
                    inner.update_step(&job, &step_id, |s| {
                        s.status = StepStatus::Retrying;
                        s.note = Some(format!("{}: nuovo tentativo tra {wait}", err.code));
                        s.error = Some(err.clone());
                    });
                    tokio::select! {
                        () = tokio::time::sleep(delay) => continue,
                        () = cancel.cancelled() => return cancelled(&inner),
                    }
                }
                log.system(&format!("Step fallito: {err}"));
                log.close();
                let note = (attempt > 1).then(|| format!("fallito dopo {attempt} tentativi"));
                inner.finish_step(&job, &step_id, StepStatus::Failed, note, Some(err.clone()));
                inner.open_error(&job_id, &step, &err);
                return StepStatus::Failed;
            }
        }
    }
}

fn source_job(job: &ActiveJob) -> Option<String> {
    match &lock(&job.record).operation {
        super::model::Operation::Rollback { source_job, .. }
        | super::model::Operation::RestoreStashes { source_job, .. } => Some(source_job.clone()),
        _ => None,
    }
}

/// Esito del job dagli esiti degli step.
pub(crate) fn job_outcome(record: &JobRecord, cancelled: bool) -> JobStatus {
    let counts = record.counts();
    if cancelled && counts.cancelled > 0 {
        JobStatus::Cancelled
    } else if counts.failed == 0 {
        JobStatus::Succeeded
    } else if counts.succeeded == 0 {
        JobStatus::Failed
    } else {
        JobStatus::PartiallyFailed
    }
}

/// Chiude un job: esito nel journal, report degli step falliti, compressione dei log.
pub(crate) async fn finalize(inner: Arc<Inner>, job: Arc<ActiveJob>) -> JobSummary {
    let cancelled = job.cancel.is_cancelled();
    inner.update_job(&job, |j| {
        j.status = job_outcome(j, cancelled);
        j.finished_at = Some(now_ms());
    });
    let record = lock(&job.record).clone();

    // Report Markdown degli step falliti, accanto al log (§8.6), poi compressione.
    let git = inner.git_cli().await.ok();
    let docker_failed = record.steps.iter().any(|s| {
        s.status == StepStatus::Failed
            && matches!(
                s.action.resource(),
                Resource::DockerBuild | Resource::DockerPush
            )
    });
    let docker_tools = if docker_failed {
        docker_ops::describe_tools().await
    } else {
        Vec::new()
    };
    let reports_inner = Arc::clone(&inner);
    let reports_record = record.clone();
    let _ = tokio::task::spawn_blocking(move || {
        reports_inner.logs.finish_job(&reports_record.id);
        write_reports(&reports_inner, &reports_record, git.as_ref(), &docker_tools);
        ai_ops::finish_session(&reports_inner, &reports_record);
    })
    .await;

    lock(&inner.active).remove(&record.id);
    inner.touch(&record.id);
    inner.flush();
    let summary = record.summary();
    (inner.sink)(EngineEvent::JobFinished(summary.clone()));
    summary
}

fn write_reports(inner: &Inner, record: &JobRecord, git: Option<&GitCli>, docker: &[String]) {
    let mut tools = Vec::new();
    if let Some(git) = git {
        tools.push(git.describe());
    }
    tools.extend(docker.iter().cloned());
    tools.push(format!(
        "{} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    for step in &record.steps {
        let Some(error) = step
            .error
            .as_ref()
            .filter(|_| step.status == StepStatus::Failed)
        else {
            continue;
        };
        let attempt = step.attempts.max(1);
        let log_path = inner
            .logs
            .step_log_path(&record.id, &step.id, attempt)
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let lines: Vec<String> = inner
            .logs
            .read_step(&record.id, &step.id, attempt, REPORT_LINES)
            .map(|page| page.lines.into_iter().map(|l| l.text).collect())
            .unwrap_or_default();
        let repo = inspect::inspect(Path::new(&step.service.path)).ok();
        let report = ErrorReport {
            error: error.clone(),
            service: format!("{}/{}", step.service.project, step.service.name),
            job_title: record.title.clone(),
            job_started: format_utc(record.created_at),
            duration_ms: match (step.started_at, step.finished_at) {
                (Some(a), Some(b)) => u64::try_from(b - a).ok(),
                _ => None,
            },
            attempts: step.attempts,
            repo_path: step.service.path.clone(),
            branch: repo.as_ref().and_then(|r| r.branch.clone()),
            head: repo
                .as_ref()
                .and_then(|r| r.head.as_ref().map(|h| h.chars().take(7).collect())),
            dirty: repo.as_ref().and_then(|r| r.dirty.as_ref().ok().copied()),
            tools: tools.clone(),
            excerpt: excerpt(&lines),
            log_path,
        };
        if let Err(err) = inner
            .logs
            .write_report(&record.id, &step.id, &report.to_markdown())
        {
            tracing::warn!(%err, job = %record.id, step = %step.id, "report non scritto");
        }
    }
}

/// Dopo un panic nel driver: i task degli step sono già stati interrotti (e i loro processi
/// terminati); gli step non conclusi falliscono con `INTERNAL_PANIC` e il job si chiude.
pub(crate) async fn recover_from_panic(inner: Arc<Inner>, job: Arc<ActiveJob>, message: String) {
    let open: Vec<String> = lock(&job.record)
        .steps
        .iter()
        .filter(|s| !s.status.is_terminal())
        .map(|s| s.id.clone())
        .collect();
    for step_id in open {
        let error = OpError::new(codes::INTERNAL_PANIC).with_detail(message.clone());
        inner.finish_step(&job, &step_id, StepStatus::Failed, None, Some(error));
    }
    finalize(inner, job).await;
}
