//! Il parser degli errori Docker sui log reali di `tests/fixtures/docker/` (§14).
//!
//! Ogni file si chiama `<CODICE>__<variante>.txt` e contiene un'intestazione (`# op:`,
//! `# exit:`, `# docker:`) seguita dall'output reale di `docker buildx build
//! --progress=plain` o `docker push`. I file `BUILD_OK__*` e `PUSH_OK__*` sono esecuzioni
//! riuscite. Le fixture si rigenerano con `tests/fixtures/docker/genera.sh`.

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use archimede_core::errors::docker::{DockerOp, classify, parse_buildkit};
use archimede_core::errors::{ErrorCategory, TAXONOMY, codes};

struct Fixture {
    name: String,
    expected: String,
    op: DockerOp,
    exit: Option<i32>,
    lines: Vec<String>,
}

fn fixtures() -> Vec<Fixture> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/docker");
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("cartella delle fixture") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("txt") {
            continue;
        }
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let expected = name.split("__").next().unwrap().to_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        let mut op = DockerOp::Build;
        let mut exit = None;
        let mut lines = Vec::new();
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("# op: ") {
                op = if v.trim() == "push" {
                    DockerOp::Push
                } else {
                    DockerOp::Build
                };
            } else if let Some(v) = line.strip_prefix("# exit: ") {
                exit = v.trim().parse().ok();
            } else if !line.starts_with("# op") && !line.starts_with("# docker:") {
                lines.push(line.to_owned());
            }
        }
        out.push(Fixture {
            name,
            expected,
            op,
            exit,
            lines,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn get<'a>(all: &'a [Fixture], name: &str) -> &'a Fixture {
    all.iter().find(|f| f.name == name).unwrap()
}

#[test]
fn every_fixture_is_classified_as_its_file_name_says() {
    let all = fixtures();
    assert!(all.len() >= 20, "fixture mancanti: {}", all.len());
    for f in all.iter().filter(|f| !f.expected.ends_with("_OK")) {
        assert_ne!(f.exit, Some(0), "{} dovrebbe essere un errore", f.name);
        let err = classify(f.op, f.exit, &f.lines);
        assert_eq!(err.code, f.expected, "fixture {}", f.name);
        assert_eq!(err.exit_code, f.exit);
        assert!(err.detail.is_some(), "{} senza dettaglio", f.name);
    }
    for f in all.iter().filter(|f| f.expected.ends_with("_OK")) {
        assert_eq!(f.exit, Some(0), "{}", f.name);
    }
}

#[test]
fn every_docker_code_has_a_fixture() {
    let all = fixtures();
    let skip = [
        // Controlli del preflight: non nascono dall'output della CLI.
        codes::DOCKER_REGISTRY_NOT_CONFIGURED,
        codes::DOCKER_NAME_INVALID,
    ];
    for spec in TAXONOMY.iter().filter(|s| {
        matches!(
            s.category,
            ErrorCategory::DockerBuild | ErrorCategory::DockerPush
        )
    }) {
        if skip.contains(&spec.code) {
            continue;
        }
        assert!(
            all.iter().any(|f| f.expected == spec.code),
            "nessuna fixture per {}",
            spec.code
        );
    }
}

#[test]
fn step_failure_reports_step_and_dockerfile_line() {
    let all = fixtures();
    let f = get(&all, "DOCKER_BUILD_STEP_FAILED__run_exit");
    let err = classify(f.op, f.exit, &f.lines);
    let loc = err.location.clone().unwrap();
    assert_eq!(
        loc.step.as_deref(),
        Some("#7 [4/5] RUN echo \"compilazione\" && exit 3")
    );
    assert_eq!(loc.file_line().as_deref(), Some("Dockerfile:4"));
    assert!(err.detail.unwrap().contains("exit code: 3"));
    assert!(err.message.contains("#7 [4/5]"));

    let f = get(&all, "DOCKER_BUILD_STEP_FAILED__multistage");
    let loc = classify(f.op, f.exit, &f.lines).location.unwrap();
    assert_eq!(
        loc.step.as_deref(),
        Some("#6 [build 3/3] RUN cat /non/esiste")
    );
    assert_eq!(loc.line, Some(3));

    let f = get(&all, "DOCKER_BUILD_STEP_FAILED__copy_missing");
    let loc = classify(f.op, f.exit, &f.lines).location.unwrap();
    assert_eq!(loc.step.as_deref(), Some("#5 [2/2] COPY manca.txt /app/"));
    assert_eq!(loc.line, Some(2));
}

#[test]
fn other_build_errors_carry_their_context() {
    let all = fixtures();
    let f = get(&all, "DOCKER_BUILD_BASE_IMAGE_PULL__not_found");
    let err = classify(f.op, f.exit, &f.lines);
    assert!(!err.retryable, "un'immagine inesistente non si ritenta");
    assert_eq!(err.location.unwrap().line, Some(1));

    let f = get(&all, "DOCKER_BUILD_BASE_IMAGE_PULL__network");
    assert!(classify(f.op, f.exit, &f.lines).retryable);

    let f = get(&all, "DOCKER_BUILD_OOM__exit_137");
    let err = classify(f.op, f.exit, &f.lines);
    assert_eq!(err.location.unwrap().line, Some(2));

    let f = get(&all, "DOCKER_DOCKERFILE_INVALID__unknown_instruction");
    let err = classify(f.op, f.exit, &f.lines);
    assert_eq!(
        err.location.unwrap().file_line().as_deref(),
        Some("Dockerfile:2")
    );
    assert!(err.detail.unwrap().contains("RUNN"));

    let f = get(&all, "ENV_DISK_LOW__no_space");
    let err = classify(f.op, f.exit, &f.lines);
    assert!(err.detail.unwrap().contains("No space left on device"));
    assert_eq!(err.location.unwrap().line, Some(3));

    let ok = get(&all, "BUILD_OK__semplice");
    let parsed = parse_buildkit(&ok.lines);
    assert_eq!(parsed.step, None);
}

#[test]
fn rate_limit_honours_retry_after() {
    let all = fixtures();
    let f = get(&all, "DOCKER_REGISTRY_RATE_LIMIT__429");
    let err = classify(f.op, f.exit, &f.lines);
    assert!(err.retryable);
    assert_eq!(err.retry_after_ms, Some(7000));
    for name in [
        "DOCKER_REGISTRY_5XX__503",
        "DOCKER_PUSH_NETWORK__connection_refused",
    ] {
        let f = get(&all, name);
        assert!(classify(f.op, f.exit, &f.lines).retryable, "{name}");
    }
    for name in ["DOCKER_PUSH_DENIED__403", "DOCKER_REGISTRY_NO_AUTH__401"] {
        let f = get(&all, name);
        assert!(!classify(f.op, f.exit, &f.lines).retryable, "{name}");
    }
}
