//! Prove reali con Antigravity CLI (Fase 5): **una** analisi in sola lettura di una build
//! Docker volutamente rotta e **un** messaggio di commit sul modello più leggero, su
//! repository temporanei isolati.
//!
//! Gira solo con `ARCHIMEDE_REAL_AGY=1`: servono `agy` installato e con l'accesso fatto
//! (`agy login`), Docker attivo e la rete. Consuma quota del piano Antigravity, quindi non
//! è mai eseguita in CI. Verifica che la diagnosi arrivi, che sia strutturata e che il
//! repository non venga modificato.

#![allow(clippy::unwrap_used)]

mod common;

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use archimede_core::Database;
use archimede_core::adapters::ai::AiOptions;
use archimede_core::discovery::Workspace;
use archimede_core::engine::ai_session::AiSessionStatus;
use archimede_core::engine::model::{DockerMode, JobRequest, JobSummary, StepStatus};
use archimede_core::engine::{Engine, EngineConfig, EngineEvent, EngineSink};
use archimede_core::model::WorkspaceEvent;
use common::{commit_file, git, init_repo, write};

const BUSYBOX: &str = "busybox:1.37";

type Events = Arc<Mutex<Vec<EngineEvent>>>;

async fn finished(events: &Events, job_id: &str) -> JobSummary {
    let deadline = Instant::now() + Duration::from_secs(900);
    loop {
        if let Some(summary) = events.lock().unwrap().iter().find_map(|e| match e {
            EngineEvent::JobFinished(s) if s.id == job_id => Some(s.clone()),
            _ => None,
        }) {
            return summary;
        }
        assert!(Instant::now() < deadline, "il job {job_id} non è terminato");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_agy_diagnoses_a_broken_docker_build() {
    if std::env::var("ARCHIMEDE_REAL_AGY").as_deref() != Ok("1") {
        eprintln!("ARCHIMEDE_REAL_AGY non impostata: prova reale con agy saltata");
        return;
    }
    let pulled = Command::new("docker")
        .args(["pull", "--quiet", BUSYBOX])
        .status()
        .unwrap();
    assert!(pulled.success());

    // Un servizio la cui build fallisce: lo script cerca `config/versione.txt`, ma nel
    // repository il file si chiama `config/version.txt`.
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let repo = ws.join("prova-ai").join("contatore");
    init_repo(&repo);
    commit_file(&repo, "config/version.txt", "1.4.2\n", "versione");
    commit_file(
        &repo,
        "build.sh",
        "#!/bin/sh\nset -e\nVERSIONE=$(cat /src/config/versione.txt)\necho \"build $VERSIONE\"\n",
        "script di build",
    );
    commit_file(
        &repo,
        "Dockerfile",
        &format!("FROM {BUSYBOX}\nCOPY . /src\nRUN sh /src/build.sh\n"),
        "Dockerfile",
    );
    write(
        &ws.join("prova-ai").join("archimede.toml"),
        "[project]\nregistry = \"127.0.0.1:5999/archimede-prova\"\n",
    );
    let head = git(&repo, &["rev-parse", "HEAD"]);

    let db = Arc::new(Mutex::new(
        Database::open(&tmp.path().join("db.sqlite")).unwrap(),
    ));
    let sink = Arc::new(|_: WorkspaceEvent| {});
    let workspace = Workspace::open(Arc::clone(&db), sink).unwrap();
    let tree = workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    let service = tree
        .projects
        .iter()
        .flat_map(|p| p.services.iter())
        .find(|s| s.name == "contatore")
        .unwrap()
        .clone();

    let events: Events = Arc::default();
    let sink_events = Arc::clone(&events);
    let sink: EngineSink = Arc::new(move |e| sink_events.lock().unwrap().push(e));
    let engine = Engine::open(
        Database::open(&tmp.path().join("engine.sqlite")).unwrap(),
        tmp.path().join("runs"),
        EngineConfig::default(),
        Arc::new(workspace.clone()),
        sink,
        tokio::runtime::Handle::current(),
    )
    .unwrap();

    let health = engine.ai_health(false, true).await;
    assert!(health.ready(), "agy non pronto: {health:?}");

    // La build fallisce.
    let job = engine
        .start(JobRequest::Docker {
            node_id: service.id.clone(),
            mode: DockerMode::Build,
            policy: None,
        })
        .await
        .unwrap();
    let job = finished(&events, &job.id).await;
    let failed = job
        .steps
        .iter()
        .find(|s| s.status == StepStatus::Failed)
        .unwrap_or_else(|| panic!("la build doveva fallire: {job:#?}"));

    // Un clic: analisi dello step fallito con il vero agy.
    let started = Instant::now();
    let analysis = engine
        .start(JobRequest::AiAnalyze {
            job_id: job.id.clone(),
            step_id: failed.id.clone(),
            options: AiOptions::default(),
        })
        .await
        .unwrap();
    let done = finished(&events, &analysis.id).await;
    let session = engine.ai_session(&analysis.id).unwrap();
    println!(
        "Analisi reale in {:.0} s:\n{}",
        started.elapsed().as_secs_f64(),
        serde_json::to_string_pretty(&session).unwrap()
    );
    // Log completo dello step (stream di agy reso leggibile), utile se qualcosa non torna.
    let page = engine
        .read_log(&analysis.id, &done.steps[0].id, 1, 5000)
        .unwrap();
    for line in &page.lines {
        println!("│ {}", line.text);
    }
    let raw = tmp
        .path()
        .join("runs")
        .join(&analysis.id)
        .join("ai")
        .join("agy-stream.ndjson");
    let keep = std::env::temp_dir().join("archimede-agy-stream-reale.ndjson");
    let _ = std::fs::copy(&raw, &keep);
    println!("stream grezzo copiato in {}", keep.display());
    assert_eq!(session.status, AiSessionStatus::Succeeded, "{done:#?}");
    let diagnosis = session.diagnosis.as_ref().expect("diagnosi strutturata");
    let text = format!("{} {}", diagnosis.root_cause, diagnosis.proposed_fix).to_lowercase();
    assert!(text.contains("version"), "{diagnosis:#?}");
    assert!(
        !session
            .warnings
            .iter()
            .any(|w| w.contains("modificato durante l'analisi")),
        "{:?}",
        session.warnings
    );
    // Sola lettura: niente commit, niente file nuovi o modificati.
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&repo, &["status", "--porcelain"]), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_agy_writes_a_commit_message_with_the_lightest_model() {
    use archimede_core::engine::commit_message::CommitMessageOptions;

    if std::env::var("ARCHIMEDE_REAL_AGY").as_deref() != Ok("1") {
        eprintln!("ARCHIMEDE_REAL_AGY non impostata: prova reale con agy saltata");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let repo = ws.join("prova-commit").join("saluti");
    init_repo(&repo);
    commit_file(
        &repo,
        "saluti.py",
        "def saluta(nome):\n    print('Ciao ' + nome)\n",
        "Aggiunge saluta()",
    );
    commit_file(&repo, "README.md", "# Saluti\n", "Aggiunge il README");
    write(
        &repo.join("saluti.py"),
        "def saluta(nome, lingua='it'):\n    if lingua == 'en':\n        print('Hello ' + nome)\n    else:\n        print('Ciao ' + nome)\n",
    );
    write(
        &repo.join("test_saluti.py"),
        "from saluti import saluta\n\ndef test_en():\n    saluta('Ada', 'en')\n",
    );
    let status = git(&repo, &["status", "--porcelain"]);

    let db = Arc::new(Mutex::new(
        Database::open(&tmp.path().join("db.sqlite")).unwrap(),
    ));
    let workspace = Workspace::open(Arc::clone(&db), Arc::new(|_: WorkspaceEvent| {})).unwrap();
    let tree = workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    let service = tree
        .projects
        .iter()
        .flat_map(|p| p.services.iter())
        .find(|s| s.name == "saluti")
        .unwrap()
        .clone();
    let engine = Engine::open(
        Database::open(&tmp.path().join("engine.sqlite")).unwrap(),
        tmp.path().join("runs"),
        EngineConfig::default(),
        Arc::new(workspace.clone()),
        Arc::new(|_| {}),
        tokio::runtime::Handle::current(),
    )
    .unwrap();

    let started = Instant::now();
    let draft = engine
        .ai_commit_message(
            &service.id,
            CommitMessageOptions {
                include_untracked: true,
                ..CommitMessageOptions::default()
            },
        )
        .await
        .unwrap();
    println!(
        "Messaggio reale in {:.0} s:\n{}",
        started.elapsed().as_secs_f64(),
        serde_json::to_string_pretty(&draft).unwrap()
    );
    let subject = draft.message.lines().next().unwrap();
    assert!(!subject.trim().is_empty());
    assert!(subject.chars().count() <= 100, "{subject}");
    assert!(draft.model.is_some(), "{draft:?}");
    // Nessuna modifica al repository.
    assert_eq!(git(&repo, &["status", "--porcelain"]), status);
}
