//! Test d'integrazione della discovery su repository git reali (temporanei).

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use archimede_core::discovery::grouping::build_tree;
use archimede_core::discovery::pathkey::path_key;
use archimede_core::discovery::scan::scan_root;
use archimede_core::model::*;
use common::{commit_file, git, init_repo, write};

fn root(path: &Path) -> WorkspaceRoot {
    WorkspaceRoot {
        id: 1,
        path: path.display().to_string(),
        options: ScanOptions::default(),
    }
}

fn scan_tree(path: &Path) -> WorkspaceTree {
    let root = root(path);
    let scan = scan_root(&root, &[]);
    build_tree(
        &[root],
        &BTreeMap::from([(1, scan)]),
        &OverrideSet::default(),
        1,
    )
    .tree
}

fn key(path: &Path) -> String {
    path_key(path)
}

#[test]
fn multi_repo_single_repo_and_monorepo() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    // Progetto multi-repo (R1).
    init_repo(&base.join("shop/api"));
    init_repo(&base.join("shop/web"));
    init_repo(&base.join("shop/worker"));
    // Repository singolo direttamente nella radice (R2).
    init_repo(&base.join("blog"));
    // Monorepo con più Dockerfile (R3).
    let mono = base.join("platform/mono");
    init_repo(&mono);
    commit_file(&mono, "services/api/Dockerfile", "FROM scratch\n", "api");
    commit_file(
        &mono,
        "services/web/Dockerfile.prod",
        "FROM scratch\n",
        "web",
    );
    commit_file(&mono, "tools/cli.Dockerfile", "FROM scratch\n", "cli");
    write(&mono.join("node_modules/pkg/Dockerfile"), "FROM scratch\n");
    // Rumore: repository dentro node_modules, cartella senza repository.
    init_repo(&base.join("node_modules/dep"));
    write(&base.join("notes/todo.txt"), "x");

    let tree = scan_tree(base);
    let shape: Vec<(String, ProjectOrigin, usize)> = tree
        .projects
        .iter()
        .map(|p| (p.name.clone(), p.origin, p.services.len()))
        .collect();
    assert_eq!(
        shape,
        vec![
            ("blog".into(), ProjectOrigin::AutoSingle, 1),
            ("mono".into(), ProjectOrigin::AutoSingle, 1),
            ("shop".into(), ProjectOrigin::AutoFolder, 3),
        ]
    );

    let (_, mono_svc) = tree.service(&key(&mono)).unwrap();
    let files: Vec<&str> = mono_svc
        .docker_targets
        .iter()
        .map(|t| t.dockerfile.as_str())
        .collect();
    assert_eq!(
        files,
        [
            "services/api/Dockerfile",
            "services/web/Dockerfile.prod",
            "tools/cli.Dockerfile"
        ]
    );

    let (_, api) = tree.service(&key(&base.join("shop/api"))).unwrap();
    let git = api.git.as_ref().unwrap();
    assert_eq!(git.branch.as_deref(), Some("main"));
    assert_eq!(git.head.as_ref().map(String::len), Some(40));
    assert!(!git.dirty && !git.detached && !git.unborn);
    assert_eq!(git.upstream, None);
    assert_eq!(api.health.state, Health::Idle);
    assert_eq!(
        tree.project(&key(&base.join("shop"))).unwrap().health.state,
        Health::Idle
    );
}

#[test]
fn compose_in_project_folder_names_services_and_adds_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let shop = base.join("shop");
    init_repo(&shop.join("repos/catalog"));
    init_repo(&shop.join("repos/front"));
    commit_file(
        &shop.join("repos/front"),
        "docker/Dockerfile",
        "FROM scratch\n",
        "df",
    );
    write(
        &shop.join("docker-compose.yml"),
        "services:\n  catalog-api:\n    build: ./repos/catalog\n    image: acme/catalog\n  storefront:\n    build:\n      context: ./repos/front\n      dockerfile: docker/Dockerfile\n  db:\n    image: postgres\n",
    );
    write(
        &shop.join("archimede.toml"),
        "[project]\nname = \"Negozio\"\nregistry = \"ghcr.io/acme\"\n",
    );

    let tree = scan_tree(base);
    assert_eq!(tree.projects.len(), 1);
    let project = &tree.projects[0];
    assert_eq!(
        (
            project.name.as_str(),
            project.origin,
            project.registry.as_deref()
        ),
        ("Negozio", ProjectOrigin::AutoCompose, Some("ghcr.io/acme"))
    );
    let names: Vec<&str> = project.services.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["catalog-api", "storefront"]);
    let front = &project.services[1];
    assert_eq!(
        front.docker_targets.len(),
        1,
        "il Dockerfile e il servizio compose coincidono"
    );
    assert!(matches!(
        front.docker_targets[0].source,
        DockerTargetSource::Compose { .. }
    ));
}

#[test]
fn worktree_with_git_file_is_a_service() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let main = base.join("app/main");
    init_repo(&main);
    init_repo(&base.join("app/other"));
    git(
        &main,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "feature/x",
            "../feature-x",
        ],
    );
    assert!(base.join("app/feature-x/.git").is_file());

    let tree = scan_tree(base);
    let app = tree.project(&key(&base.join("app"))).unwrap();
    assert_eq!(app.services.len(), 3);
    let (_, wt) = tree.service(&key(&base.join("app/feature-x"))).unwrap();
    let git = wt.git.as_ref().unwrap();
    assert_eq!(git.branch.as_deref(), Some("feature/x"));
    assert!(git.linked_worktree);
    let (_, m) = tree.service(&key(&main)).unwrap();
    assert!(!m.git.as_ref().unwrap().linked_worktree);
    // Branch diversi nello stesso progetto → avviso a livello di progetto.
    assert!(
        app.health
            .reasons
            .iter()
            .any(|r| matches!(r, HealthReason::BranchMismatch { .. }))
    );
}

#[test]
fn ahead_behind_without_fetch_dirty_and_github_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let remote = base.join("remote.git");
    std::fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "--bare", "--quiet"]);

    let seed = base.join("seed");
    init_repo(&seed);
    git(
        &seed,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&seed, &["push", "--quiet", "-u", "origin", "main"]);

    let ws = base.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    git(&ws, &["clone", "--quiet", remote.to_str().unwrap(), "svc"]);
    let svc = ws.join("svc");

    // Due commit dal seed sul remote, recuperati con un fetch fatto *dal test*.
    commit_file(&seed, "a.txt", "a", "remoto 1");
    commit_file(&seed, "b.txt", "b", "remoto 2");
    git(&seed, &["push", "--quiet"]);
    git(&svc, &["fetch", "--quiet"]);
    // Un commit locale non pubblicato.
    commit_file(&svc, "c.txt", "c", "locale");
    // Modifica non committata su un file tracciato.
    write(&svc.join("README.md"), "modificato\n");
    // Remote GitHub (non contattato: la lettura non usa la rete).
    git(
        &svc,
        &[
            "remote",
            "set-url",
            "origin",
            "https://user:ghp_secret@github.com/acme/svc.git",
        ],
    );

    let tree = scan_tree(&ws);
    let (_, service) = tree.service(&key(&svc)).unwrap();
    let status = service.git.as_ref().unwrap();
    assert_eq!(status.upstream.as_deref(), Some("origin/main"));
    assert_eq!((status.ahead, status.behind), (Some(1), Some(2)));
    assert!(status.dirty);
    assert_eq!(
        status.remote_url.as_deref(),
        Some("https://github.com/acme/svc.git")
    );
    let github = status.github.as_ref().unwrap();
    assert_eq!(
        (github.owner.as_str(), github.repo.as_str()),
        ("acme", "svc")
    );
    assert_eq!(
        github.branch_url.as_deref(),
        Some("https://github.com/acme/svc/tree/main")
    );
    assert_eq!(service.health.state, Health::Warning);
    assert_eq!(
        service.health.reasons,
        vec![HealthReason::Dirty, HealthReason::Behind { commits: 2 }]
    );
}

#[test]
fn untracked_files_do_not_make_a_repo_dirty_and_detached_head_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("r");
    init_repo(&repo);
    commit_file(&repo, "x.txt", "x", "secondo");
    write(&repo.join("nuovo.txt"), "non tracciato");
    git(&repo, &["checkout", "--quiet", "--detach", "HEAD~1"]);

    let tree = scan_tree(tmp.path());
    let (_, service) = tree.service(&key(&repo)).unwrap();
    let status = service.git.as_ref().unwrap();
    assert!(!status.dirty);
    assert!(status.detached);
    assert_eq!(status.branch, None);
    assert_eq!(service.health.state, Health::Idle);
}

#[test]
fn broken_repository_is_a_warning_not_a_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("broken");
    std::fs::create_dir_all(&repo).unwrap();
    write(&repo.join(".git"), "gitdir: ./does-not-exist\n");
    init_repo(&tmp.path().join("ok"));

    let tree = scan_tree(tmp.path());
    assert_eq!(tree.services().count(), 2);
    let (_, broken) = tree.service(&key(&repo)).unwrap();
    assert!(broken.git.is_none());
    assert!(broken.git_error.is_some());
    assert_eq!(broken.health.state, Health::Warning);
}

#[test]
fn ignored_files_are_recognized_without_reading_the_status() {
    use archimede_core::adapters::git::all_ignored;

    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("con spazi/app");
    init_repo(&repo);
    // Tracciato prima dell'ignore: un pattern non lo rende ignorato.
    commit_file(&repo, "build.log", "x", "log tracciato");
    commit_file(&repo, ".gitignore", "dist/\n*.log\n.venv\n", "ignora");
    write(&repo.join("dist/assets/app.js"), "x");
    write(&repo.join("debug.log"), "x");
    write(&repo.join(".venv/lib/site.py"), "x");
    write(&repo.join("src/main.rs"), "fn main() {}");

    let ignored = [
        repo.join("dist/assets/app.js"),
        repo.join("dist"),
        repo.join("debug.log"),
        repo.join(".venv/lib/site.py"),
    ];
    assert!(all_ignored(&repo, &ignored));
    for path in ["src/main.rs", "build.log", "README.md", ".gitignore", "src"] {
        assert!(
            !all_ignored(&repo, &[repo.join(path)]),
            "{path} non è ignorato"
        );
    }
    // Basta un file non ignorato nel lotto.
    assert!(!all_ignored(
        &repo,
        &[ignored[0].clone(), repo.join("src/main.rs")]
    ));
    // Nel dubbio si rilegge.
    assert!(!all_ignored(&repo, &[]));
    assert!(!all_ignored(&repo, &[tmp.path().join("altrove.txt")]));
    assert!(!all_ignored(
        &tmp.path().join("non-un-repo"),
        &[repo.join("debug.log")]
    ));
}
