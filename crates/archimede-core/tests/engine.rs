//! Scenari d'errore dell'Operation Engine su repository git temporanei (§14): worktree
//! sporco, branch mancante, lock, operazione in corso, remote irraggiungibile, divergenza,
//! timeout, annullamento, crash a metà job con ripresa, stash e rollback.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashMap;
use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use archimede_core::Database;
use archimede_core::engine::model::{
    CommitOptions, DirtyPolicy, ExecutionPolicy, JobRequest, JobStatus, JobSummary,
    MissingBranchPolicy, ResolvedNode, ServiceCommitMessage, ServiceRef, ServiceResolver,
    StepStatus,
};
use archimede_core::engine::{Engine, EngineConfig, EngineEvent, EngineSink};
use archimede_core::errors::codes;
use common::{commit_file, git, write};
use tempfile::TempDir;

/// Risolve `all` in tutti i servizi e `svcN` nel singolo servizio.
struct Resolver(Vec<ServiceRef>);

impl ServiceResolver for Resolver {
    fn resolve(&self, node_id: &str) -> archimede_core::Result<ResolvedNode> {
        let services: Vec<ServiceRef> = self
            .0
            .iter()
            .filter(|s| node_id == "all" || s.id == node_id)
            .cloned()
            .collect();
        if services.is_empty() {
            return Err(archimede_core::Error::not_found("NODE_NOT_FOUND", node_id));
        }
        Ok(ResolvedNode {
            label: node_id.to_owned(),
            services,
        })
    }
}

/// Servizi clonati da repository bare in `origin/`.
struct Fixture {
    dir: TempDir,
    services: Vec<ServiceRef>,
}

impl Fixture {
    fn new(count: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let seed = dir.path().join("seed");
        common::init_repo(&seed);
        let mut services = Vec::new();
        for i in 1..=count {
            let name = format!("svc{i}");
            let origin = dir.path().join("origin").join(format!("{name}.git"));
            std::fs::create_dir_all(origin.parent().unwrap()).unwrap();
            git(
                dir.path(),
                &[
                    "clone",
                    "--quiet",
                    "--bare",
                    path_str(&seed),
                    path_str(&origin),
                ],
            );
            let clone = dir.path().join("ws").join(&name);
            git(
                dir.path(),
                &["clone", "--quiet", path_str(&origin), path_str(&clone)],
            );
            configure(&clone);
            services.push(ServiceRef {
                id: name.clone(),
                name,
                path: clone.display().to_string(),
                project: "progetto".into(),
            });
        }
        Self { dir, services }
    }

    fn repo(&self, i: usize) -> PathBuf {
        PathBuf::from(&self.services[i - 1].path)
    }

    fn origin(&self, i: usize) -> PathBuf {
        self.dir.path().join("origin").join(format!("svc{i}.git"))
    }

    /// Un altro clone dell'origin, per pubblicare commit e branch "da un collega".
    fn colleague(&self, i: usize) -> PathBuf {
        let path = self.dir.path().join(format!("collega{i}"));
        if !path.exists() {
            git(
                self.dir.path(),
                &[
                    "clone",
                    "--quiet",
                    path_str(&self.origin(i)),
                    path_str(&path),
                ],
            );
            configure(&path);
        }
        path
    }

    fn resolver(&self) -> Arc<Resolver> {
        Arc::new(Resolver(self.services.clone()))
    }

    fn runs(&self) -> PathBuf {
        self.dir.path().join("runs")
    }
}

fn path_str(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// Identità locale: lo stash automatico e i commit dell'engine ne hanno bisogno, anche in
/// CI; firma spenta, così una firma configurata a livello globale non rompe i test.
fn configure(repo: &Path) {
    git(repo, &["config", "user.name", "Archimede Test"]);
    git(repo, &["config", "user.email", "test@archimede.invalid"]);
    git(repo, &["config", "core.autocrlf", "false"]);
    git(repo, &["config", "commit.gpgsign", "false"]);
}

fn head(repo: &Path) -> String {
    git(repo, &["rev-parse", "HEAD"])
}

fn branch(repo: &Path) -> String {
    git(repo, &["rev-parse", "--abbrev-ref", "HEAD"])
}

fn fast_config() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.retry.base_delay_ms = 10;
    config.retry.max_delay_ms = 50;
    config.retry.max_retries = 1;
    config.retry.timeout_retries = 0;
    config
}

type Events = Arc<Mutex<Vec<EngineEvent>>>;

fn open_engine(fx: &Fixture, db: Database, config: EngineConfig) -> (Engine, Events) {
    let events: Events = Arc::default();
    let sink_events = Arc::clone(&events);
    let sink: EngineSink = Arc::new(move |e| sink_events.lock().unwrap().push(e));
    let engine = Engine::open(
        db,
        fx.runs(),
        config,
        fx.resolver(),
        sink,
        tokio::runtime::Handle::current(),
    )
    .unwrap();
    (engine, events)
}

/// Attende la fine del job (evento `JobFinished`: report scritti, log compressi).
async fn finished(events: &Events, job_id: &str) -> JobSummary {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        if let Some(summary) = events.lock().unwrap().iter().find_map(|e| match e {
            EngineEvent::JobFinished(s) if s.id == job_id => Some(s.clone()),
            _ => None,
        }) {
            return summary;
        }
        assert!(Instant::now() < deadline, "il job {job_id} non è terminato");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Attende che uno step del job sia in esecuzione.
async fn running(engine: &Engine, job_id: &str, service: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let job = engine.job(job_id).unwrap();
        if job
            .steps
            .iter()
            .any(|s| s.service.id == service && s.status == StepStatus::Running)
        {
            // Il processo parte subito dopo la transizione.
            tokio::time::sleep(Duration::from_millis(300)).await;
            return;
        }
        assert!(Instant::now() < deadline, "lo step non è partito");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn step<'a>(job: &'a JobSummary, service: &str) -> &'a archimede_core::engine::model::StepSummary {
    job.steps.iter().find(|s| s.service.id == service).unwrap()
}

fn error_code(job: &JobSummary, service: &str) -> String {
    step(job, service)
        .error
        .as_ref()
        .map(|e| e.code.clone())
        .unwrap_or_default()
}

/// Un server HTTP che accetta le connessioni e non risponde mai.
fn hanging_remote() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 1024];
            let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
            let _ = stream.read(&mut buf);
            held.push(stream);
        }
    });
    format!("http://127.0.0.1:{port}/repo.git")
}

/// Una porta locale su cui nessuno ascolta.
fn refused_remote() -> String {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    format!("http://127.0.0.1:{port}/repo.git")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fetch_and_pull_bring_new_commits() {
    let fx = Fixture::new(2);
    for i in 1..=2 {
        commit_file(&fx.colleague(i), "nuovo.txt", "ciao\n", "novità");
        git(&fx.colleague(i), &["push", "--quiet", "origin", "main"]);
    }
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let plan = engine
        .plan(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Block,
            policy: None,
        })
        .await
        .unwrap();
    assert_eq!(plan.runnable, 2);
    assert!(plan.blocked.is_none());

    let job = engine
        .start(JobRequest::Fetch {
            node_id: "all".into(),
            policy: None,
        })
        .await
        .unwrap();
    assert_eq!(
        finished(&events, &job.id).await.status,
        JobStatus::Succeeded
    );

    let job = engine
        .start(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Block,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    for i in 1..=2 {
        assert_eq!(head(&fx.repo(i)), head(&fx.colleague(i)));
    }
    assert!(engine.overlay().errors.is_empty());
    assert!(engine.overlay().running.is_empty());

    // Log su disco, compressi a fine job, e leggibili dall'engine.
    let page = engine
        .read_log(&job.id, &done.steps[0].id, 1, 1000)
        .unwrap();
    assert!(
        page.lines
            .iter()
            .any(|l| l.text.contains("pull --no-rebase --ff-only"))
    );
    let (backlog, live) = engine.subscribe_logs(&job.id);
    assert!(live.is_none());
    assert!(!backlog.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dirty_worktree_blocks_or_skips_the_service() {
    let fx = Fixture::new(2);
    write(&fx.repo(1).join("README.md"), "modifica locale\n");
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    // Blocca: il servizio sporco fallisce nel preflight, l'altro va avanti.
    let job = engine
        .start(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Block,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::PartiallyFailed);
    assert_eq!(error_code(&done, "svc1"), codes::GIT_DIRTY_WORKTREE);
    assert_eq!(step(&done, "svc2").status, StepStatus::Succeeded);
    assert!(done.can_retry_failed);
    // Errore aperto sul servizio e report Markdown accanto al log.
    let overlay = engine.overlay();
    assert_eq!(overlay.errors["svc1"][0].code, codes::GIT_DIRTY_WORKTREE);
    let (path, report) = engine
        .error_report(&job.id, &step(&done, "svc1").id)
        .unwrap();
    assert!(path.exists());
    assert!(report.contains("# Errore: GIT_DIRTY_WORKTREE"));
    // Il file modificato non è stato toccato.
    assert_eq!(
        std::fs::read_to_string(fx.repo(1).join("README.md")).unwrap(),
        "modifica locale\n"
    );

    // "Tutto o niente": il preflight blocca tutto.
    let err = engine
        .start(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Block,
            policy: Some(ExecutionPolicy::AllOrNothing),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "PREFLIGHT_BLOCKED");

    // Salta: il servizio sporco viene saltato, il job riesce.
    let job = engine
        .start(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Skip,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    assert_eq!(step(&done, "svc1").status, StepStatus::Skipped);

    // Archiviazione degli errori aperti.
    assert_eq!(engine.archive_errors("svc1").unwrap(), 1);
    assert!(engine.overlay().errors.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn diverged_branch_fails_without_touching_anything() {
    let fx = Fixture::new(1);
    let colleague = fx.colleague(1);
    commit_file(&colleague, "remoto.txt", "r\n", "commit remoto");
    git(&colleague, &["push", "--quiet", "origin", "main"]);
    commit_file(&fx.repo(1), "locale.txt", "l\n", "commit locale");
    let before = head(&fx.repo(1));
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Block,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Failed);
    assert_eq!(error_code(&done, "svc1"), codes::GIT_NOT_FAST_FORWARD);
    // Nessun merge automatico.
    assert_eq!(head(&fx.repo(1)), before);
    assert!(!fx.repo(1).join(".git").join("MERGE_HEAD").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn index_lock_and_operation_in_progress_are_detected() {
    let fx = Fixture::new(2);
    let lock = fx.repo(1).join(".git").join("index.lock");
    write(&lock, "");
    write(
        &fx.repo(2).join(".git").join("MERGE_HEAD"),
        &head(&fx.repo(2)),
    );
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let plan = engine
        .plan(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Block,
            policy: None,
        })
        .await
        .unwrap();
    assert!(plan.blocked.is_some());
    let err = engine
        .start(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Block,
            policy: Some(ExecutionPolicy::ContinueOnError),
        })
        .await
        .unwrap_err();
    // Nessun servizio eseguibile.
    assert_eq!(err.code(), "PREFLIGHT_BLOCKED");

    // Fetch non usa l'indice: passa.
    let job = engine
        .start(JobRequest::Fetch {
            node_id: "all".into(),
            policy: None,
        })
        .await
        .unwrap();
    assert_eq!(
        finished(&events, &job.id).await.status,
        JobStatus::Succeeded
    );

    let job = engine
        .start(JobRequest::SwitchBranch {
            node_id: "all".into(),
            branch: "main".into(),
            missing: MissingBranchPolicy::Skip,
            dirty: DirtyPolicy::Block,
            auto_rollback: false,
            policy: Some(ExecutionPolicy::ContinueOnError),
        })
        .await;
    // Già su main ovunque, ma i controlli falliscono prima: nessun servizio eseguibile.
    assert_eq!(job.unwrap_err().code(), "PREFLIGHT_BLOCKED");

    let plan = engine
        .plan(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Block,
            policy: Some(ExecutionPolicy::ContinueOnError),
        })
        .await
        .unwrap();
    let codes_found: HashMap<String, String> = plan
        .services
        .iter()
        .map(|s| {
            let code = match &s.outcome {
                archimede_core::engine::model::PlannedOutcome::Fail { error } => error.code.clone(),
                other => format!("{other:?}"),
            };
            (s.service.id.clone(), code)
        })
        .collect();
    assert_eq!(codes_found["svc1"], codes::GIT_INDEX_LOCKED);
    assert_eq!(codes_found["svc2"], codes::GIT_OPERATION_IN_PROGRESS);
    // Il lock di un altro processo non si tocca mai.
    assert!(lock.exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreachable_remote_is_retried_then_reported() {
    let fx = Fixture::new(2);
    git(
        &fx.repo(1),
        &["remote", "set-url", "origin", &refused_remote()],
    );
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(JobRequest::Fetch {
            node_id: "all".into(),
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::PartiallyFailed);
    let failed = step(&done, "svc1");
    assert_eq!(error_code(&done, "svc1"), codes::GIT_NETWORK);
    assert!(failed.error.as_ref().unwrap().retryable);
    // Un nuovo tentativo (max_retries = 1), ciascuno con il suo log.
    assert_eq!(failed.attempts, 2);
    assert!(engine.read_log(&job.id, &failed.id, 1, 100).is_ok());
    assert!(engine.read_log(&job.id, &failed.id, 2, 100).is_ok());
    assert_eq!(step(&done, "svc2").status, StepStatus::Succeeded);

    // "Riprova solo i falliti" dopo aver sistemato il remote.
    git(
        &fx.repo(1),
        &["remote", "set-url", "origin", path_str(&fx.origin(1))],
    );
    let retry = engine
        .start(JobRequest::RetryFailed {
            job_id: job.id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(retry.parent_id.as_deref(), Some(job.id.as_str()));
    assert_eq!(retry.steps.len(), 1);
    let done = finished(&events, &retry.id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    // Il fetch riuscito chiude l'errore aperto.
    assert!(engine.overlay().errors.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn timeout_terminates_the_process() {
    let fx = Fixture::new(1);
    git(
        &fx.repo(1),
        &["remote", "set-url", "origin", &hanging_remote()],
    );
    let mut config = fast_config();
    config.timeouts.git_secs = 1;
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), config);

    let started = Instant::now();
    let job = engine
        .start(JobRequest::Fetch {
            node_id: "all".into(),
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(done.status, JobStatus::Failed);
    assert_eq!(error_code(&done, "svc1"), codes::PROCESS_TIMEOUT);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancellation_stops_the_job() {
    let fx = Fixture::new(2);
    git(
        &fx.repo(1),
        &["remote", "set-url", "origin", &hanging_remote()],
    );
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(JobRequest::Fetch {
            node_id: "all".into(),
            policy: None,
        })
        .await
        .unwrap();
    running(&engine, &job.id, "svc1").await;
    assert!(engine.overlay().running.contains("svc1"));
    let cancelled_at = Instant::now();
    assert!(engine.cancel(&job.id));
    let done = finished(&events, &job.id).await;
    assert!(cancelled_at.elapsed() < Duration::from_secs(10));
    assert_eq!(done.status, JobStatus::Cancelled);
    assert_eq!(step(&done, "svc1").status, StepStatus::Cancelled);
    assert!(done.can_resume);
    // L'annullamento non apre errori.
    assert!(engine.overlay().errors.is_empty());
    assert!(engine.overlay().running.is_empty());
    assert!(!engine.cancel(&job.id));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multi_service_switch_with_missing_branch_and_tracking() {
    let fx = Fixture::new(3);
    // svc1: branch locale; svc2: solo sul remote; svc3: assente.
    git(&fx.repo(1), &["branch", "feature/cart"]);
    let colleague = fx.colleague(2);
    git(&colleague, &["switch", "--quiet", "-c", "feature/cart"]);
    commit_file(&colleague, "cart.txt", "c\n", "carrello");
    git(&colleague, &["push", "--quiet", "origin", "feature/cart"]);
    git(&fx.repo(2), &["fetch", "--quiet"]);
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let union = engine.list_branches("all").await.unwrap();
    let cart = union
        .branches
        .iter()
        .find(|b| b.name == "feature/cart")
        .unwrap();
    assert_eq!(cart.local, vec!["svc1"]);
    assert_eq!(cart.remote_only, vec!["svc2"]);
    let main = union.branches.iter().find(|b| b.name == "main").unwrap();
    assert_eq!(main.current.len(), 3);

    // "Annulla tutto": nessuna modifica.
    let err = engine
        .start(JobRequest::SwitchBranch {
            node_id: "all".into(),
            branch: "feature/cart".into(),
            missing: MissingBranchPolicy::Abort,
            dirty: DirtyPolicy::Block,
            auto_rollback: false,
            policy: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "PREFLIGHT_BLOCKED");
    assert_eq!(branch(&fx.repo(1)), "main");

    // Nome non valido rifiutato subito.
    let err = engine
        .start(JobRequest::SwitchBranch {
            node_id: "all".into(),
            branch: "--force".into(),
            missing: MissingBranchPolicy::Skip,
            dirty: DirtyPolicy::Block,
            auto_rollback: false,
            policy: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "GIT_BRANCH_INVALID");

    let job = engine
        .start(JobRequest::SwitchBranch {
            node_id: "all".into(),
            branch: "feature/cart".into(),
            missing: MissingBranchPolicy::Skip,
            dirty: DirtyPolicy::Block,
            auto_rollback: false,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    assert_eq!(branch(&fx.repo(1)), "feature/cart");
    assert_eq!(branch(&fx.repo(2)), "feature/cart");
    assert_eq!(
        git(&fx.repo(2), &["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "origin/feature/cart"
    );
    assert_eq!(branch(&fx.repo(3)), "main");
    assert_eq!(step(&done, "svc3").status, StepStatus::Skipped);
    assert!(done.can_rollback);

    // Rollback: tutti tornano al branch di partenza.
    let rollback = engine
        .start(JobRequest::Rollback {
            job_id: job.id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        finished(&events, &rollback.id).await.status,
        JobStatus::Succeeded
    );
    for i in 1..=3 {
        assert_eq!(branch(&fx.repo(i)), "main");
    }
    let source = engine.job(&job.id).unwrap();
    assert_eq!(
        source.followups.rollback.as_deref(),
        Some(rollback.id.as_str())
    );
    assert!(!source.can_rollback);
}

/// Caso limite (Fase 7): il branch richiesto è già attivo in un worktree collegato. git
/// rifiuta il cambio; l'errore ha un codice proprio e gli altri servizi proseguono.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn branch_active_in_another_worktree_has_its_own_error() {
    let fx = Fixture::new(2);
    for i in 1..=2 {
        git(&fx.repo(i), &["branch", "feature/wt"]);
    }
    let linked = fx.dir.path().join("ws").join("svc1-feature");
    git(
        &fx.repo(1),
        &[
            "worktree",
            "add",
            "--quiet",
            path_str(&linked),
            "feature/wt",
        ],
    );
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(JobRequest::SwitchBranch {
            node_id: "all".into(),
            branch: "feature/wt".into(),
            missing: MissingBranchPolicy::Skip,
            dirty: DirtyPolicy::Block,
            auto_rollback: false,
            policy: Some(ExecutionPolicy::ContinueOnError),
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(error_code(&done, "svc1"), codes::GIT_BRANCH_IN_WORKTREE);
    assert_eq!(branch(&fx.repo(1)), "main");
    assert_eq!(branch(&linked), "feature/wt");
    assert_eq!(step(&done, "svc2").status, StepStatus::Succeeded);
    assert_eq!(branch(&fx.repo(2)), "feature/wt");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn auto_stash_is_restored_by_rollback() {
    let fx = Fixture::new(2);
    for i in 1..=2 {
        git(&fx.repo(i), &["branch", "develop"]);
    }
    write(&fx.repo(1).join("README.md"), "lavoro in corso\n");
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(JobRequest::SwitchBranch {
            node_id: "all".into(),
            branch: "develop".into(),
            missing: MissingBranchPolicy::Skip,
            dirty: DirtyPolicy::Stash,
            auto_rollback: false,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    assert_eq!(branch(&fx.repo(1)), "develop");
    assert_eq!(done.pending_stashes, 1);
    let message = format!("archimede:auto:{}", job.id);
    assert_eq!(
        step(&done, "svc1").data.stash.as_deref(),
        Some(message.as_str())
    );
    assert!(git(&fx.repo(1), &["stash", "list"]).contains(&message));
    assert_eq!(
        std::fs::read_to_string(fx.repo(1).join("README.md")).unwrap(),
        "# repo\n"
    );

    let rollback = engine
        .start(JobRequest::Rollback {
            job_id: job.id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        finished(&events, &rollback.id).await.status,
        JobStatus::Succeeded
    );
    assert_eq!(branch(&fx.repo(1)), "main");
    assert_eq!(branch(&fx.repo(2)), "main");
    assert_eq!(
        std::fs::read_to_string(fx.repo(1).join("README.md")).unwrap(),
        "lavoro in corso\n"
    );
    assert!(git(&fx.repo(1), &["stash", "list"]).is_empty());
    let source = engine.job(&job.id).unwrap();
    assert_eq!(source.pending_stashes, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_or_nothing_rolls_back_when_a_checkout_fails() {
    let fx = Fixture::new(2);
    for i in 1..=2 {
        let repo = fx.repo(i);
        git(&repo, &["switch", "--quiet", "-c", "release"]);
        commit_file(&repo, "nuovo.txt", "versione release\n", "release");
        git(&repo, &["switch", "--quiet", "main"]);
    }
    // svc2 ha un file non tracciato che il checkout sovrascriverebbe.
    write(&fx.repo(2).join("nuovo.txt"), "mio, non tracciato\n");
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(JobRequest::SwitchBranch {
            node_id: "all".into(),
            branch: "release".into(),
            missing: MissingBranchPolicy::Skip,
            dirty: DirtyPolicy::Proceed,
            auto_rollback: false,
            policy: Some(ExecutionPolicy::AllOrNothing),
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(error_code(&done, "svc2"), codes::GIT_CHECKOUT_CONFLICT);
    let files = &step(&done, "svc2").error.as_ref().unwrap().files;
    assert!(files.iter().any(|f| f == "nuovo.txt"), "{files:?}");

    // Rollback automatico: svc1 torna su main.
    let deadline = Instant::now() + Duration::from_secs(60);
    let rollback_id = loop {
        if let Some(id) = engine.job(&job.id).unwrap().followups.rollback {
            break id;
        }
        assert!(Instant::now() < deadline, "rollback automatico non avviato");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(
        finished(&events, &rollback_id).await.status,
        JobStatus::Succeeded
    );
    assert_eq!(branch(&fx.repo(1)), "main");
    assert_eq!(branch(&fx.repo(2)), "main");
    assert_eq!(
        std::fs::read_to_string(fx.repo(2).join("nuovo.txt")).unwrap(),
        "mio, non tracciato\n"
    );
}

/// Crash a metà job: il runtime si spegne senza chiudere il job; alla riapertura il job
/// è `interrupted` e "Riprendi" esegue solo i servizi non completati.
#[test]
fn crash_mid_job_then_resume() {
    let fx = Fixture::new(2);
    let db_path = fx.dir.path().join("archimede.db");
    git(
        &fx.repo(1),
        &["remote", "set-url", "origin", &hanging_remote()],
    );

    let first = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let job_id = first.block_on(async {
        let (engine, events) = open_engine(&fx, Database::open(&db_path).unwrap(), fast_config());
        let job = engine
            .start(JobRequest::Fetch {
                node_id: "all".into(),
                policy: None,
            })
            .await
            .unwrap();
        running(&engine, &job.id, "svc1").await;
        // svc2 termina, svc1 resta appeso.
        let deadline = Instant::now() + Duration::from_secs(30);
        while step(&engine.job(&job.id).unwrap(), "svc2").status != StepStatus::Succeeded {
            assert!(Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .all(|e| !matches!(e, EngineEvent::JobFinished(_)))
        );
        job.id
    });
    // "Crash": nessuna chiusura ordinata.
    first.shutdown_background();

    let second = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    second.block_on(async {
        let (engine, events) = open_engine(&fx, Database::open(&db_path).unwrap(), fast_config());
        let job = engine.job(&job_id).unwrap();
        assert_eq!(job.status, JobStatus::Interrupted);
        assert_eq!(step(&job, "svc1").status, StepStatus::Interrupted);
        assert_eq!(step(&job, "svc2").status, StepStatus::Succeeded);
        assert!(job.can_resume);
        // Nessun job resta "in corso".
        assert!(
            engine
                .list_jobs(50)
                .unwrap()
                .iter()
                .all(|j| j.status != JobStatus::Running)
        );

        git(
            &fx.repo(1),
            &["remote", "set-url", "origin", path_str(&fx.origin(1))],
        );
        let resumed = engine
            .start(JobRequest::Resume {
                job_id: job_id.clone(),
            })
            .await
            .unwrap();
        assert_eq!(resumed.steps.len(), 1);
        assert_eq!(resumed.steps[0].service.id, "svc1");
        assert_eq!(
            finished(&events, &resumed.id).await.status,
            JobStatus::Succeeded
        );
    });
    second.shutdown_timeout(Duration::from_secs(5));
}

/// Un file da 5 righe pubblicato su origin e già presente nel clone del servizio 1.
fn shared_lines(fx: &Fixture) -> PathBuf {
    let colleague = fx.colleague(1);
    commit_file(&colleague, "dati.txt", "a\nb\nc\nd\ne\n", "dati");
    git(&colleague, &["push", "--quiet", "origin", "main"]);
    git(&fx.repo(1), &["pull", "--quiet", "--ff-only"]);
    colleague
}

fn stashes(repo: &Path) -> String {
    git(repo, &["stash", "list"])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pull_proceeds_with_unrelated_local_changes() {
    let fx = Fixture::new(1);
    let colleague = fx.colleague(1);
    commit_file(&colleague, "nuovo.txt", "ciao\n", "novità");
    git(&colleague, &["push", "--quiet", "origin", "main"]);
    write(&fx.repo(1).join("README.md"), "modifica locale\n");
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Proceed,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    assert_eq!(head(&fx.repo(1)), head(&colleague));
    assert_eq!(
        std::fs::read_to_string(fx.repo(1).join("README.md")).unwrap(),
        "modifica locale\n"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pull_with_auto_stash_restores_the_changes() {
    let fx = Fixture::new(1);
    let colleague = shared_lines(&fx);
    // Il collega cambia la prima riga, in locale si cambia l'ultima: stesso file.
    write(&colleague.join("dati.txt"), "A\nb\nc\nd\ne\n");
    git(&colleague, &["commit", "--quiet", "-am", "riga a"]);
    git(&colleague, &["push", "--quiet", "origin", "main"]);
    write(&fx.repo(1).join("dati.txt"), "a\nb\nc\nd\nE\n");
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    // "Procedi": git rifiuta, perché il pull sovrascriverebbe il file modificato.
    let job = engine
        .start(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Proceed,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(error_code(&done, "svc1"), codes::GIT_DIRTY_WORKTREE);
    assert_eq!(
        std::fs::read_to_string(fx.repo(1).join("dati.txt")).unwrap(),
        "a\nb\nc\nd\nE\n"
    );

    // Stash, pull, ripristino: entrambe le modifiche, nessuno stash rimasto.
    let plan = engine
        .plan(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Stash,
            policy: None,
        })
        .await
        .unwrap();
    assert!(plan.services[0].will_stash);
    let job = engine
        .start(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Stash,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    let s = step(&done, "svc1");
    assert!(
        s.note
            .as_deref()
            .unwrap()
            .contains("modifiche ripristinate")
    );
    assert!(s.data.stash_restored);
    assert_eq!(done.pending_stashes, 0);
    assert_eq!(head(&fx.repo(1)), head(&colleague));
    assert_eq!(
        std::fs::read_to_string(fx.repo(1).join("dati.txt")).unwrap(),
        "A\nb\nc\nd\nE\n"
    );
    assert_eq!(stashes(&fx.repo(1)), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pull_with_auto_stash_keeps_a_conflicting_stash() {
    let fx = Fixture::new(1);
    let colleague = shared_lines(&fx);
    write(&colleague.join("dati.txt"), "X\nb\nc\nd\ne\n");
    git(&colleague, &["commit", "--quiet", "-am", "riga a, remoto"]);
    git(&colleague, &["push", "--quiet", "origin", "main"]);
    write(&fx.repo(1).join("dati.txt"), "Y\nb\nc\nd\ne\n");
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(JobRequest::Pull {
            node_id: "all".into(),
            dirty: DirtyPolicy::Stash,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    // Il pull è avvenuto, lo stash in conflitto resta conservato e ripristinabile.
    assert_eq!(done.status, JobStatus::Failed);
    assert_eq!(error_code(&done, "svc1"), codes::GIT_STASH_CONFLICT);
    assert_eq!(head(&fx.repo(1)), head(&colleague));
    assert!(stashes(&fx.repo(1)).contains("archimede:auto:"));
    assert_eq!(done.pending_stashes, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn push_publishes_local_commits_and_never_forces() {
    let fx = Fixture::new(1);
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());
    let push = |set_upstream| JobRequest::Push {
        node_id: "all".into(),
        set_upstream,
        commit: None,
        policy: None,
    };

    // Niente da pubblicare.
    let plan = engine.plan(push(false)).await.unwrap();
    assert_eq!(plan.runnable, 0);

    // Un commit locale, con modifiche non committate che non vengono pubblicate.
    commit_file(&fx.repo(1), "locale.txt", "l\n", "commit locale");
    write(&fx.repo(1).join("README.md"), "non committato\n");
    let job = engine.start(push(false)).await.unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    assert_eq!(
        git(&fx.origin(1), &["rev-parse", "main"]),
        head(&fx.repo(1))
    );

    // Il remote ha un commit che il clone non ha (senza fetch): git rifiuta, nulla cambia.
    let colleague = fx.colleague(1);
    git(&colleague, &["pull", "--quiet", "--ff-only"]);
    commit_file(&colleague, "remoto.txt", "r\n", "commit remoto");
    git(&colleague, &["push", "--quiet", "origin", "main"]);
    commit_file(&fx.repo(1), "altro.txt", "a\n", "altro commit locale");
    let job = engine.start(push(false)).await.unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(error_code(&done, "svc1"), codes::GIT_PUSH_REJECTED);
    assert_eq!(git(&fx.origin(1), &["rev-parse", "main"]), head(&colleague));

    // Dopo il fetch la divergenza è nota: il preflight blocca prima di provarci.
    git(&fx.repo(1), &["fetch", "--quiet"]);
    let plan = engine.plan(push(false)).await.unwrap();
    assert_eq!(plan.runnable, 0);
    assert!(matches!(
        &plan.services[0].outcome,
        archimede_core::engine::model::PlannedOutcome::Fail { error }
            if error.code == codes::GIT_PUSH_REJECTED
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn push_sets_the_upstream_of_a_new_branch_only_on_request() {
    let fx = Fixture::new(1);
    git(&fx.repo(1), &["switch", "--quiet", "-c", "feature/nuova"]);
    commit_file(&fx.repo(1), "f.txt", "f\n", "feature");
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(JobRequest::Push {
            node_id: "all".into(),
            set_upstream: false,
            commit: None,
            policy: None,
        })
        .await;
    // Senza upstream e senza richiesta: il servizio è saltato, niente da eseguire.
    assert!(job.is_err());

    let job = engine
        .start(JobRequest::Push {
            node_id: "all".into(),
            set_upstream: true,
            commit: None,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    assert_eq!(
        git(&fx.origin(1), &["rev-parse", "feature/nuova"]),
        head(&fx.repo(1))
    );
    assert_eq!(
        git(&fx.repo(1), &["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "origin/feature/nuova"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn push_declined_by_a_server_hook_is_classified() {
    let fx = Fixture::new(1);
    let hook = fx.origin(1).join("hooks").join("pre-receive");
    write(
        &hook,
        "#!/bin/sh\necho \"branch protetto: serve una pull request\" >&2\nexit 1\n",
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    commit_file(&fx.repo(1), "locale.txt", "l\n", "commit locale");
    let before = git(&fx.origin(1), &["rev-parse", "main"]);
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(JobRequest::Push {
            node_id: "all".into(),
            set_upstream: false,
            commit: None,
            policy: None,
        })
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(error_code(&done, "svc1"), codes::GIT_PUSH_DECLINED);
    assert_eq!(git(&fx.origin(1), &["rev-parse", "main"]), before);
}

fn commit_push(message: Option<&str>, include_untracked: bool) -> JobRequest {
    JobRequest::Push {
        node_id: "all".into(),
        set_upstream: false,
        commit: Some(CommitOptions {
            messages: message
                .map(|m| ServiceCommitMessage {
                    service_id: "svc1".into(),
                    message: m.into(),
                })
                .into_iter()
                .collect(),
            include_untracked,
        }),
        policy: None,
    }
}

fn executable_hook(path: &Path, script: &str) {
    write(path, script);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn commit_and_push_publishes_the_changes() {
    let fx = Fixture::new(1);
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());
    write(&fx.repo(1).join("README.md"), "modificato\n");
    write(&fx.repo(1).join("nuovo.txt"), "nuovo\n");

    // Senza messaggio il preflight blocca il servizio, senza toccare nulla.
    let plan = engine.plan(commit_push(None, true)).await.unwrap();
    assert_eq!(plan.runnable, 0);
    assert!(matches!(
        &plan.services[0].outcome,
        archimede_core::engine::model::PlannedOutcome::Fail { error }
            if error.code == codes::GIT_COMMIT_MESSAGE_MISSING
    ));
    // La UI sa comunque quali file entreranno nel commit (per mostrare il campo).
    let commit = plan.services[0].commit.as_ref().unwrap();
    assert_eq!(commit.files, vec!["README.md", "nuovo.txt"]);
    assert_eq!(commit.untracked_excluded, 0);

    // Senza i non tracciati: commit delle sole modifiche ai file tracciati.
    let plan = engine
        .plan(commit_push(Some("Aggiorna il README"), false))
        .await
        .unwrap();
    assert_eq!(plan.runnable, 1);
    assert!(
        plan.services[0]
            .checks
            .iter()
            .any(|c| c.id == "untracked" && c.message.contains("nuovo.txt"))
    );

    let job = engine
        .start(commit_push(
            Some("Aggiorna il README\n\nCon il corpo."),
            true,
        ))
        .await
        .unwrap();
    assert_eq!(job.title, "Commit & push · all");
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:#?}");
    assert_eq!(done.steps.len(), 2);
    assert_eq!(done.steps[1].depends_on, vec![done.steps[0].id.clone()]);
    assert!(
        done.steps[0]
            .note
            .as_deref()
            .unwrap()
            .contains("Aggiorna il README")
    );
    assert_eq!(
        git(&fx.origin(1), &["rev-parse", "main"]),
        head(&fx.repo(1))
    );
    assert_eq!(
        git(&fx.repo(1), &["log", "-1", "--format=%B"]).trim(),
        "Aggiorna il README\n\nCon il corpo."
    );
    assert_eq!(git(&fx.repo(1), &["status", "--porcelain"]), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn commit_rejected_by_a_hook_skips_the_push_and_keeps_the_changes() {
    let fx = Fixture::new(1);
    let hook = fx.repo(1).join(".git").join("hooks").join("pre-commit");
    // Un hook può stampare qualsiasi cosa, anche il testo di git per «niente da committare»:
    // l'esito si legge dall'exit code e dall'indice, non dal testo.
    executable_hook(
        &hook,
        "#!/bin/sh\necho \"lint: 2 errori\" >&2\necho \"nothing to commit, working tree clean\"\nexit 1\n",
    );
    write(&fx.repo(1).join("README.md"), "modificato\n");
    let before = git(&fx.origin(1), &["rev-parse", "main"]);
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let job = engine
        .start(commit_push(Some("Aggiorna il README"), false))
        .await
        .unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Failed);
    assert_eq!(error_code(&done, "svc1"), codes::GIT_COMMIT_FAILED);
    assert_eq!(done.steps[1].status, StepStatus::Skipped);
    assert_eq!(git(&fx.origin(1), &["rev-parse", "main"]), before);
    assert!(git(&fx.repo(1), &["status", "--porcelain"]).contains("README.md"));

    // Corretto il problema, "riprova" ripianifica: commit e push dello stesso messaggio.
    std::fs::remove_file(&hook).unwrap();
    let retry = engine
        .start(JobRequest::RetryFailed {
            job_id: job.id.clone(),
        })
        .await
        .unwrap();
    let done = finished(&events, &retry.id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:#?}");
    assert_eq!(
        git(&fx.origin(1), &["rev-parse", "main"]),
        head(&fx.repo(1))
    );
    assert_eq!(
        git(&fx.repo(1), &["log", "-1", "--format=%s"]),
        "Aggiorna il README"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn commit_and_push_without_changes_only_pushes() {
    let fx = Fixture::new(1);
    commit_file(&fx.repo(1), "locale.txt", "l\n", "commit locale");
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    // Working tree pulito: nessun messaggio richiesto, solo il push.
    let job = engine.start(commit_push(None, true)).await.unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    assert_eq!(done.steps.len(), 1);
    assert_eq!(
        git(&fx.origin(1), &["rev-parse", "main"]),
        head(&fx.repo(1))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_staged_change_undone_in_the_worktree_is_not_committed() {
    let fx = Fixture::new(1);
    commit_file(&fx.repo(1), "locale.txt", "l\n", "commit locale");
    // README in stage con un contenuto nuovo, poi riportato com'era nel working tree:
    // `git add -u` annullerebbe la differenza (stato «MM»).
    let readme = fx.repo(1).join("README.md");
    let original = std::fs::read_to_string(&readme).unwrap();
    write(&readme, "in stage\n");
    git(&fx.repo(1), &["add", "README.md"]);
    write(&readme, &original);
    assert!(git(&fx.repo(1), &["status", "--porcelain"]).contains("MM README.md"));
    let (engine, events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    // Nessun messaggio richiesto: c'è solo il commit locale da pubblicare.
    let plan = engine.plan(commit_push(None, false)).await.unwrap();
    assert_eq!(plan.runnable, 1, "{plan:#?}");
    assert!(plan.services[0].commit.is_none());
    let job = engine.start(commit_push(None, false)).await.unwrap();
    let done = finished(&events, &job.id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:#?}");
    assert_eq!(done.steps.len(), 1);
    assert_eq!(
        git(&fx.origin(1), &["rev-parse", "main"]),
        head(&fx.repo(1))
    );
}

/// Contenuto riportato com'era ma con il bit di esecuzione: `git add -u` lo metterebbe in
/// stage, quindi resta una modifica da committare.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_undone_change_with_a_new_file_mode_is_still_committed() {
    use std::os::unix::fs::PermissionsExt;

    let fx = Fixture::new(1);
    let readme = fx.repo(1).join("README.md");
    let original = std::fs::read_to_string(&readme).unwrap();
    write(&readme, "in stage\n");
    git(&fx.repo(1), &["add", "README.md"]);
    write(&readme, &original);
    std::fs::set_permissions(&readme, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(&fx.repo(1), &["config", "core.filemode", "true"]);
    let (engine, _events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let plan = engine.plan(commit_push(None, false)).await.unwrap();
    let commit = plan.services[0]
        .commit
        .as_ref()
        .expect("modifica da committare");
    assert_eq!(commit.files, vec!["README.md"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn commit_on_a_new_upstream_checks_the_existing_remote_branch() {
    let fx = Fixture::new(1);
    let repo = fx.repo(1);
    // `nuovo` esiste già sul remote con un commit che in locale non c'è, e il branch
    // locale non ha upstream.
    git(&repo, &["switch", "-q", "-c", "nuovo"]);
    commit_file(&repo, "remoto.txt", "r\n", "commit solo sul remote");
    git(&repo, &["push", "-q", "origin", "nuovo"]);
    git(&repo, &["reset", "-q", "--hard", "HEAD~1"]);
    write(&repo.join("README.md"), "modificato\n");
    let before = head(&repo);
    let (engine, _events) = open_engine(&fx, Database::open_in_memory().unwrap(), fast_config());

    let request = JobRequest::Push {
        node_id: "all".into(),
        set_upstream: true,
        commit: Some(CommitOptions {
            messages: vec![ServiceCommitMessage {
                service_id: "svc1".into(),
                message: "Aggiorna il README".into(),
            }],
            include_untracked: false,
        }),
        policy: None,
    };
    let plan = engine.plan(request).await.unwrap();
    assert_eq!(plan.runnable, 0);
    assert!(matches!(
        &plan.services[0].outcome,
        archimede_core::engine::model::PlannedOutcome::Fail { error }
            if error.code == codes::GIT_PUSH_REJECTED
    ));
    // Niente commit locale che il push non potrebbe pubblicare.
    assert_eq!(head(&repo), before);
}
