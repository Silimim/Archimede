//! Build e push con Docker reale e un registry locale `registry:2` (§7.3, §7.4, §14).
//!
//! Gira solo con `ARCHIMEDE_DOCKER_TESTS=1` (CI Linux; in locale con Docker Desktop
//! attivo): servono il daemon, buildx e la rete per scaricare `busybox` e `registry:2`.
//! Tutto avviene in cartelle temporanee e su un registry locale su una porta libera;
//! container e immagini creati vengono rimossi alla fine.
//!
//! Scenario di accettazione della Fase 4: un progetto con 5 servizi, uno rotto. I 4 sani
//! vengono costruiti e pubblicati (con l'ordine del DAG: `api` dopo `base`), quello rotto
//! è rosso con lo step e la riga esatti del Dockerfile nel report; un build arg segreto
//! non compare nei log; dopo la correzione "riprova falliti" ricostruisce solo lui.

#![allow(clippy::unwrap_used)]

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use archimede_core::Database;
use archimede_core::adapters::docker::settings::{MemoryStore, SecretStore, secret_key};
use archimede_core::discovery::Workspace;
use archimede_core::engine::model::PlannedOutcome;
use archimede_core::engine::model::{
    DockerMode, JobRequest, JobStatus, JobSummary, StepStatus, StepSummary,
};
use archimede_core::engine::{Engine, EngineConfig, EngineEvent, EngineSink};
use archimede_core::errors::codes;
use archimede_core::model::WorkspaceEvent;
use common::{commit_file, init_repo, write};

const SECRET: &str = "s3greto-di-prova-8b1f";
const BUSYBOX: &str = "busybox:1.37";

fn enabled() -> bool {
    std::env::var("ARCHIMEDE_DOCKER_TESTS").is_ok_and(|v| v == "1")
}

fn docker(args: &[&str]) -> (bool, String) {
    let out = Command::new("docker").args(args).output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text.trim().to_owned())
}

/// Registry `registry:2` su una porta libera di 127.0.0.1, rimosso alla fine con le
/// immagini locali del test.
struct Registry {
    container: String,
    port: u16,
}

impl Registry {
    /// Porta fissa libera tra 5800 e 5999: con Docker Desktop il daemon non raggiunge le
    /// porte effimere assegnate da `-p 127.0.0.1::5000`.
    fn start() -> Self {
        let mut started = None;
        for port in 5800..6000u16 {
            if std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
                continue;
            }
            let (ok, id) = docker(&[
                "run",
                "-d",
                "--rm",
                "-p",
                &format!("127.0.0.1:{port}:5000"),
                "--label",
                "archimede-test=1",
                "registry:2",
            ]);
            if ok {
                started = Some((id, port));
                break;
            }
        }
        let (container, port) = started.expect("registry non avviato");
        let registry = Self { container, port };
        let deadline = Instant::now() + Duration::from_secs(30);
        while registry.get("/v2/").is_none() {
            assert!(Instant::now() < deadline, "il registry non risponde");
            std::thread::sleep(Duration::from_millis(200));
        }
        registry
    }

    fn prefix(&self) -> String {
        format!("127.0.0.1:{}/archimede-test", self.port)
    }

    /// GET HTTP minimale sul registry.
    fn get(&self, path: &str) -> Option<String> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
        )
        .ok()?;
        let mut body = String::new();
        stream.read_to_string(&mut body).ok()?;
        body.starts_with("HTTP/1.1 200").then_some(body)
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        let _ = docker(&["rm", "-f", &self.container]);
        let (_, images) = docker(&[
            "image",
            "ls",
            "--format",
            "{{.Repository}}:{{.Tag}}",
            "--filter",
            &format!("reference={}/*", self.prefix()),
        ]);
        for image in images.lines().filter(|l| !l.trim().is_empty()) {
            let _ = docker(&["image", "rm", "-f", image.trim()]);
        }
    }
}

type Events = Arc<Mutex<Vec<EngineEvent>>>;

async fn finished(events: &Events, job_id: &str) -> JobSummary {
    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        if let Some(summary) = events.lock().unwrap().iter().find_map(|e| match e {
            EngineEvent::JobFinished(s) if s.id == job_id => Some(s.clone()),
            _ => None,
        }) {
            return summary;
        }
        assert!(Instant::now() < deadline, "il job {job_id} non è terminato");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn steps<'a>(job: &'a JobSummary, service: &str) -> Vec<&'a StepSummary> {
    job.steps
        .iter()
        .filter(|s| s.service.name == service)
        .collect()
}

fn step<'a>(job: &'a JobSummary, service: &str, label: &str) -> &'a StepSummary {
    steps(job, service)
        .into_iter()
        .find(|s| s.label.starts_with(label))
        .unwrap_or_else(|| panic!("{service}: nessuno step {label}"))
}

fn dockerfile(repo: &Path, content: &str) {
    commit_file(repo, "Dockerfile", content, "Dockerfile");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)]
async fn build_and_push_five_services_with_one_broken() {
    if !enabled() {
        eprintln!("ARCHIMEDE_DOCKER_TESTS non impostata: test con Docker saltato");
        return;
    }
    let (ok, pulled) = docker(&["pull", "--quiet", BUSYBOX]);
    assert!(ok, "pull di {BUSYBOX}: {pulled}");
    let registry = Registry::start();
    let prefix = registry.prefix();

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let project = ws.join("negozio");
    for name in ["base", "api", "web", "worker", "rotto"] {
        init_repo(&project.join(name));
    }
    dockerfile(
        &project.join("base"),
        &format!("FROM {BUSYBOX}\nRUN echo base > /base.txt\n"),
    );
    // `api` parte dall'immagine di `base`: va costruito dopo.
    dockerfile(
        &project.join("api"),
        &format!("FROM {prefix}/base:latest\nRUN cat /base.txt\n"),
    );
    dockerfile(
        &project.join("web"),
        &format!("FROM {BUSYBOX}\nCOPY README.md /web/\n"),
    );
    dockerfile(
        &project.join("worker"),
        &format!("FROM {BUSYBOX}\nARG CHIAVE_BUILD\nRUN echo \"valore: $CHIAVE_BUILD\"\n"),
    );
    dockerfile(
        &project.join("rotto"),
        &format!("FROM {BUSYBOX}\nRUN echo prima\nRUN echo \"compilazione\" && exit 3\n"),
    );
    write(
        &project.join("archimede.toml"),
        &format!(
            "[project]\nregistry = \"{prefix}\"\ntag_latest = true\n\
             secret_build_args = [\"CHIAVE_BUILD\"]\n"
        ),
    );

    let db = Arc::new(Mutex::new(
        Database::open(&tmp.path().join("db.sqlite")).unwrap(),
    ));
    let sink = Arc::new(|_: WorkspaceEvent| {});
    let workspace = Workspace::open(Arc::clone(&db), sink).unwrap();
    let tree = workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    let shop = tree.projects.iter().find(|p| p.name == "negozio").unwrap();
    assert_eq!(shop.services.len(), 5);

    let secrets = Arc::new(MemoryStore::default());
    secrets
        .set(&secret_key(&shop.id, "CHIAVE_BUILD"), SECRET)
        .unwrap();

    let events: Events = Arc::default();
    let sink_events = Arc::clone(&events);
    let sink: EngineSink = Arc::new(move |e| sink_events.lock().unwrap().push(e));
    let engine = Engine::open_with_secrets(
        Database::open(&tmp.path().join("engine.sqlite")).unwrap(),
        tmp.path().join("runs"),
        EngineConfig::default(),
        Arc::new(workspace.clone()),
        sink,
        tokio::runtime::Handle::current(),
        secrets,
    )
    .unwrap();

    // Anteprima: immagini, tag e ordine.
    let request = JobRequest::Docker {
        node_id: shop.id.clone(),
        mode: DockerMode::BuildPush,
        policy: None,
    };
    let plan = engine.plan(request.clone()).await.unwrap();
    assert_eq!(plan.blocked, None, "{plan:#?}");
    assert_eq!(plan.runnable, 5);
    for id in ["docker", "daemon", "buildx", "disk"] {
        assert!(plan.checks.iter().any(|c| c.id == id), "controllo {id}");
    }
    let api = plan
        .services
        .iter()
        .find(|s| s.service.name == "api")
        .unwrap();
    assert_eq!(api.images[0].after, vec!["base".to_owned()]);
    let refs = &api.images[0].references;
    assert_eq!(refs.len(), 2);
    assert!(refs[0].starts_with(&format!("{prefix}/api:")));
    assert!(refs[0].contains('-'), "tag <branch>-<sha7>: {}", refs[0]);
    assert_eq!(refs[1], format!("{prefix}/api:latest"));

    // Esecuzione.
    let job = engine.start(request).await.unwrap();
    let job = finished(&events, &job.id).await;
    assert_eq!(job.status, JobStatus::PartiallyFailed, "{job:#?}");
    for name in ["base", "api", "web", "worker"] {
        assert_eq!(
            step(&job, name, "Push").status,
            StepStatus::Succeeded,
            "{name}: {job:#?}"
        );
        assert_eq!(step(&job, name, "Push").data.pushed.len(), 2);
        assert!(step(&job, name, "Push").data.digest.is_some());
    }
    // api costruito dopo base.
    let base_build = step(&job, "base", "Build");
    let api_build = step(&job, "api", "Build");
    assert!(api_build.depends_on.contains(&base_build.id));
    assert!(api_build.started_at.unwrap() >= base_build.finished_at.unwrap());
    // Il servizio rotto: build rossa con step e riga, push saltato.
    let broken = step(&job, "rotto", "Build");
    assert_eq!(broken.status, StepStatus::Failed);
    let error = broken.error.as_ref().unwrap();
    assert_eq!(error.code, codes::DOCKER_BUILD_STEP_FAILED, "{error:#?}");
    let location = error.location.as_ref().unwrap();
    assert_eq!(location.line, Some(3));
    assert!(
        location
            .step
            .as_deref()
            .is_some_and(|s| s.contains("RUN echo \"compilazione\" && exit 3")),
        "{location:?}"
    );
    let push = step(&job, "rotto", "Push");
    assert_eq!(push.status, StepStatus::Skipped);
    assert_eq!(push.data.blocked_by.as_deref(), Some(broken.id.as_str()));
    let (_, report) = engine.error_report(&job.id, &broken.id).unwrap();
    assert!(report.contains("DOCKER_BUILD_STEP_FAILED"), "{report}");
    assert!(report.contains("Dockerfile (riga 3)"), "{report}");
    assert!(
        report.contains("RUN echo \"compilazione\" && exit 3"),
        "{report}"
    );
    // Errore aperto sul servizio rotto.
    let overlay = engine.overlay();
    assert!(
        overlay
            .errors
            .values()
            .flatten()
            .any(|e| e.slot == "docker_build")
    );

    // Il segreto non compare nei log, ma il processo l'ha ricevuto.
    let worker = step(&job, "worker", "Build");
    let page = engine.read_log(&job.id, &worker.id, 1, 5000).unwrap();
    let text: String = page.lines.iter().map(|l| format!("{}\n", l.text)).collect();
    assert!(!text.contains(SECRET), "segreto nei log:\n{text}");
    assert!(text.contains("valore: ***"), "{text}");
    assert!(text.contains("--build-arg CHIAVE_BUILD "), "{text}");

    // Nel registry ci sono le 4 immagini sane.
    let catalog = registry.get("/v2/_catalog").unwrap();
    for name in ["base", "api", "web", "worker"] {
        assert!(
            catalog.contains(&format!("archimede-test/{name}")),
            "{catalog}"
        );
    }
    assert!(!catalog.contains("archimede-test/rotto"), "{catalog}");

    // Correzione e "riprova falliti": riparte solo il servizio rotto.
    dockerfile(
        &project.join("rotto"),
        &format!("FROM {BUSYBOX}\nRUN echo prima\nRUN echo \"compilazione\"\n"),
    );
    workspace.rescan();
    let retry = engine
        .start(JobRequest::RetryFailed {
            job_id: job.id.clone(),
        })
        .await
        .unwrap();
    let retry = finished(&events, &retry.id).await;
    assert_eq!(retry.status, JobStatus::Succeeded, "{retry:#?}");
    assert!(retry.steps.iter().all(|s| s.service.name == "rotto"));
    assert_eq!(step(&retry, "rotto", "Push").status, StepStatus::Succeeded);
    assert!(engine.overlay().errors.is_empty());
    let catalog = registry.get("/v2/_catalog").unwrap();
    assert!(catalog.contains("archimede-test/rotto"), "{catalog}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn push_needs_a_registry_and_the_local_image() {
    if !enabled() {
        eprintln!("ARCHIMEDE_DOCKER_TESTS non impostata: test con Docker saltato");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let repo = ws.join("solo");
    init_repo(&repo);
    dockerfile(&repo, &format!("FROM {BUSYBOX}\n"));
    let db = Arc::new(Mutex::new(
        Database::open(&tmp.path().join("db.sqlite")).unwrap(),
    ));
    let workspace = Workspace::open(db, Arc::new(|_: WorkspaceEvent| {})).unwrap();
    let tree = workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    let node = tree.projects[0].services[0].id.clone();
    let sink: EngineSink = Arc::new(|_| {});
    let engine = Engine::open_with_secrets(
        Database::open_in_memory().unwrap(),
        tmp.path().join("runs"),
        EngineConfig::default(),
        Arc::new(workspace.clone()),
        sink,
        tokio::runtime::Handle::current(),
        Arc::new(MemoryStore::default()),
    )
    .unwrap();

    // Senza registry (D1: nessun default globale) il push è bloccato dal preflight.
    let plan = engine
        .plan(JobRequest::Docker {
            node_id: node.clone(),
            mode: DockerMode::Push,
            policy: None,
        })
        .await
        .unwrap();
    let code = fail_code(&plan.services[0].outcome);
    assert_eq!(code, codes::DOCKER_REGISTRY_NOT_CONFIGURED, "{plan:#?}");

    // Con un registry ma senza immagine locale: DOCKER_IMAGE_NOT_FOUND.
    write(
        &repo.join("archimede.toml"),
        "[project]\nregistry = \"127.0.0.1:5999/archimede-test\"\n",
    );
    workspace.rescan();
    let plan = engine
        .plan(JobRequest::Docker {
            node_id: node,
            mode: DockerMode::Push,
            policy: None,
        })
        .await
        .unwrap();
    let code = fail_code(&plan.services[0].outcome);
    assert_eq!(code, codes::DOCKER_IMAGE_NOT_FOUND, "{plan:#?}");
}

fn fail_code(outcome: &PlannedOutcome) -> String {
    match outcome {
        PlannedOutcome::Fail { error } => error.code.clone(),
        other => format!("{other:?}"),
    }
}
