//! Test d'integrazione del gestore del workspace: radici, override persistiti, cache,
//! riavvii, orfani e watcher.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use archimede_core::Database;
use archimede_core::discovery::Workspace;
use archimede_core::discovery::pathkey::path_key;
use archimede_core::model::*;
use common::{commit_file, init_repo, write};

fn open(db_path: &Path) -> (Workspace, Receiver<WorkspaceEvent>) {
    let db = Arc::new(Mutex::new(Database::open(db_path).unwrap()));
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let sink = Arc::new(move |event| {
        let _ = tx.lock().unwrap().send(event);
    });
    (Workspace::open(db, sink).unwrap(), rx)
}

fn key(path: &Path) -> String {
    path_key(path)
}

fn shape(tree: &WorkspaceTree) -> Vec<(String, Vec<String>)> {
    tree.projects
        .iter()
        .map(|p| {
            (
                p.name.clone(),
                p.services.iter().map(|s| s.name.clone()).collect(),
            )
        })
        .collect()
}

fn layout(base: &Path) -> PathBuf {
    let ws = base.join("ws");
    for repo in ["shop/api", "shop/web", "shop/worker", "blog", "docs"] {
        init_repo(&ws.join(repo));
    }
    ws
}

#[test]
fn roots_are_validated() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = layout(tmp.path());
    let (workspace, _rx) = open(&tmp.path().join("db.sqlite"));

    let code = |r: archimede_core::Result<WorkspaceTree>| r.unwrap_err().code();
    assert_eq!(
        code(workspace.add_root("relativo/percorso", None)),
        "WORKSPACE_ROOT_INVALID"
    );
    assert_eq!(
        code(workspace.add_root(tmp.path().join("manca").to_str().unwrap(), None)),
        "WORKSPACE_ROOT_INVALID"
    );
    let bad = ScanOptions {
        exclude_patterns: vec!["[".into()],
        ..ScanOptions::default()
    };
    assert_eq!(
        code(workspace.add_root(ws.to_str().unwrap(), Some(bad))),
        "SCAN_PATTERN_INVALID"
    );

    let tree = workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    assert_eq!(tree.roots.len(), 1);
    assert_eq!(tree.roots[0].repo_count, 5);
    assert_eq!(
        code(workspace.add_root(ws.to_str().unwrap(), None)),
        "WORKSPACE_ROOT_DUPLICATE"
    );
    assert_eq!(
        code(workspace.add_root(ws.join("shop").to_str().unwrap(), None)),
        "WORKSPACE_ROOT_OVERLAP"
    );

    // Opzioni: con profondità 1 i repo di shop/ non sono raggiunti.
    let id = tree.roots[0].root.id;
    let shallow = ScanOptions {
        max_depth: 1,
        ..ScanOptions::default()
    };
    let tree = workspace.update_root(id, shallow).unwrap();
    assert_eq!(tree.roots[0].repo_count, 2);

    let tree = workspace.remove_root(id).unwrap();
    assert!(tree.roots.is_empty() && tree.projects.is_empty());
}

#[test]
fn overrides_survive_rescans_and_restarts() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = layout(tmp.path());
    let db_path = tmp.path().join("db.sqlite");

    let expected;
    {
        let (workspace, _rx) = open(&db_path);
        workspace.add_root(ws.to_str().unwrap(), None).unwrap();
        let shop = key(&ws.join("shop"));
        let apply = |a| workspace.apply_override(a).unwrap();

        apply(OverrideAction::RenameProject {
            project_id: shop.clone(),
            name: Some("Negozio".into()),
        });
        apply(OverrideAction::MergeProjects {
            source_id: key(&ws.join("docs")),
            target_id: key(&ws.join("blog")),
        });
        let split = apply(OverrideAction::SplitProject {
            project_id: shop.clone(),
            service_ids: vec![key(&ws.join("shop/worker"))],
            name: "Background".into(),
        });
        let manual = split.created_id.unwrap();
        let group = apply(OverrideAction::CreateGroup {
            name: "Clienti".into(),
            color: Some("#3366AA".into()),
        })
        .created_id
        .unwrap();
        apply(OverrideAction::SetProjectGroup {
            project_id: manual.clone(),
            group_id: Some(group.clone()),
        });
        apply(OverrideAction::RenameService {
            service_id: key(&ws.join("shop/web")),
            name: Some("frontend".into()),
        });
        let tree = workspace.rescan();
        expected = shape(&tree);
        assert_eq!(
            expected,
            vec![
                ("Background".into(), vec!["worker".into()]),
                ("blog".into(), vec!["blog".into(), "docs".into()]),
                ("Negozio".into(), vec!["api".into(), "frontend".into()]),
            ]
        );
        assert_eq!(tree.groups[0].project_ids, vec![manual]);
        assert_eq!(tree.groups[0].color.as_deref(), Some("#3366aa"));
        assert_eq!(tree.orphan_overrides, 0);
    }

    // Riavvio: l'albero arriva subito dalla cache, con gli override applicati.
    let (workspace, _rx) = open(&db_path);
    let cached = workspace.tree();
    assert!(cached.from_cache);
    assert_eq!(shape(&cached), expected);
    assert!(cached.scanned_at_ms.is_some());

    // E dopo una nuova scansione completa non cambia.
    let fresh = workspace.rescan();
    assert!(!fresh.from_cache);
    assert_eq!(shape(&fresh), expected);
    assert_eq!(fresh.groups.len(), 1);
}

#[test]
fn orphans_are_reported_never_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = layout(tmp.path());
    let (workspace, _rx) = open(&tmp.path().join("db.sqlite"));
    workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    let blog = key(&ws.join("blog"));
    workspace
        .apply_override(OverrideAction::RenameService {
            service_id: blog.clone(),
            name: Some("Diario".into()),
        })
        .unwrap();
    workspace
        .apply_override(OverrideAction::ExcludePath {
            path: ws.join("docs").display().to_string(),
        })
        .unwrap();

    std::fs::remove_dir_all(ws.join("blog")).unwrap();
    std::fs::remove_dir_all(ws.join("docs")).unwrap();
    let tree = workspace.rescan();
    assert_eq!(
        tree.orphan_overrides, 2,
        "servizio sparito + esclusione di una cartella sparita"
    );
    let view = workspace.overrides();
    assert_eq!(view.services.len(), 1);
    assert_eq!(view.services[0].orphan, Some(OrphanReason::PathMissing));
    assert_eq!(view.exclusions[0].orphan, Some(OrphanReason::PathMissing));

    // Se il repository ricompare, l'override torna attivo.
    init_repo(&ws.join("blog"));
    let tree = workspace.rescan();
    assert_eq!(tree.orphan_overrides, 1, "resta solo l'esclusione di docs");
    assert_eq!(tree.service(&blog).unwrap().1.name, "Diario");

    // Pulizia esplicita.
    workspace
        .remove_override(OverrideTarget::Service {
            repo_key: blog.clone(),
        })
        .unwrap();
    assert_eq!(workspace.tree().service(&blog).unwrap().1.name, "blog");
}

#[test]
fn exclusions_and_invalid_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = layout(tmp.path());
    let (workspace, _rx) = open(&tmp.path().join("db.sqlite"));
    workspace.add_root(ws.to_str().unwrap(), None).unwrap();

    let excluded = ws.join("shop").display().to_string();
    let tree = workspace
        .apply_override(OverrideAction::ExcludePath {
            path: excluded.clone(),
        })
        .unwrap()
        .tree;
    assert_eq!(tree.services().count(), 2);
    assert_eq!(workspace.rescan().services().count(), 2);
    let tree = workspace
        .apply_override(OverrideAction::IncludePath { path: excluded })
        .unwrap()
        .tree;
    assert_eq!(tree.services().count(), 5);

    let err = |a| workspace.apply_override(a).unwrap_err().code();
    assert_eq!(
        err(OverrideAction::ExcludePath {
            path: tmp.path().join("fuori").display().to_string()
        }),
        "OVERRIDE_INVALID"
    );
    assert_eq!(
        err(OverrideAction::RenameProject {
            project_id: "c:/nessuno".into(),
            name: Some("x".into())
        }),
        "NODE_NOT_FOUND"
    );
    assert_eq!(
        err(OverrideAction::RenameProject {
            project_id: key(&ws.join("shop")),
            name: Some("   ".into())
        }),
        "OVERRIDE_INVALID"
    );
    let blog = key(&ws.join("blog"));
    assert_eq!(
        err(OverrideAction::MergeProjects {
            source_id: blog.clone(),
            target_id: blog
        }),
        "OVERRIDE_INVALID"
    );
    assert_eq!(
        err(OverrideAction::SetProjectAppearance {
            project_id: key(&ws.join("shop")),
            color: Some("rosso".into()),
            icon: None
        }),
        "OVERRIDE_INVALID"
    );
}

#[test]
fn moving_a_service_back_removes_the_override() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = layout(tmp.path());
    let (workspace, _rx) = open(&tmp.path().join("db.sqlite"));
    workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    let api = key(&ws.join("shop/api"));
    let tree = workspace
        .apply_override(OverrideAction::MoveService {
            service_id: api.clone(),
            target_project_id: Some(key(&ws.join("blog"))),
        })
        .unwrap()
        .tree;
    let (project, service) = tree.service(&api).unwrap();
    assert_eq!(project.id, key(&ws.join("blog")));
    assert!(service.relocated);

    workspace
        .apply_override(OverrideAction::MoveService {
            service_id: api.clone(),
            target_project_id: Some(key(&ws.join("shop"))),
        })
        .unwrap();
    assert!(workspace.overrides().services.is_empty());
    assert_eq!(
        workspace.tree().service(&api).unwrap().0.id,
        key(&ws.join("shop"))
    );
}

fn drain(rx: &Receiver<WorkspaceEvent>) {
    while rx.try_recv().is_ok() {}
}

fn wait_for(
    rx: &Receiver<WorkspaceEvent>,
    timeout: Duration,
    mut accept: impl FnMut(&WorkspaceEvent) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(event) if accept(&event) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

#[test]
fn incremental_updates_touch_only_changed_nodes() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = layout(tmp.path());
    let (workspace, rx) = open(&tmp.path().join("db.sqlite"));
    workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    drain(&rx);

    // Una modifica a un file tracciato → solo lo stato cambia.
    let api = ws.join("shop/api");
    write(&api.join("README.md"), "modificato\n");
    workspace.handle_changes(&BTreeSet::from([api.join("README.md")]));
    match rx.try_recv().unwrap() {
        WorkspaceEvent::NodeHealthChanged(change) => {
            assert_eq!(change.services.len(), 1);
            assert_eq!(change.services[0].id, key(&api));
            assert!(change.services[0].git.as_ref().unwrap().dirty);
            assert_eq!(change.projects.len(), 1, "solo il progetto shop");
            assert_eq!(change.projects[0].health.state, Health::Warning);
        }
        other => panic!("evento inatteso: {other:?}"),
    }

    // Nessun cambiamento visibile → nessun evento.
    workspace.handle_changes(&BTreeSet::from([api.join("README.md")]));
    assert!(rx.try_recv().is_err());

    // Un nuovo repository → cambia la struttura.
    init_repo(&ws.join("shop/admin"));
    workspace.handle_changes(&BTreeSet::from([ws.join("shop/admin")]));
    assert!(matches!(
        rx.try_recv().unwrap(),
        WorkspaceEvent::TreeChanged(_)
    ));
    assert_eq!(
        workspace
            .tree()
            .project(&key(&ws.join("shop")))
            .unwrap()
            .services
            .len(),
        4
    );

    // Un nuovo Dockerfile → nuovo target del servizio.
    commit_file(&api, "Dockerfile", "FROM scratch\n", "docker");
    workspace.handle_changes(&BTreeSet::from([api.join("Dockerfile")]));
    assert!(matches!(
        rx.try_recv().unwrap(),
        WorkspaceEvent::TreeChanged(_)
    ));
    assert_eq!(
        workspace
            .tree()
            .service(&key(&api))
            .unwrap()
            .1
            .docker_targets
            .len(),
        1
    );
}

#[test]
fn watcher_reports_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = layout(tmp.path());
    let (workspace, rx) = open(&tmp.path().join("db.sqlite"));
    workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    workspace.start_watching().unwrap();
    assert!(workspace.is_watching());
    // Lascia al backend il tempo di registrare le cartelle.
    std::thread::sleep(Duration::from_millis(300));
    drain(&rx);

    let blog = ws.join("blog");
    write(&blog.join("README.md"), "modificato dal test\n");
    let blog_key = key(&blog);
    let seen = wait_for(&rx, Duration::from_secs(15), |e| match e {
        WorkspaceEvent::NodeHealthChanged(c) => c
            .services
            .iter()
            .any(|s| s.id == blog_key && s.git.as_ref().is_some_and(|g| g.dirty)),
        WorkspaceEvent::TreeChanged(_) => false,
    });
    assert!(seen, "il watcher non ha segnalato la modifica");

    init_repo(&ws.join("nuovo"));
    let seen = wait_for(&rx, Duration::from_secs(15), |e| {
        matches!(e, WorkspaceEvent::TreeChanged(_))
    });
    assert!(seen, "il watcher non ha segnalato il nuovo repository");
    assert!(workspace.tree().service(&key(&ws.join("nuovo"))).is_some());

    workspace.stop_watching();
    assert!(!workspace.is_watching());
}

/// Cartelle pesanti (dipendenze, build, dati di un volume Docker) non rallentano l'avvio
/// del watcher e non generano lavoro: i loro eventi vengono scartati, mentre le
/// modifiche ai repository continuano ad arrivare.
#[test]
fn watcher_ignores_heavy_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = layout(tmp.path());
    let api = ws.join("shop/api");
    let heavy = [
        api.join("node_modules"),
        api.join("target/debug/deps"),
        ws.join("infra/temporal/postgresql/18/docker/base"),
    ];
    for dir in &heavy {
        for i in 0..40 {
            let sub = dir.join(format!("pkg{i}"));
            std::fs::create_dir_all(&sub).unwrap();
            for j in 0..25 {
                std::fs::write(sub.join(format!("f{j}.js")), "x").unwrap();
            }
        }
    }
    let (workspace, rx) = open(&tmp.path().join("db.sqlite"));
    workspace.add_root(ws.to_str().unwrap(), None).unwrap();

    let started = Instant::now();
    workspace.start_watching().unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "avvio lento: {:?}",
        started.elapsed()
    );
    std::thread::sleep(Duration::from_millis(300));
    drain(&rx);

    // Attività continua nelle cartelle pesanti: nessun evento.
    for round in 0..5 {
        for dir in &heavy {
            for i in 0..40 {
                let sub = dir.join(format!("pkg{i}"));
                std::fs::write(sub.join("f0.js"), format!("{round}")).unwrap();
                std::fs::write(sub.join("tmp.js"), "t").unwrap();
                std::fs::remove_file(sub.join("tmp.js")).unwrap();
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let noisy = wait_for(&rx, Duration::from_secs(2), |_| true);
    assert!(!noisy, "le cartelle pesanti hanno prodotto eventi");

    // Una modifica vera nel repository arriva comunque.
    write(&api.join("README.md"), "modificato\n");
    let api_key = key(&api);
    let seen = wait_for(&rx, Duration::from_secs(15), |e| match e {
        WorkspaceEvent::NodeHealthChanged(c) => c
            .services
            .iter()
            .any(|s| s.id == api_key && s.git.as_ref().is_some_and(|g| g.dirty)),
        WorkspaceEvent::TreeChanged(_) => false,
    });
    assert!(seen, "il watcher non ha segnalato la modifica");
    workspace.stop_watching();
}

#[test]
fn node_paths_come_from_the_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = layout(tmp.path());
    let (workspace, _rx) = open(&tmp.path().join("db.sqlite"));
    let tree = workspace.add_root(ws.to_str().unwrap(), None).unwrap();

    let shop = tree.projects.iter().find(|p| p.name == "shop").unwrap();
    let api = shop.services.iter().find(|s| s.name == "api").unwrap();
    assert_eq!(
        workspace.node_path(&api.id).unwrap(),
        PathBuf::from(&api.path)
    );
    assert_eq!(
        key(&workspace.node_path(&shop.id).unwrap()),
        key(&ws.join("shop"))
    );
    assert_eq!(
        workspace.node_path("c:/non/esiste").unwrap_err().code(),
        "NODE_NOT_FOUND"
    );

    let created = workspace
        .apply_override(OverrideAction::CreateProject {
            name: "Vuoto".into(),
        })
        .unwrap();
    let manual = created.created_id.unwrap();
    assert_eq!(
        workspace.node_path(&manual).unwrap_err().code(),
        "NODE_NO_PATH"
    );
}

#[test]
fn operations_overlay_and_node_resolution() {
    use archimede_core::engine::model::{OpenError, OpsOverlay, ServiceResolver};

    let tmp = tempfile::tempdir().unwrap();
    let ws = layout(tmp.path());
    let (workspace, rx) = open(&tmp.path().join("db.sqlite"));
    workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    let shop = key(&ws.join("shop"));
    let api = key(&ws.join("shop/api"));
    let web = key(&ws.join("shop/web"));

    // Risoluzione: progetto → i suoi servizi; servizio → sé stesso.
    let node = workspace.resolve(&shop).unwrap();
    assert_eq!(node.label, "shop");
    assert_eq!(node.services.len(), 3);
    assert!(node.services.iter().all(|s| s.project == "shop"));
    assert_eq!(workspace.resolve(&api).unwrap().services[0].id, api);
    assert_eq!(
        workspace.resolve("inesistente").unwrap_err().code(),
        "NODE_NOT_FOUND"
    );
    drain(&rx);

    let mut ops = OpsOverlay::default();
    ops.running.insert(web.clone());
    ops.errors.insert(
        api.clone(),
        vec![OpenError {
            service_id: api.clone(),
            slot: "git_pull".into(),
            job_id: "j1".into(),
            step_id: "s1".into(),
            code: "GIT_NOT_FAST_FORWARD".into(),
            message: "divergenza".into(),
            created_at: 1.0,
        }],
    );
    workspace.set_operations(ops.clone());
    let tree = workspace.tree();
    let project = tree.project(&shop).unwrap();
    assert_eq!(project.health.state, Health::Error);
    assert_eq!(project.health.open_errors, 1);
    assert_eq!(project.health.counts.running, 1);
    let (_, api_node) = tree.service(&api).unwrap();
    assert!(matches!(
        api_node.health.reasons.last(),
        Some(HealthReason::OperationFailed { code, .. }) if code == "GIT_NOT_FAST_FORWARD"
    ));
    assert_eq!(tree.service(&web).unwrap().1.health.state, Health::Running);
    // Solo un aggiornamento di salute, nessun cambio di struttura.
    let event = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(matches!(event, WorkspaceEvent::NodeHealthChanged(_)));

    // Stesso overlay: nessun evento.
    workspace.set_operations(ops);
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());

    // Errori chiusi: si torna allo stato git.
    workspace.set_operations(OpsOverlay::default());
    let tree = workspace.tree();
    assert_eq!(tree.project(&shop).unwrap().health.open_errors, 0);
    assert_ne!(tree.project(&shop).unwrap().health.state, Health::Error);

    // Rilettura dello stato git di un solo repository.
    commit_file(&ws.join("shop/api"), "x.txt", "x\n", "nuovo");
    drain(&rx);
    workspace.refresh_git(&[ws.join("shop/api").display().to_string()]);
    let head = common::git(&ws.join("shop/api"), &["rev-parse", "HEAD"]);
    let tree = workspace.tree();
    let git = tree.service(&api).unwrap().1.git.clone().unwrap();
    assert_eq!(git.head.as_deref().map(|h| head.starts_with(h)), Some(true));
}

#[test]
fn docker_config_follows_precedence_and_keeps_secrets_out_of_the_db() {
    use archimede_core::adapters::docker::settings::{MemoryStore, SecretStore, secret_key};
    use archimede_core::engine::model::{ServiceRef, ServiceResolver};
    use std::collections::BTreeMap;

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    for repo in ["shop/api", "shop/web"] {
        init_repo(&ws.join(repo));
        commit_file(&ws.join(repo), "Dockerfile", "FROM scratch\n", "docker");
    }
    write(
        &ws.join("shop/archimede.toml"),
        "[project]\nregistry = \"ghcr.io/acme\"\ntags = [\"stable\"]\n\
         secret_build_args = [\"NPM_TOKEN\"]\n[project.build_args]\nNODE_ENV = \"production\"\n",
    );
    let db_path = tmp.path().join("db.sqlite");
    let (workspace, _rx) = open(&db_path);
    let tree = workspace.add_root(ws.to_str().unwrap(), None).unwrap();
    let shop = tree.projects.iter().find(|p| p.name == "shop").unwrap();
    let secrets = MemoryStore::default();

    // archimede.toml > automatico.
    let view = workspace.docker_config(&shop.id, &secrets).unwrap();
    assert_eq!(view.targets.len(), 2);
    let api = view
        .targets
        .iter()
        .find(|t| t.service_name == "api")
        .unwrap();
    assert_eq!(api.resolved.repository, "ghcr.io/acme/api");
    assert_eq!(api.resolved.registry_source, SettingSource::Config);
    assert_eq!(api.resolved.image_source, SettingSource::Auto);
    assert!(api.tags.iter().any(|t| t == "stable"), "{:?}", api.tags);
    assert!(!api.tags.iter().any(|t| t == "latest"));
    assert!(api.tags[0].starts_with("main-") || api.tags[0].starts_with("master-"));
    assert!(view.stored_secrets.is_empty());

    // UI > archimede.toml, con un segreto nel keyring.
    let api_id = api.service_id.clone();
    let settings = DockerSettings {
        registry: Some("localhost:5000".into()),
        tag_latest: Some(true),
        build_args: vec![BuildArgSetting {
            name: "API_KEY".into(),
            value: Some("non-deve-restare".into()),
            secret: true,
        }],
        images: vec![ImageOverride {
            service_id: api_id.clone(),
            target: api.resolved.target.name.clone(),
            image: "negozio-api".into(),
        }],
        ..DockerSettings::default()
    };
    let values = BTreeMap::from([("API_KEY".to_owned(), "s3greto-123".to_owned())]);
    let view = workspace
        .set_docker_settings(&shop.id, &settings, &values, &secrets)
        .unwrap();
    let api = view
        .targets
        .iter()
        .find(|t| t.service_id == api_id)
        .unwrap();
    assert_eq!(api.resolved.repository, "localhost:5000/negozio-api");
    assert_eq!(api.resolved.registry_source, SettingSource::Ui);
    assert_eq!(api.resolved.image_source, SettingSource::Ui);
    assert!(api.tags.iter().any(|t| t == "latest"));
    assert_eq!(
        view.settings.build_args[0].value, None,
        "il valore non resta"
    );
    assert_eq!(view.stored_secrets, vec!["API_KEY".to_owned()]);
    assert_eq!(
        secrets
            .get(&secret_key(&shop.id, "API_KEY"))
            .unwrap()
            .as_deref(),
        Some("s3greto-123")
    );
    let db = std::fs::read(&db_path).unwrap();
    assert!(
        !db.windows(11).any(|w| w == b"s3greto-123"),
        "il segreto non finisce nel database"
    );

    // L'engine vede le stesse impostazioni effettive.
    let infos = workspace.docker_services(&[ServiceRef {
        id: api_id.clone(),
        name: "api".into(),
        path: ws.join("shop/api").display().to_string(),
        project: "shop".into(),
    }]);
    assert_eq!(infos.len(), 1);
    assert_eq!(infos[0].targets[0].repository, "localhost:5000/negozio-api");

    // Valori non validi rifiutati; togliere il segreto lo elimina dal keyring.
    let bad = DockerSettings {
        registry: Some("-oops".into()),
        ..DockerSettings::default()
    };
    let err = workspace
        .set_docker_settings(&shop.id, &bad, &BTreeMap::new(), &secrets)
        .unwrap_err();
    assert_eq!(err.code(), "DOCKER_SETTINGS_INVALID");
    workspace
        .set_docker_settings(
            &shop.id,
            &DockerSettings::default(),
            &BTreeMap::new(),
            &secrets,
        )
        .unwrap();
    assert_eq!(secrets.get(&secret_key(&shop.id, "API_KEY")).unwrap(), None);

    // Le impostazioni sopravvivono al riavvio.
    workspace
        .set_docker_settings(&shop.id, &settings, &BTreeMap::new(), &secrets)
        .unwrap();
    drop(workspace);
    let (workspace, _rx) = open(&db_path);
    assert_eq!(
        workspace
            .docker_settings(&shop.id)
            .unwrap()
            .registry
            .as_deref(),
        Some("localhost:5000")
    );
}
