//! Sessioni AI nell'Operation Engine con un `agy` finto (`tests/fixtures/ai/fake-agy.mjs`,
//! eseguito con Node): analisi in sola lettura, analisi di progetto, fix su branch
//! dedicato, iterazione, accetta, scarta senza residui, timeout, annullamento e accesso
//! mancante. Nessuna chiamata di rete, nessun account.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use archimede_core::Database;
use archimede_core::adapters::ai::{AiOptions, AntigravityProvider, Confidence};
use archimede_core::engine::ai_session::{AiSession, AiSessionStatus, FixState};
use archimede_core::engine::model::{
    DirtyPolicy, JobRequest, JobStatus, JobSummary, ResolvedNode, ServiceRef, ServiceResolver,
    StepStatus,
};
use archimede_core::engine::{Engine, EngineConfig, EngineEvent, EngineSink};
use archimede_core::errors::codes;
use common::{git, write};
use tempfile::TempDir;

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

type Events = Arc<Mutex<Vec<EngineEvent>>>;

struct Fixture {
    dir: TempDir,
    services: Vec<ServiceRef>,
    engine: Engine,
    events: Events,
}

impl Fixture {
    /// `count` servizi clonati da repository bare (più `sano`, che non fallisce mai: un job
    /// con tutti i servizi bloccati nel preflight non partirebbe), e un engine con timeout
    /// AI di `ai_secs`.
    fn new(count: usize, ai_secs: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let seed = dir.path().join("seed");
        common::init_repo(&seed);
        common::commit_file(&seed, "src/main.txt", "rotto(\n", "codice");
        let mut services = Vec::new();
        for i in 1..=count + 1 {
            let name = if i > count {
                "sano".to_owned()
            } else {
                format!("svc{i}")
            };
            let origin = dir.path().join("origin").join(format!("{name}.git"));
            std::fs::create_dir_all(origin.parent().unwrap()).unwrap();
            git(
                dir.path(),
                &["clone", "--quiet", "--bare", s(&seed), s(&origin)],
            );
            let clone = dir.path().join("ws").join(&name);
            git(dir.path(), &["clone", "--quiet", s(&origin), s(&clone)]);
            git(&clone, &["config", "user.name", "Archimede Test"]);
            git(&clone, &["config", "user.email", "test@archimede.invalid"]);
            git(&clone, &["config", "core.autocrlf", "false"]);
            git(&clone, &["config", "commit.gpgsign", "false"]);
            services.push(ServiceRef {
                id: name.clone(),
                name,
                path: clone.display().to_string(),
                project: "progetto".into(),
            });
        }
        let mut config = EngineConfig::default();
        config.retry.base_delay_ms = 10;
        config.retry.max_delay_ms = 50;
        config.retry.max_retries = 0;
        config.retry.timeout_retries = 0;
        config.timeouts.ai_secs = ai_secs;
        let events: Events = Arc::default();
        let sink_events = Arc::clone(&events);
        let sink: EngineSink = Arc::new(move |e| sink_events.lock().unwrap().push(e));
        let engine = Engine::open(
            Database::open_in_memory().unwrap(),
            dir.path().join("runs"),
            config,
            Arc::new(Resolver(services.clone())),
            sink,
            tokio::runtime::Handle::current(),
        )
        .unwrap();
        let fx = Self {
            dir,
            services,
            engine,
            events,
        };
        fx.use_agy("analyze", &[]);
        fx
    }

    fn repo(&self, i: usize) -> PathBuf {
        PathBuf::from(&self.services[i - 1].path)
    }

    fn args_log(&self) -> PathBuf {
        self.dir.path().join("agy-args.ndjson")
    }

    /// Le chiamate ricevute dall'agy finto per le sessioni (`-p`), in ordine.
    fn agy_runs(&self) -> Vec<(Vec<String>, String)> {
        let text = std::fs::read_to_string(self.args_log()).unwrap_or_default();
        text.lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .map(|v| {
                let args: Vec<String> = v["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| a.as_str().unwrap().to_owned())
                    .collect();
                (args, v["cwd"].as_str().unwrap().to_owned())
            })
            .filter(|(args, _)| args.iter().any(|a| a == "-p"))
            .collect()
    }

    /// Sostituisce il provider con l'agy finto nello scenario indicato.
    fn use_agy(&self, scenario: &str, env: &[(&str, &str)]) {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/fake-agy.mjs");
        let mut provider = AntigravityProvider::with_program("node")
            .prefix_args([script])
            .env("FAKE_AGY_SCENARIO", scenario)
            .env("FAKE_AGY_ARGS_LOG", self.args_log())
            .kill_grace(Duration::from_secs(1));
        for (k, v) in env {
            provider = provider.env(k, v);
        }
        self.engine.set_ai_provider(Arc::new(provider));
    }

    async fn finished(&self, job_id: &str) -> JobSummary {
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            if let Some(summary) = self.events.lock().unwrap().iter().find_map(|e| match e {
                EngineEvent::JobFinished(s) if s.id == job_id => Some(s.clone()),
                _ => None,
            }) {
                return summary;
            }
            assert!(Instant::now() < deadline, "il job {job_id} non è terminato");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn run(&self, request: JobRequest) -> JobSummary {
        let job = self.engine.start(request).await.unwrap();
        self.finished(&job.id).await
    }

    /// Un errore aperto su ogni servizio indicato: pull con il working tree sporco.
    async fn failed_pull(&self, services: &[usize]) -> JobSummary {
        for &i in services {
            write(&self.repo(i).join("README.md"), "modifica locale\n");
        }
        let done = self
            .run(JobRequest::Pull {
                node_id: "all".into(),
                dirty: DirtyPolicy::Block,
                policy: None,
            })
            .await;
        for &i in services {
            let step = step(&done, &format!("svc{i}"));
            assert_eq!(step.status, StepStatus::Failed);
        }
        done
    }

    async fn analyze(&self, failed: &JobSummary, service: &str) -> AiSession {
        let done = self
            .run(JobRequest::AiAnalyze {
                job_id: failed.id.clone(),
                step_id: step(failed, service).id.clone(),
                options: AiOptions::default(),
            })
            .await;
        self.engine.ai_session(&done.id).unwrap()
    }
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn step<'a>(job: &'a JobSummary, service: &str) -> &'a archimede_core::engine::model::StepSummary {
    job.steps.iter().find(|s| s.service.id == service).unwrap()
}

fn error_code(job: &JobSummary) -> String {
    job.steps[0]
        .error
        .as_ref()
        .map(|e| e.code.clone())
        .unwrap_or_default()
}

fn branch(repo: &Path) -> String {
    git(repo, &["rev-parse", "--abbrev-ref", "HEAD"])
}

fn branches(repo: &Path) -> String {
    git(repo, &["branch", "--list", "--format=%(refname:short)"])
}

fn value_of<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn analysis_gives_a_diagnosis_and_leaves_the_repo_untouched() {
    let fx = Fixture::new(1, 600);
    let failed = fx.failed_pull(&[1]).await;
    let before = git(&fx.repo(1), &["status", "--porcelain"]);

    let session = fx.analyze(&failed, "svc1").await;
    assert_eq!(session.status, AiSessionStatus::Succeeded, "{session:?}");
    let diagnosis = session.diagnosis.as_ref().unwrap();
    assert_eq!(diagnosis.confidence, Confidence::Alta);
    assert!(diagnosis.root_cause.contains("nota.txt"));
    assert_eq!(
        session.conversation_id.as_deref(),
        Some("ab38ec46-846f-4be9-a31f-84ca168495ed")
    );
    // Nessuna modifica al repository. La cattura reale contiene solo la scrittura negata
    // del piano interno di agy (nella sua cartella): non diventa un avviso.
    assert!(session.warnings.is_empty(), "{:?}", session.warnings);
    assert!(session.fix.is_none());
    assert_eq!(git(&fx.repo(1), &["status", "--porcelain"]), before);

    // Argomenti reali di agy: sola lettura, schema, cartella del servizio.
    let runs = fx.agy_runs();
    assert_eq!(runs.len(), 1);
    let (args, cwd) = &runs[0];
    assert_eq!(value_of(args, "--mode"), Some("plan"));
    assert_eq!(value_of(args, "--output-format"), Some("stream-json"));
    assert!(args.iter().any(|a| a == "--json-schema"));
    assert!(!args.iter().any(|a| a == "--dangerously-skip-permissions"));
    let settings = value_of(args, "--settings").unwrap();
    assert!(settings.contains("write_file(*)"), "{settings}");
    assert!(
        Path::new(cwd)
            .canonicalize()
            .unwrap()
            .ends_with(Path::new("ws").join("svc1"))
    );
    // Report e log dello step fallito copiati nella cartella del job, citati nel prompt.
    let prompt = value_of(args, "-p").unwrap();
    assert!(prompt.contains("report-1.md"), "{prompt}");
    let ai_dir = fx.dir.path().join("runs").join(&session.id).join("ai");
    assert!(ai_dir.join("report-1.md").is_file());

    // La sessione resta nel journal; le AI non aprono errori sul servizio.
    assert_eq!(fx.engine.ai_sessions(10).unwrap().len(), 1);
    let overlay = fx.engine.overlay();
    assert_eq!(overlay.errors["svc1"].len(), 1);
    assert!(overlay.analyzing.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn analysis_reports_changes_made_by_the_agent() {
    let fx = Fixture::new(1, 600);
    let failed = fx.failed_pull(&[1]).await;
    fx.use_agy("analyze-dirty", &[]);
    let session = fx.analyze(&failed, "svc1").await;
    assert_eq!(session.status, AiSessionStatus::Succeeded);
    assert!(
        session
            .warnings
            .iter()
            .any(|w| w.contains("modificato durante l'analisi")),
        "{:?}",
        session.warnings
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_stalled_on_a_permission_is_resumed_once() {
    let fx = Fixture::new(1, 600);
    let failed = fx.failed_pull(&[1]).await;
    fx.use_agy("stall", &[]);
    let session = fx.analyze(&failed, "svc1").await;
    assert_eq!(session.status, AiSessionStatus::Succeeded, "{session:?}");
    assert!(session.diagnosis.is_some(), "{session:?}");
    let runs = fx.agy_runs();
    assert_eq!(runs.len(), 2, "sessione + una sola ripresa");
    let (args, _) = &runs[1];
    assert_eq!(
        value_of(args, "--conversation"),
        Some("ab38ec46-846f-4be9-a31f-84ca168495ed")
    );
    assert_eq!(value_of(args, "--mode"), Some("plan"));
    assert!(session.warnings.iter().any(|w| w.contains("read_file")));
    // Lo stream grezzo di entrambe le esecuzioni resta nella cartella del job.
    let raw = std::fs::read_to_string(
        fx.dir
            .path()
            .join("runs")
            .join(&session.id)
            .join("ai")
            .join("agy-stream.ndjson"),
    )
    .unwrap();
    assert_eq!(raw.matches("\"event\":\"result\"").count(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_analysis_is_one_session_for_all_open_errors() {
    let fx = Fixture::new(2, 600);
    fx.failed_pull(&[1, 2]).await;
    let done = fx
        .run(JobRequest::AiAnalyzeNode {
            node_id: "all".into(),
            options: AiOptions::default(),
        })
        .await;
    assert_eq!(done.status, JobStatus::Succeeded);
    let session = fx.engine.ai_session(&done.id).unwrap();
    assert_eq!(session.sources.len(), 2);
    assert_eq!(session.services.len(), 2);
    let runs = fx.agy_runs();
    assert_eq!(runs.len(), 1, "una sola sessione di agy");
    let prompt = value_of(&runs[0].0, "-p").unwrap();
    assert!(
        prompt.contains("svc1") && prompt.contains("svc2"),
        "{prompt}"
    );
    // L'altro repository è raggiungibile con --add-dir.
    assert!(runs[0].0.iter().any(|a| a == "--add-dir"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fix_with_stash_then_discard_leaves_no_residue() {
    let fx = Fixture::new(1, 600);
    let repo = fx.repo(1);
    let failed = fx.failed_pull(&[1]).await;
    write(&repo.join("appunti.txt"), "non tracciato\n");
    let head = git(&repo, &["rev-parse", "HEAD"]);
    let analysis = fx.analyze(&failed, "svc1").await;

    // Working tree sporco: il fix si blocca finché l'utente non conferma lo stash.
    let plan = fx
        .engine
        .plan(JobRequest::AiFix {
            session_id: analysis.id.clone(),
            dirty: DirtyPolicy::Block,
            options: AiOptions::default(),
        })
        .await
        .unwrap();
    assert_eq!(plan.runnable, 0);

    fx.use_agy(
        "fix",
        &[
            ("FAKE_AGY_EDIT_FILE", "src/main.txt"),
            ("FAKE_AGY_EDIT_TEXT", "corretto()\n"),
        ],
    );
    let done = fx
        .run(JobRequest::AiFix {
            session_id: analysis.id.clone(),
            dirty: DirtyPolicy::Stash,
            options: AiOptions::default(),
        })
        .await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let session = fx.engine.ai_session(&done.id).unwrap();
    let fix = session.fix.clone().unwrap();
    assert_eq!(fix.state, FixState::Proposed);
    assert_eq!(fix.branch, format!("archimede/fix-{}", done.id));
    assert_eq!(fix.base_branch.as_deref(), Some("main"));
    assert_eq!(fix.base_head, head);
    assert!(fix.stash.is_some());
    assert_eq!(fix.files.len(), 1);
    assert_eq!(fix.files[0].path, "src/main.txt");
    assert_eq!(branch(&repo), fix.branch);
    // Il commit del fix contiene solo la modifica dell'agente, non il lavoro dell'utente.
    let committed = git(&repo, &["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(committed, "src/main.txt");
    let (args, _) = fx.agy_runs().pop().unwrap();
    assert_eq!(value_of(&args, "--mode"), Some("accept-edits"));
    let settings = value_of(&args, "--settings").unwrap();
    // Modifiche solo nel repository; nessun comando (git compreso) senza l'opzione avanzata.
    assert!(settings.contains("\"command(*)\""), "{settings}");
    assert!(settings.contains("write_file("), "{settings}");

    let diff = fx.engine.ai_diff(&session.id).await.unwrap();
    assert!(diff.contains("-rotto("), "{diff}");
    assert!(diff.contains("+corretto()"), "{diff}");

    // Scarta: branch originale, branch di fix eliminato, lavoro dell'utente ripristinato.
    let discard = fx
        .run(JobRequest::AiDiscard {
            session_id: session.id.clone(),
        })
        .await;
    assert_eq!(discard.status, JobStatus::Succeeded, "{discard:?}");
    assert_eq!(branch(&repo), "main");
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head);
    assert_eq!(branches(&repo), "main");
    assert_eq!(git(&repo, &["stash", "list"]), "");
    assert_eq!(
        std::fs::read_to_string(repo.join("README.md")).unwrap(),
        "modifica locale\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("appunti.txt")).unwrap(),
        "non tracciato\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("src/main.txt")).unwrap(),
        "rotto(\n"
    );
    let status = git(&repo, &["status", "--porcelain"]);
    assert_eq!(status, "M README.md\n?? appunti.txt");
    let session = fx.engine.ai_session(&session.id).unwrap();
    assert_eq!(session.fix.unwrap().state, FixState::Discarded);
    // Il diff resta consultabile dalla copia salvata.
    assert!(
        fx.engine
            .ai_diff(&session.id)
            .await
            .unwrap()
            .contains("+corretto()")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn iterate_then_accept_keeps_the_fix_branch() {
    let fx = Fixture::new(1, 600);
    let repo = fx.repo(1);
    let failed = fx.failed_pull(&[1]).await;
    git(&repo, &["checkout", "--", "README.md"]);
    let analysis = fx.analyze(&failed, "svc1").await;

    fx.use_agy("fix", &[("FAKE_AGY_EDIT_TEXT", "primo tentativo\n")]);
    let first = fx
        .run(JobRequest::AiFix {
            session_id: analysis.id.clone(),
            dirty: DirtyPolicy::Block,
            options: AiOptions::default(),
        })
        .await;
    assert_eq!(first.status, JobStatus::Succeeded, "{first:?}");
    let fix_branch = format!("archimede/fix-{}", first.id);

    // Un secondo fix sullo stesso servizio non parte finché il primo non è deciso.
    let err = fx
        .engine
        .start(JobRequest::AiFix {
            session_id: analysis.id.clone(),
            dirty: DirtyPolicy::Block,
            options: AiOptions::default(),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "AI_FIX_PENDING");

    fx.use_agy("fix", &[("FAKE_AGY_EDIT_TEXT", "secondo tentativo\n")]);
    let second = fx
        .run(JobRequest::AiIterate {
            session_id: first.id.clone(),
            feedback: "usa un nome più chiaro".into(),
            options: AiOptions::default(),
        })
        .await;
    assert_eq!(second.status, JobStatus::Succeeded, "{second:?}");
    let (args, _) = fx.agy_runs().pop().unwrap();
    assert_eq!(
        value_of(&args, "--conversation"),
        Some("ab38ec46-846f-4be9-a31f-84ca168495ed")
    );
    assert!(
        value_of(&args, "-p")
            .unwrap()
            .contains("usa un nome più chiaro")
    );

    let parent = fx.engine.ai_session(&first.id).unwrap();
    assert_eq!(parent.fix.unwrap().state, FixState::Superseded);
    let session = fx.engine.ai_session(&second.id).unwrap();
    let fix = session.fix.clone().unwrap();
    assert_eq!(fix.state, FixState::Proposed);
    assert_eq!(
        fix.branch, fix_branch,
        "l'iterazione continua sullo stesso branch"
    );
    // Il diff copre entrambe le iterazioni rispetto alla base.
    let diff = fx.engine.ai_diff(&session.id).await.unwrap();
    assert!(diff.contains("+secondo tentativo"), "{diff}");

    let accepted = fx.engine.ai_accept(&session.id).unwrap();
    assert_eq!(accepted.fix.unwrap().state, FixState::Accepted);
    assert_eq!(branch(&repo), fix_branch);
    assert_eq!(
        std::fs::read_to_string(repo.join("src/main.txt")).unwrap(),
        "secondo tentativo\n"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fix_without_changes_cleans_up_by_itself() {
    let fx = Fixture::new(1, 600);
    let repo = fx.repo(1);
    let failed = fx.failed_pull(&[1]).await;
    git(&repo, &["checkout", "--", "README.md"]);
    let analysis = fx.analyze(&failed, "svc1").await;
    fx.use_agy("fix-noop", &[]);
    let done = fx
        .run(JobRequest::AiFix {
            session_id: analysis.id.clone(),
            dirty: DirtyPolicy::Block,
            options: AiOptions::default(),
        })
        .await;
    let session = fx.engine.ai_session(&done.id).unwrap();
    assert_eq!(session.fix.unwrap().state, FixState::Empty);
    assert_eq!(branch(&repo), "main");
    assert_eq!(branches(&repo), "main");
    assert_eq!(git(&repo, &["status", "--porcelain"]), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agent_that_hangs_is_stopped_at_the_timeout() {
    let fx = Fixture::new(1, 2);
    let repo = fx.repo(1);
    let failed = fx.failed_pull(&[1]).await;
    git(&repo, &["checkout", "--", "README.md"]);
    let analysis = fx.analyze(&failed, "svc1").await;

    // Anche durante un fix: il timeout lascia il repository com'era.
    fx.use_agy("hang", &[]);
    let started = Instant::now();
    let done = fx
        .run(JobRequest::AiFix {
            session_id: analysis.id.clone(),
            dirty: DirtyPolicy::Block,
            options: AiOptions::default(),
        })
        .await;
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(done.status, JobStatus::Failed);
    assert_eq!(error_code(&done), codes::AI_TIMEOUT);
    let (args, _) = fx.agy_runs().pop().unwrap();
    assert_eq!(value_of(&args, "--print-timeout"), Some("2s"));
    let session = fx.engine.ai_session(&done.id).unwrap();
    assert_eq!(session.status, AiSessionStatus::Failed);
    assert_eq!(branch(&repo), "main");
    assert_eq!(branches(&repo), "main");
    // Nessun retry automatico per le AI (quota).
    assert_eq!(done.steps[0].attempts, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_an_analysis_stops_agy() {
    let fx = Fixture::new(1, 600);
    let failed = fx.failed_pull(&[1]).await;
    fx.use_agy("hang", &[]);
    let job = fx
        .engine
        .start(JobRequest::AiAnalyze {
            job_id: failed.id.clone(),
            step_id: step(&failed, "svc1").id.clone(),
            options: AiOptions::default(),
        })
        .await
        .unwrap();
    // Le bolle passano ad "analyzing" mentre l'agente lavora.
    let deadline = Instant::now() + Duration::from_secs(30);
    while !fx.engine.overlay().analyzing.contains("svc1") {
        assert!(Instant::now() < deadline, "analyzing non segnalato");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    while fx.agy_runs().is_empty() {
        assert!(Instant::now() < deadline, "agy non avviato");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let started = Instant::now();
    assert!(fx.engine.cancel(&job.id));
    let done = fx.finished(&job.id).await;
    assert!(started.elapsed() < Duration::from_secs(15));
    assert_eq!(done.status, JobStatus::Cancelled);
    let session = fx.engine.ai_session(&job.id).unwrap();
    assert_eq!(session.status, AiSessionStatus::Cancelled);
    assert!(fx.engine.overlay().analyzing.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missing_login_is_reported_without_waiting() {
    let fx = Fixture::new(1, 600);
    let failed = fx.failed_pull(&[1]).await;
    let request = JobRequest::AiAnalyze {
        job_id: failed.id.clone(),
        step_id: step(&failed, "svc1").id.clone(),
        options: AiOptions::default(),
    };

    // `agy login --status` dice che manca l'accesso: il preflight blocca.
    fx.use_agy("analyze", &[("FAKE_AGY_LOGGED_IN", "0")]);
    let health = fx.engine.ai_health(false, true).await;
    assert_eq!(health.authenticated, Some(false));
    let plan = fx.engine.plan(request.clone()).await.unwrap();
    assert!(
        plan.blocked
            .as_deref()
            .is_some_and(|b| b.contains(codes::AI_NOT_AUTHENTICATED)),
        "{plan:?}"
    );

    // L'accesso scade durante la sessione: agy chiede il codice, Archimede non aspetta.
    fx.use_agy("auth", &[]);
    let started = Instant::now();
    let done = fx.run(request).await;
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(done.status, JobStatus::Failed);
    assert_eq!(error_code(&done), codes::AI_NOT_AUTHENTICATED);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unknown_model_and_health_with_models() {
    let fx = Fixture::new(1, 600);
    let failed = fx.failed_pull(&[1]).await;
    let health = fx.engine.ai_health(true, true).await;
    assert!(health.ready(), "{health:?}");
    assert_eq!(health.version.as_deref(), Some("1.5.30"));
    let models = health.models.unwrap();
    assert_eq!(models.len(), 3);
    assert!(models.iter().any(|m| m.claude));
    assert!(!models[0].claude);

    fx.use_agy("model", &[]);
    let done = fx
        .run(JobRequest::AiAnalyze {
            job_id: failed.id.clone(),
            step_id: step(&failed, "svc1").id.clone(),
            options: AiOptions {
                model: Some("modello-inesistente".into()),
                ..AiOptions::default()
            },
        })
        .await;
    assert_eq!(done.status, JobStatus::Failed);
    assert_eq!(error_code(&done), codes::AI_MODEL_UNAVAILABLE);
    let (args, _) = fx.agy_runs().pop().unwrap();
    assert_eq!(value_of(&args, "--model"), Some("modello-inesistente"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn commit_message_uses_the_lightest_model_and_reads_nothing() {
    use archimede_core::engine::commit_message::CommitMessageOptions;

    let fx = Fixture::new(1, 600);
    // Un file di chiavi già tracciato, con il nome in maiuscolo: resta fuori dal diff.
    write(&fx.repo(1).join("PRIVATE.PEM"), "chiave vecchia\n");
    git(&fx.repo(1), &["add", "PRIVATE.PEM"]);
    git(
        &fx.repo(1),
        &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "Chiave"],
    );
    write(&fx.repo(1).join("PRIVATE.PEM"), "chiave-privatissima\n");
    write(&fx.repo(1).join("README.md"), "descrizione nuova\n");
    write(&fx.repo(1).join("nuovo.txt"), "contenuto del file nuovo\n");
    write(&fx.repo(1).join(".env"), "API_KEY=segretissima\n");
    let before = git(&fx.repo(1), &["status", "--porcelain"]);

    let draft = fx
        .engine
        .ai_commit_message(
            "svc1",
            CommitMessageOptions {
                include_untracked: true,
                ..CommitMessageOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        draft.message,
        "Aggiorna il README\n\nDescrive meglio il servizio."
    );
    assert!(!draft.truncated);
    assert_eq!(draft.usage.map(|u| u.total_tokens), Some(1500));
    // Il repository non cambia.
    assert_eq!(git(&fx.repo(1), &["status", "--porcelain"]), before);

    let runs = fx.agy_runs();
    assert_eq!(runs.len(), 1);
    let (args, _) = &runs[0];
    // Il modello più leggero tra quelli dell'agy finto (nessun Haiku: la variante -low).
    assert_eq!(value_of(args, "--model"), Some("gemini-4-hydrogen-low"));
    assert_eq!(value_of(args, "--mode"), Some("plan"));
    assert!(value_of(args, "--json-schema").unwrap().contains("subject"));
    assert!(!args.iter().any(|a| a == "--add-dir"));
    let settings = value_of(args, "--settings").unwrap();
    for rule in ["read_file(*)", "write_file(*)", "command(*)"] {
        assert!(settings.contains(rule), "{settings}");
    }
    // Il diff è nel prompt; il contenuto dei file con segreti no.
    let prompt = value_of(args, "-p").unwrap();
    assert!(prompt.contains("descrizione nuova"), "{prompt}");
    assert!(prompt.contains("contenuto del file nuovo"), "{prompt}");
    assert!(prompt.contains(".env"), "{prompt}");
    assert!(!prompt.contains("segretissima"), "{prompt}");
    assert!(prompt.contains("PRIVATE.PEM"), "{prompt}");
    assert!(!prompt.contains("privatissima"), "{prompt}");

    // Un modello scelto nelle impostazioni vince; senza modifiche non si chiama l'AI.
    fx.engine
        .ai_commit_message(
            "svc1",
            CommitMessageOptions {
                model: Some("gemini-4-hydrogen-high".into()),
                ..CommitMessageOptions::default()
            },
        )
        .await
        .unwrap();
    let runs = fx.agy_runs();
    assert_eq!(
        value_of(&runs[1].0, "--model"),
        Some("gemini-4-hydrogen-high")
    );
    let err = fx
        .engine
        .ai_commit_message("sano", CommitMessageOptions::default())
        .await
        .unwrap_err();
    assert_eq!(err.code(), "AI_NOTHING_TO_COMMIT");
    assert_eq!(fx.agy_runs().len(), 2);
}
