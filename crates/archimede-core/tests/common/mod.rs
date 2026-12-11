//! Utilità per i test d'integrazione: repository git temporanei creati con la CLI `git`
//! (programma + argomenti, mai stringhe di shell), isolati dalla configurazione
//! dell'utente.

#![allow(dead_code, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// File di configurazione git globale vuoto, per non dipendere da quella dell'utente.
fn empty_global_config() -> &'static Path {
    static CONFIG: OnceLock<PathBuf> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let path =
            std::env::temp_dir().join(format!("archimede-test-gitconfig-{}", std::process::id()));
        std::fs::write(&path, "").unwrap();
        path
    })
}

/// Esegue `git` in `dir` e restituisce lo stdout.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Archimede Test",
            "-c",
            "user.email=test@archimede.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "core.autocrlf=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", empty_global_config())
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git non disponibile");
    assert!(
        output.status.success(),
        "git {args:?} in {} fallito: {}",
        dir.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Crea un repository con un primo commit.
pub fn init_repo(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    git(path, &["init", "--quiet"]);
    commit_file(path, "README.md", "# repo\n", "primo commit");
}

/// Scrive un file e lo committa.
pub fn commit_file(repo: &Path, file: &str, content: &str, message: &str) {
    let full = repo.join(file);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&full, content).unwrap();
    git(repo, &["add", "--", file]);
    git(repo, &["commit", "--quiet", "-m", message]);
}

/// Scrive un file senza committarlo.
pub fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, content).unwrap();
}

/// Copia ricorsiva di una cartella.
pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Crea `count` repository (in progetti da `per_project`) copiando un repository modello.
/// Restituisce la radice.
pub fn many_repos(base: &Path, count: usize, per_project: usize) -> PathBuf {
    let template = base.join("_template");
    init_repo(&template);
    commit_file(&template, "Dockerfile", "FROM scratch\n", "dockerfile");
    commit_file(&template, "src/main.rs", "fn main() {}\n", "codice");
    let root = base.join("workspace");
    for i in 0..count {
        let dir = root
            .join(format!("project-{:03}", i / per_project))
            .join(format!("svc-{i:03}"));
        copy_dir(&template, &dir);
    }
    root
}
