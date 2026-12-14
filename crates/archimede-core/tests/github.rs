//! Integrazione GitHub (§10, Fase 6) contro un server HTTP finto con risposte registrate
//! da GitHub (`tests/fixtures/github/`, owner e repository anonimizzati): richieste
//! condizionali con ETag, rate limit, download dei log con redirect, monitor adattivo e
//! import di un run fallito come errore `GH_CI_FAILED`. Nessuna chiamata reale.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use archimede_core::Database;
use archimede_core::adapters::github::api::GithubApi;
use archimede_core::adapters::github::model::{CiState, JobsPage, RunsPage};
use archimede_core::adapters::github::monitor::{
    CiTarget, GithubEvent, GithubMonitor, MonitorConfig,
};
use archimede_core::engine::model::{
    JobStatus, ResolvedNode, ServiceRef, ServiceResolver, StepStatus,
};
use archimede_core::engine::{Engine, EngineConfig, EngineEvent, EngineSink};
use archimede_core::errors::codes;
use wiremock::matchers::{header, header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/github")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

const RUNS: &str = "/repos/acme/shop/actions/runs";
const FAILED_RUN: &str = "49336949974";
const FAILED_JOB: u64 = 151_826_998_526;
const ETAG: &str = r#"W/"cd9c824f254ce517f40b6044a01de47be0fda2c446e609fea64c58e9e77b1db1""#;

fn json(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "application/json; charset=utf-8")
        .insert_header("x-ratelimit-limit", "5000")
        .insert_header("x-ratelimit-remaining", "4991")
        .insert_header("x-ratelimit-used", "9")
        .insert_header("x-ratelimit-reset", "1797268209")
        .insert_header("x-ratelimit-resource", "core")
        .set_body_string(body.to_owned())
}

fn api(server: &MockServer) -> GithubApi {
    GithubApi::new("token-di-prova", Some(&server.uri())).unwrap()
}

/// Mock delle risposte registrate: run del branch (con ETag e `304` alla seconda
/// richiesta), job del run fallito, log con redirect, PR aperte.
async fn mount_recorded(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(RUNS))
        .and(header("if-none-match", ETAG))
        .respond_with(ResponseTemplate::new(304).insert_header("etag", ETAG))
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(RUNS))
        .and(query_param("branch", "main"))
        .respond_with(json(&fixture("runs-main-failure.json")).insert_header("etag", ETAG))
        .with_priority(2)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{RUNS}/{FAILED_RUN}/jobs")))
        .respond_with(json(&fixture("jobs-run-failure.json")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/repos/acme/shop/actions/jobs/{FAILED_JOB}/logs"
        )))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{}/blob/job.log?sig=x", server.uri())),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/blob/job.log"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("job-test-rust.log")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/shop/pulls"))
        .respond_with(json("[]"))
        .mount(server)
        .await;
}

fn requests_to(requests: &[Request], prefix: &str) -> usize {
    requests
        .iter()
        .filter(|r| r.url.path().starts_with(prefix))
        .count()
}

#[tokio::test]
async fn conditional_requests_reuse_the_cache() {
    let server = MockServer::start().await;
    mount_recorded(&server).await;
    let api = api(&server);
    let route = format!("{RUNS}?branch=main&per_page=30");

    let first = api.get_json::<RunsPage>(&route).await.unwrap();
    assert!(first.modified);
    assert_eq!(first.value.workflow_runs.len(), 5);
    let second = api.get_json::<RunsPage>(&route).await.unwrap();
    assert!(!second.modified, "la seconda richiesta è servita dal 304");
    assert_eq!(second.value.workflow_runs[0].id, 49_336_949_974);
    assert_eq!(api.stats().requests, 2);
    assert_eq!(api.stats().not_modified, 1);

    let rate = api.rate().unwrap();
    assert_eq!((rate.limit, rate.remaining, rate.used), (5000, 4991, 9));

    // Il token va all'API con il formato atteso.
    let requests = server.received_requests().await.unwrap();
    let auth = requests[0].headers.get("authorization").unwrap();
    assert_eq!(auth, "Bearer token-di-prova");
    assert!(requests[1].headers.get("if-none-match").is_some());
    assert_eq!(
        requests[0].headers.get("x-github-api-version").unwrap(),
        "2022-11-28"
    );
}

/// Repository rinominato o trasferito: l'API risponde `301` verso `/repositories/{id}/…`.
/// Il redirect si segue (con il token e l'ETag), ma solo verso lo stesso host.
#[tokio::test]
async fn moved_repositories_are_followed_on_the_same_host() {
    let server = MockServer::start().await;
    let moved = "/repositories/42/actions/runs";
    Mock::given(method("GET"))
        .and(path("/repos/acme/old-name/actions/runs"))
        .respond_with(ResponseTemplate::new(301).insert_header(
            "location",
            format!("{}{moved}?branch=main&per_page=30", server.uri()).as_str(),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(moved))
        .and(header("if-none-match", ETAG))
        .respond_with(ResponseTemplate::new(304).insert_header("etag", ETAG))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(moved))
        .and(query_param("branch", "main"))
        .respond_with(json(&fixture("runs-main-failure.json")).insert_header("etag", ETAG))
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/elsewhere/pulls"))
        .respond_with(
            ResponseTemplate::new(301).insert_header("location", "https://example.invalid/pulls"),
        )
        .mount(&server)
        .await;

    let api = api(&server);
    let route = "/repos/acme/old-name/actions/runs?branch=main&per_page=30";
    let first = api.get_json::<RunsPage>(route).await.unwrap();
    assert!(first.modified);
    assert_eq!(first.value.workflow_runs.len(), 5);
    let second = api.get_json::<RunsPage>(route).await.unwrap();
    assert!(!second.modified, "l'ETag vale anche dopo il redirect");
    assert_eq!(api.stats().not_modified, 1);

    let requests = server.received_requests().await.unwrap();
    let followed: Vec<&Request> = requests.iter().filter(|r| r.url.path() == moved).collect();
    assert_eq!(followed.len(), 2);
    assert!(followed[0].headers.get("authorization").is_some());
    assert!(followed[1].headers.get("if-none-match").is_some());
    // Il 301 è permanente: la seconda richiesta va direttamente alla nuova destinazione.
    assert_eq!(requests_to(&requests, "/repos/acme/old-name"), 1);
    assert_eq!(api.stats().requests, 3);

    // Verso un altro host non si segue: resta un errore, nessuna richiesta fuori.
    let err = api
        .get_json::<serde_json::Value>("/repos/acme/elsewhere/pulls")
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::GH_UNKNOWN);
    assert!(err.detail.unwrap_or_default().contains("301"));
}

#[tokio::test]
async fn http_errors_are_classified() {
    let server = MockServer::start().await;
    let respond = |p: &str, t: ResponseTemplate| {
        Mock::given(method("GET"))
            .and(path(p.to_owned()))
            .respond_with(t)
    };
    respond(
        "/auth",
        ResponseTemplate::new(401).set_body_string(r#"{"message":"Bad credentials"}"#),
    )
    .mount(&server)
    .await;
    respond(
        "/missing",
        ResponseTemplate::new(404).set_body_string(r#"{"message":"Not Found"}"#),
    )
    .mount(&server)
    .await;
    let reset = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 120;
    respond(
        "/primary",
        ResponseTemplate::new(403)
            .insert_header("x-ratelimit-limit", "5000")
            .insert_header("x-ratelimit-remaining", "0")
            .insert_header("x-ratelimit-reset", reset.to_string().as_str())
            .set_body_string(r#"{"message":"API rate limit exceeded for user ID 1."}"#),
    )
    .mount(&server)
    .await;
    respond(
        "/secondary",
        ResponseTemplate::new(403)
            .insert_header("retry-after", "30")
            .set_body_string(r#"{"message":"You have exceeded a secondary rate limit."}"#),
    )
    .mount(&server)
    .await;
    respond(
        "/forbidden",
        ResponseTemplate::new(403)
            .set_body_string(r#"{"message":"Resource not accessible by integration"}"#),
    )
    .mount(&server)
    .await;
    respond("/down", ResponseTemplate::new(502))
        .mount(&server)
        .await;

    let api = api(&server);
    let err = |route: &'static str| {
        let api = &api;
        async move { api.get_json::<serde_json::Value>(route).await.unwrap_err() }
    };
    let auth = err("/auth").await;
    assert_eq!(auth.code, codes::GH_AUTH);
    assert!(auth.detail.unwrap().contains("Bad credentials"));
    assert_eq!(err("/missing").await.code, codes::GH_NOT_FOUND);
    let primary = err("/primary").await;
    assert_eq!(primary.code, codes::GH_RATE_LIMIT);
    let wait = primary.retry_after_ms.unwrap();
    assert!(
        (100_000..=121_000).contains(&wait),
        "attesa fino al reset: {wait}"
    );
    let secondary = err("/secondary").await;
    assert_eq!(secondary.code, codes::GH_RATE_LIMIT);
    assert_eq!(secondary.retry_after_ms, Some(30_000));
    assert_eq!(err("/forbidden").await.code, codes::GH_AUTH);
    let down = err("/down").await;
    assert_eq!(down.code, codes::GH_NETWORK);
    assert!(down.retryable);
}

#[tokio::test]
async fn job_logs_follow_the_redirect_and_keep_the_tail() {
    let server = MockServer::start().await;
    mount_recorded(&server).await;
    let api = api(&server);
    let full = api
        .job_log("acme", "shop", FAILED_JOB, 1 << 20)
        .await
        .unwrap();
    assert!(full.contains("test result: FAILED. 169 passed; 2 failed"));
    let tail = api
        .job_log("acme", "shop", FAILED_JOB, 16_000)
        .await
        .unwrap();
    assert!(tail.starts_with("[… log troncato"));
    assert!(tail.len() < 16_100);
    assert_eq!(full.lines().last(), tail.lines().last());
    assert!(tail.contains("##[error]Process completed with exit code 101."));

    let jobs = api
        .get_json::<JobsPage>(&format!("{RUNS}/{FAILED_RUN}/jobs"))
        .await
        .unwrap();
    assert_eq!(jobs.value.jobs.len(), 4);
}

fn target() -> CiTarget {
    CiTarget {
        service_id: "svc-shop".into(),
        owner: "acme".into(),
        repo: "shop".into(),
        branch: "main".into(),
        head: Some("8d6c9f6".into()),
    }
}

fn fast_monitor() -> MonitorConfig {
    MonitorConfig {
        active: Duration::from_millis(100),
        recent: Duration::from_millis(150),
        recent_window: Duration::from_millis(100),
        idle: Duration::from_millis(150),
        pulls: Duration::from_millis(600),
        backoff: Duration::from_millis(50),
        max_backoff: Duration::from_millis(200),
        concurrency: 2,
        low_rate_fraction: 0.1,
    }
}

async fn wait_for(events: &Mutex<Vec<GithubEvent>>, pred: impl Fn(&[GithubEvent]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !pred(&events.lock().unwrap()) {
        assert!(Instant::now() < deadline, "evento atteso non arrivato");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn monitor_polls_only_visible_services_with_an_active_window() {
    let server = MockServer::start().await;
    mount_recorded(&server).await;
    let events: Arc<Mutex<Vec<GithubEvent>>> = Arc::default();
    let sink_events = Arc::clone(&events);
    let monitor = GithubMonitor::start(
        Arc::new(move |e| sink_events.lock().unwrap().push(e)),
        fast_monitor(),
        tokio::runtime::Handle::current(),
    );
    monitor.set_api(Some(Arc::new(api(&server))));
    monitor.set_targets(vec![target()]);

    // Visibile ma finestra non attiva: nessuna richiesta.
    monitor.set_watch(
        BTreeSet::from(["svc-shop".to_owned()]),
        BTreeSet::new(),
        false,
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(server.received_requests().await.unwrap().is_empty());

    // Finestra attiva: stato, fallimento da importare, poi solo 304.
    monitor.set_watch(
        BTreeSet::from(["svc-shop".to_owned()]),
        BTreeSet::new(),
        true,
    );
    wait_for(&events, |e| {
        e.iter()
            .filter(|e| matches!(e, GithubEvent::Status(_)))
            .count()
            >= 3
    })
    .await;
    monitor.set_watch(BTreeSet::new(), BTreeSet::new(), true);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let snapshot = server.received_requests().await.unwrap().len();

    {
        let events = events.lock().unwrap();
        let status = events
            .iter()
            .find_map(|e| match e {
                GithubEvent::Status(s) => Some(s.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(status.ci, CiState::Failure);
        assert_eq!(status.repo, "acme/shop");
        assert_eq!(status.runs.len(), 1, "un solo workflow (CI)");
        assert_eq!(status.runs[0].attempt, 2);
        assert!(status.pulls.is_empty());
        let failures: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                GithubEvent::CiFailed(f) => Some(f.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            failures.len(),
            1,
            "lo stesso fallimento si segnala una volta"
        );
        assert_eq!(failures[0].runs[0].id, FAILED_RUN);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, GithubEvent::Rate(r) if r.remaining == 4991))
        );
    }
    let requests = server.received_requests().await.unwrap();
    let runs_requests: Vec<&Request> = requests.iter().filter(|r| r.url.path() == RUNS).collect();
    assert!(runs_requests.len() >= 3);
    assert!(
        runs_requests[1..]
            .iter()
            .all(|r| r.headers.get("if-none-match").is_some()),
        "dopo la prima, solo richieste condizionali"
    );
    // Le PR si rileggono meno spesso dei run.
    let pulls = requests_to(&requests, "/repos/acme/shop/pulls");
    assert!(
        pulls >= 1 && pulls < runs_requests.len(),
        "PR {pulls}, run {}",
        runs_requests.len()
    );

    // Nessun servizio visibile: il monitor si ferma.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(server.received_requests().await.unwrap().len(), snapshot);
    assert!(!monitor.is_polling());

    // Richiesta esplicita: un controllo anche se non visibile.
    monitor.refresh("svc-shop");
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.received_requests().await.unwrap().len() == snapshot {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rate_limit_pauses_the_monitor() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(RUNS))
        .and(header_exists("authorization"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "60")
                .set_body_string(r#"{"message":"secondary rate limit"}"#),
        )
        .mount(&server)
        .await;
    let events: Arc<Mutex<Vec<GithubEvent>>> = Arc::default();
    let sink_events = Arc::clone(&events);
    let monitor = GithubMonitor::start(
        Arc::new(move |e| sink_events.lock().unwrap().push(e)),
        fast_monitor(),
        tokio::runtime::Handle::current(),
    );
    monitor.set_api(Some(Arc::new(api(&server))));
    let mut second = target();
    second.service_id = "svc-other".into();
    monitor.set_targets(vec![target(), second]);
    monitor.set_watch(
        BTreeSet::from(["svc-shop".to_owned()]),
        BTreeSet::from(["svc-other".to_owned()]),
        true,
    );
    wait_for(&events, |e| {
        e.iter().any(|e| {
            matches!(e, GithubEvent::Status(s)
                if s.issue.as_ref().is_some_and(|i| i.code == codes::GH_RATE_LIMIT && i.retry_at.is_some()))
        })
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let requests = server.received_requests().await.unwrap().len();
    assert!(
        requests <= 2,
        "con il limite esaurito non si fanno altre richieste ({requests})"
    );
}

struct OneService(ServiceRef);

impl ServiceResolver for OneService {
    fn resolve(&self, node_id: &str) -> archimede_core::Result<ResolvedNode> {
        if node_id != self.0.id {
            return Err(archimede_core::Error::not_found("NODE_NOT_FOUND", node_id));
        }
        Ok(ResolvedNode {
            label: self.0.name.clone(),
            services: vec![self.0.clone()],
        })
    }
}

async fn job_finished(events: &Mutex<Vec<EngineEvent>>, job_id: &str) -> JobStatus {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = events.lock().unwrap().iter().find_map(|e| match e {
            EngineEvent::JobFinished(s) if s.id == job_id => Some(s.status),
            _ => None,
        }) {
            return status;
        }
        assert!(Instant::now() < deadline, "job non terminato");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_run_becomes_an_analyzable_error() {
    let server = MockServer::start().await;
    mount_recorded(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let repo: PathBuf = dir.path().join("shop");
    common::init_repo(&repo);
    let service = ServiceRef {
        id: "svc-shop".into(),
        name: "shop".into(),
        path: repo.display().to_string(),
        project: "Shop".into(),
    };
    let events: Arc<Mutex<Vec<EngineEvent>>> = Arc::default();
    let sink_events = Arc::clone(&events);
    let sink: EngineSink = Arc::new(move |e| sink_events.lock().unwrap().push(e));
    let engine = Engine::open(
        Database::open_in_memory().unwrap(),
        dir.path().join("runs"),
        EngineConfig::default(),
        Arc::new(OneService(service)),
        sink,
        tokio::runtime::Handle::current(),
    )
    .unwrap();
    engine.set_github(Some(Arc::new(api(&server))));

    // Lo stato letto dal monitor (stesse risposte registrate).
    let monitor_events: Arc<Mutex<Vec<GithubEvent>>> = Arc::default();
    let sink_events = Arc::clone(&monitor_events);
    let monitor = GithubMonitor::start(
        Arc::new(move |e| sink_events.lock().unwrap().push(e)),
        fast_monitor(),
        tokio::runtime::Handle::current(),
    );
    monitor.set_api(Some(Arc::new(api(&server))));
    monitor.set_targets(vec![target()]);
    monitor.refresh("svc-shop");
    wait_for(&monitor_events, |e| {
        e.iter().any(|e| matches!(e, GithubEvent::CiFailed(_)))
    })
    .await;
    let failure = monitor_events
        .lock()
        .unwrap()
        .iter()
        .find_map(|e| match e {
            GithubEvent::CiFailed(f) => Some(f.clone()),
            _ => None,
        })
        .unwrap();

    let job = engine
        .import_ci_failure(failure.clone())
        .await
        .unwrap()
        .expect("primo import");
    assert_eq!(job_finished(&events, &job.id).await, JobStatus::Failed);
    let summary = engine.job(&job.id).unwrap();
    assert!(!summary.can_retry_failed, "la CI si riesegue da GitHub");
    let step = &summary.steps[0];
    assert_eq!(step.status, StepStatus::Failed);
    let error = step.error.as_ref().unwrap();
    assert_eq!(error.code, codes::GH_CI_FAILED);
    let location = error.location.as_ref().unwrap();
    assert_eq!(
        location.step.as_deref(),
        Some("Controlli (Linux) › Test Rust")
    );
    assert_eq!(location.file.as_deref(), Some(".github/workflows/ci.yml"));
    assert!(error.detail.as_ref().unwrap().contains("CI #"));

    // Report Markdown con l'estratto del log pulito (niente timestamp né escape ANSI).
    let (_, report) = engine.error_report(&job.id, &step.id).unwrap();
    assert!(report.contains("GH_CI_FAILED"));
    assert!(report.contains("test result: FAILED. 169 passed; 2 failed"));
    assert!(!report.contains("\u{1b}["));
    assert!(!report.contains("2026-12-14T16:46:52"));

    // L'errore è aperto sul servizio (bolla rossa) e analizzabile come gli altri.
    let overlay = engine.overlay();
    let open = &overlay.errors["svc-shop"];
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].slot, "github_ci");
    assert_eq!(open[0].code, codes::GH_CI_FAILED);

    // Lo stesso fallimento non si importa due volte; la CI verde chiude l'errore.
    assert!(engine.import_ci_failure(failure).await.unwrap().is_none());
    engine.resolve_ci("svc-shop");
    assert!(!engine.overlay().errors.contains_key("svc-shop"));
}
