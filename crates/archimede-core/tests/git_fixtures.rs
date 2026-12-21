//! Il parser degli errori git sui log reali di `tests/fixtures/git/` (§14).
//!
//! Ogni file si chiama `<CODICE>__<variante>.txt` e contiene un'intestazione (`# op:`,
//! `# exit:`) seguita dall'output reale di git (con `LC_ALL=C`). Le fixture si rigenerano
//! con `tests/fixtures/git/genera.sh`.

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use archimede_core::errors::git::{GitOp, classify};
use archimede_core::errors::{ErrorCategory, TAXONOMY};

struct Fixture {
    name: String,
    expected: String,
    op: GitOp,
    exit: Option<i32>,
    lines: Vec<String>,
}

fn fixtures() -> Vec<Fixture> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/git");
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("cartella delle fixture") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("txt") {
            continue;
        }
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let expected = name.split("__").next().unwrap().to_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        let mut op = GitOp::Other;
        let mut exit = None;
        let mut lines = Vec::new();
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("# op: ") {
                op = match v.trim() {
                    "fetch" => GitOp::Fetch,
                    "pull" => GitOp::Pull,
                    "switch" => GitOp::Switch,
                    "stash" => GitOp::Stash,
                    "stash_pop" => GitOp::StashPop,
                    "push" => GitOp::Push,
                    "commit" => GitOp::Commit,
                    _ => GitOp::Other,
                };
            } else if let Some(v) = line.strip_prefix("# exit: ") {
                exit = v.trim().parse().ok();
            } else if !line.starts_with("# ") {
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

#[test]
fn every_fixture_is_classified_with_its_code() {
    let all = fixtures();
    assert!(all.len() >= 15, "fixture mancanti: {}", all.len());
    for f in &all {
        let err = classify(f.op, f.exit, &f.lines);
        assert_eq!(err.code, f.expected, "fixture {}", f.name);
        assert_eq!(err.exit_code, f.exit, "fixture {}", f.name);
        assert!(
            err.detail.is_some() || f.lines.iter().all(|l| l.trim().is_empty()),
            "fixture {} senza dettaglio",
            f.name
        );
    }
}

#[test]
fn every_git_code_has_a_real_fixture() {
    let all = fixtures();
    let missing: Vec<&str> = TAXONOMY
        .iter()
        .filter(|s| s.category == ErrorCategory::Git)
        .map(|s| s.code)
        .filter(|code| !all.iter().any(|f| f.expected == *code))
        .collect();
    assert!(missing.is_empty(), "codici git senza fixture: {missing:?}");
}

#[test]
fn files_and_details_are_extracted() {
    let all = fixtures();
    let find = |name: &str| all.iter().find(|f| f.name == name).unwrap();

    let f = find("GIT_CHECKOUT_CONFLICT__tracked");
    let err = classify(f.op, f.exit, &f.lines);
    assert_eq!(err.files, vec!["a.txt"]);

    let f = find("GIT_STASH_CONFLICT__pop_conflict");
    let err = classify(f.op, f.exit, &f.lines);
    assert_eq!(err.files, vec!["a.txt"]);

    let f = find("GIT_NOT_FAST_FORWARD__pull");
    let err = classify(f.op, f.exit, &f.lines);
    assert_eq!(
        err.detail.as_deref(),
        Some("Not possible to fast-forward, aborting.")
    );

    let f = find("GIT_NETWORK__dns");
    let err = classify(f.op, f.exit, &f.lines);
    assert!(err.retryable);
}
