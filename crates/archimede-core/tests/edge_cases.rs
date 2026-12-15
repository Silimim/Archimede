//! Casi limite della discovery e delle azioni git (Fase 7): percorsi lunghi e con spazi,
//! fine riga CRLF, repository enormi, submodule. I worktree collegati sono coperti in
//! `discovery.rs` (`worktree_with_git_file_is_a_service`) e in `engine.rs`
//! (`branch_active_in_another_worktree_has_its_own_error`).

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use archimede_core::adapters::git::{self, AHEAD_BEHIND_LIMIT};
use archimede_core::discovery::grouping::build_tree;
use archimede_core::discovery::pathkey::path_key;
use archimede_core::discovery::scan::scan_root;
use archimede_core::model::*;
use common::{commit_file, git, init_repo, write};

fn scan(path: &Path, options: ScanOptions) -> WorkspaceTree {
    let root = WorkspaceRoot {
        id: 1,
        path: path.display().to_string(),
        options,
    };
    let scan = scan_root(&root, &[]);
    build_tree(
        &[root],
        &BTreeMap::from([(1, scan)]),
        &OverrideSet::default(),
        1,
    )
    .tree
}

fn service<'a>(tree: &'a WorkspaceTree, path: &Path) -> &'a ServiceNode {
    tree.service(&path_key(path))
        .unwrap_or_else(|| panic!("servizio {} non trovato", path.display()))
        .1
}

// --- Percorsi lunghi e con spazi -----------------------------------------------------------

/// Cartella con spazi e accenti, oltre i 260 caratteri di MAX_PATH su Windows.
fn long_dir(base: &Path) -> PathBuf {
    let mut dir = base.join("cartella con spazi");
    while dir.as_os_str().len() < 300 {
        dir = dir.join("sotto cartella è lunga");
    }
    dir
}

#[test]
fn long_paths_with_spaces_are_scanned() {
    let tmp = tempfile::tempdir().unwrap();
    // Il repository nasce in un percorso corto (la CLI git senza core.longpaths non
    // scrive oltre MAX_PATH) e poi si sposta: std, gix e la scansione devono reggerlo.
    let short = tmp.path().join("r");
    init_repo(&short);
    commit_file(&short, "src/main file.rs", "fn main() {}\n", "con spazi");
    let parent = long_dir(tmp.path());
    std::fs::create_dir_all(&parent).unwrap();
    let repo = parent.join("servizio api");
    std::fs::rename(&short, &repo).unwrap();
    assert!(repo.as_os_str().len() > 260, "{}", repo.display());

    let tree = scan(
        tmp.path(),
        ScanOptions {
            max_depth: 64,
            ..ScanOptions::default()
        },
    );
    let svc = service(&tree, &repo);
    let status = svc
        .git
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", svc.git_error));
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert!(!status.dirty);
    assert_eq!(svc.name, "servizio api");

    // Lo stato si rilegge anche dopo una modifica.
    write(
        &repo.join("src/main file.rs"),
        "fn main() { println!(); }\n",
    );
    let read = git::read_status(&repo).unwrap();
    assert!(read.status.dirty);
    // Senza .gitignore anche target/ cambia lo stato.
    assert!(!git::all_ignored(&repo, &[repo.join("target/x")]));
}

#[tokio::test]
async fn git_cli_runs_in_long_paths_with_spaces() {
    use archimede_core::adapters::git::cli::GitCli;
    use archimede_core::process::{NullSink, run};

    let tmp = tempfile::tempdir().unwrap();
    let short = tmp.path().join("r");
    init_repo(&short);
    let parent = long_dir(tmp.path());
    std::fs::create_dir_all(&parent).unwrap();
    let repo = parent.join("servizio web");
    std::fs::rename(&short, &repo).unwrap();

    let Ok(cli) = GitCli::detect().await else {
        eprintln!("git non disponibile: test saltato");
        return;
    };
    let spec = cli
        .command(
            &repo,
            ["status", "--porcelain=v1", "-b"],
            Duration::from_secs(30),
        )
        .capture_stdout();
    match run(&spec, Arc::new(NullSink), &Default::default()).await {
        Ok(out) => {
            // Linux/macOS, o Windows con i percorsi lunghi abilitati.
            assert!(out.success(), "{:?}", out.tail);
            assert!(
                out.stdout.iter().any(|l| l.starts_with("## main")),
                "{:?}",
                out.stdout
            );
        }
        // Windows senza LongPathsEnabled: nessun processo può lavorare in quella
        // cartella; l'errore viene riconosciuto e diventa ENV_PATH_TOO_LONG.
        Err(error) => {
            assert!(
                cfg!(windows) && archimede_core::process::cwd_too_long(&error, &spec),
                "{error}"
            );
        }
    }
}

// --- Fine riga CRLF ------------------------------------------------------------------------

#[test]
fn crlf_checkouts_are_clean_and_config_files_parse() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("shop");
    init_repo(&repo);
    // Normalizzazione come in molti repository Windows: in indice LF, nel worktree CRLF.
    git(&repo, &["config", "core.autocrlf", "true"]);
    commit_file(
        &repo,
        "compose.yaml",
        "services:\r\n  api:\r\n    build: ./api\r\n  web:\r\n    image: nginx\r\n",
        "compose con CRLF",
    );
    commit_file(
        &repo,
        "api/Dockerfile",
        "FROM alpine\r\nCMD [\"true\"]\r\n",
        "dockerfile",
    );
    commit_file(
        &repo,
        "archimede.toml",
        "[project]\r\nname = \"Negozio\"\r\n",
        "config con CRLF",
    );
    // Riscrive il worktree con CRLF dall'indice (LF): nessuna modifica reale.
    std::fs::remove_file(repo.join("compose.yaml")).unwrap();
    git(&repo, &["checkout", "--", "compose.yaml"]);
    assert!(
        std::fs::read(repo.join("compose.yaml"))
            .unwrap()
            .windows(2)
            .any(|w| w == b"\r\n")
    );

    let tree = scan(tmp.path(), ScanOptions::default());
    let svc = service(&tree, &repo);
    let status = svc.git.as_ref().unwrap();
    assert!(!status.dirty, "solo fine riga diversi: non è una modifica");
    assert!(
        !svc.health
            .reasons
            .iter()
            .any(|r| matches!(r, HealthReason::ConfigInvalid { .. })),
        "{:?}",
        svc.health.reasons
    );
    let project = tree
        .projects
        .iter()
        .find(|p| p.services.iter().any(|s| s.id == svc.id))
        .unwrap();
    assert_eq!(project.name, "Negozio");
    assert!(
        !svc.docker_targets.is_empty(),
        "Dockerfile con CRLF non riconosciuto"
    );
}

// --- Repository enormi ---------------------------------------------------------------------

#[test]
fn huge_repositories_stay_fast_and_bounded() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("monolite");
    init_repo(&repo);
    let t0 = Instant::now();
    // 3000 file tracciati in 30 cartelle.
    for d in 0..30 {
        let dir = repo.join(format!("pkg{d:02}"));
        std::fs::create_dir_all(&dir).unwrap();
        for f in 0..100 {
            std::fs::write(dir.join(format!("f{f:03}.txt")), format!("{d}-{f}\n")).unwrap();
        }
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "--quiet", "-m", "3000 file"]);
    // 6000 file in node_modules e target: mai visitati dalla scansione.
    for heavy in ["node_modules", "target"] {
        for d in 0..10 {
            let dir = repo.join(heavy).join(format!("p{d}"));
            std::fs::create_dir_all(&dir).unwrap();
            for f in 0..300 {
                std::fs::write(dir.join(format!("{f}.js")), "x").unwrap();
            }
        }
    }
    write(&repo.join(".gitignore"), "node_modules/\ntarget/\n");
    git(&repo, &["add", ".gitignore"]);
    git(&repo, &["commit", "--quiet", "-m", "ignore"]);

    // Storia divergente oltre il limite di ahead/behind, generata con fast-import.
    let upstream_commits = AHEAD_BEHIND_LIMIT + 500;
    let mut stream = String::new();
    for i in 0..upstream_commits {
        stream.push_str(&format!(
            "commit refs/remotes/origin/main\nmark :{n}\ncommitter T <t@t> {ts} +0000\ndata 1\nx\n{from}M 644 inline up.txt\ndata {len}\n{i}\n\n",
            n = i + 1,
            ts = 1_700_000_000 + i,
            from = if i == 0 { String::new() } else { format!("from :{}\n", i) },
            len = i.to_string().len() + 1,
        ));
    }
    let mut child = std::process::Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(&repo)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), stream.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://example.invalid/monolite.git",
        ],
    );
    git(&repo, &["branch", "--set-upstream-to=origin/main", "main"]);
    eprintln!("preparazione in {:?}", t0.elapsed());

    let started = Instant::now();
    let tree = scan(tmp.path(), ScanOptions::default());
    let elapsed = started.elapsed();
    let svc = service(&tree, &repo);
    let status = svc
        .git
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", svc.git_error));
    assert!(!status.dirty);
    assert_eq!(status.upstream.as_deref(), Some("origin/main"));
    // Conteggi limitati: con storie molto divergenti ci si ferma ad AHEAD_BEHIND_LIMIT.
    let behind = status.behind.unwrap_or_default() as usize;
    assert!(
        behind > 0 && behind <= AHEAD_BEHIND_LIMIT,
        "behind {behind}"
    );
    // Limite largo (build di debug, CI lente): serve a cogliere una visita di node_modules
    // o un conteggio senza limite, che costerebbero ordini di grandezza in più.
    assert!(
        elapsed < Duration::from_secs(60),
        "scansione in {elapsed:?}"
    );
    eprintln!("repository enorme: scansione in {elapsed:?}, behind {behind}");
}

// --- Submodule -----------------------------------------------------------------------------

#[test]
fn submodules_belong_to_their_parent_unless_nested_repos_is_on() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path().join("sorgenti/libreria");
    init_repo(&lib);
    let app = tmp.path().join("ws/app");
    init_repo(&app);
    git(
        &app,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--quiet",
            lib.to_str().unwrap(),
            "libs/lib",
        ],
    );
    git(&app, &["commit", "--quiet", "-m", "submodule"]);
    let sub = app.join("libs/lib");
    assert!(sub.join(".git").is_file());

    // Default: il submodule fa parte del repository che lo contiene.
    let ws = tmp.path().join("ws");
    let tree = scan(&ws, ScanOptions::default());
    assert!(tree.service(&path_key(&sub)).is_none());
    let parent = service(&tree, &app);
    let status = parent
        .git
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", parent.git_error));
    assert!(!status.dirty, "{status:?}");

    // Un nuovo commit nel submodule rende "modificato" il repository che lo contiene.
    commit_file(&sub, "nuovo.txt", "x\n", "avanti");
    let tree = scan(&ws, ScanOptions::default());
    assert!(service(&tree, &app).git.as_ref().unwrap().dirty);

    // Con "rileva repository annidati" il submodule è un servizio a sé, con la cartella git
    // dentro quella del repository principale.
    let tree = scan(
        &ws,
        ScanOptions {
            nested_repos: true,
            ..ScanOptions::default()
        },
    );
    let svc = service(&tree, &sub);
    let status = svc
        .git
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", svc.git_error));
    assert!(status.head.is_some());
    let read = git::read_status(&sub).unwrap();
    assert!(
        path_key(&read.dirs.git_dir).contains("/.git/modules/"),
        "{:?}",
        read.dirs
    );
}
