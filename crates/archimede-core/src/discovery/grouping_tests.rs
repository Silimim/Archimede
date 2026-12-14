//! Test unitari delle regole di raggruppamento e degli override (senza filesystem).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::config::{ConfigFile, parse_config};
use super::docker::parse_compose;
use super::grouping::build_tree;
use super::pathkey::{self, path_key};
use super::scan::{FolderScan, RepoScan, RootScan};
use crate::model::*;

fn base() -> PathBuf {
    pathkey::absolute(Path::new("/w"))
}

fn p(rel: &str) -> PathBuf {
    if rel.is_empty() {
        base()
    } else {
        base().join(rel)
    }
}

fn k(rel: &str) -> String {
    path_key(&p(rel))
}

fn repo(rel: &str, branch: &str) -> RepoScan {
    RepoScan {
        path: p(rel),
        key: k(rel),
        docker_targets: Vec::new(),
        compose_files: Vec::new(),
        config: None,
        git: Some(GitStatus {
            branch: Some(branch.to_owned()),
            ..GitStatus::default()
        }),
        git_error: None,
        git_dirs: None,
    }
}

fn config(rel_dir: &str, text: &str) -> ConfigFile {
    ConfigFile {
        path: p(rel_dir).join("archimede.toml").display().to_string(),
        parsed: parse_config(text),
    }
}

fn folder(rel: &str, compose: Option<&str>, cfg: Option<&str>) -> FolderScan {
    FolderScan {
        path: p(rel),
        key: k(rel),
        compose_files: compose
            .map(|text| parse_compose(&p(rel).join("docker-compose.yml"), text).unwrap())
            .into_iter()
            .collect(),
        compose_errors: Vec::new(),
        config: cfg.map(|text| config(rel, text)),
    }
}

fn root() -> WorkspaceRoot {
    WorkspaceRoot {
        id: 1,
        path: base().display().to_string(),
        options: ScanOptions::default(),
    }
}

fn tree(repos: Vec<RepoScan>, folders: Vec<FolderScan>, overrides: &OverrideSet) -> WorkspaceTree {
    let scan = RootScan {
        root_id: 1,
        root_path: base(),
        repos,
        folders,
        warnings: Vec::new(),
    };
    build_tree(&[root()], &BTreeMap::from([(1, scan)]), overrides, 1).tree
}

fn shape(tree: &WorkspaceTree) -> Vec<(String, ProjectOrigin, Vec<String>)> {
    tree.projects
        .iter()
        .map(|p| {
            (
                p.name.clone(),
                p.origin,
                p.services.iter().map(|s| s.name.clone()).collect(),
            )
        })
        .collect()
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn r1_groups_siblings_and_r2_keeps_singles() {
    let t = tree(
        vec![
            repo("shop/api", "main"),
            repo("shop/web", "main"),
            repo("blog", "main"),
            repo("tools/cli", "main"),
        ],
        vec![],
        &OverrideSet::default(),
    );
    assert_eq!(
        shape(&t),
        vec![
            ("blog".into(), ProjectOrigin::AutoSingle, names(&["blog"])),
            ("cli".into(), ProjectOrigin::AutoSingle, names(&["cli"])),
            (
                "shop".into(),
                ProjectOrigin::AutoFolder,
                names(&["api", "web"])
            ),
        ]
    );
    let shop = t.project(&k("shop")).unwrap();
    assert_eq!(
        shop.anchor_path.as_deref(),
        Some(p("shop").display().to_string().as_str())
    );
    assert_eq!(t.roots[0].repo_count, 4);
}

#[test]
fn repos_directly_in_the_root_are_separate_projects() {
    let t = tree(
        vec![repo("a", "main"), repo("b", "main")],
        vec![],
        &OverrideSet::default(),
    );
    assert_eq!(t.projects.len(), 2);
    assert!(
        t.projects
            .iter()
            .all(|p| p.origin == ProjectOrigin::AutoSingle)
    );
}

#[test]
fn root_that_is_itself_a_repo() {
    let t = tree(vec![repo("", "main")], vec![], &OverrideSet::default());
    assert_eq!(
        shape(&t),
        vec![("w".into(), ProjectOrigin::AutoSingle, names(&["w"]))]
    );
}

const SHOP_COMPOSE: &str = r#"
services:
  catalog-api:
    build: ./services/api
    image: acme/catalog
  storefront:
    build:
      context: ./services/web
      dockerfile: Dockerfile.prod
  db:
    image: postgres
"#;

#[test]
fn r4_compose_groups_nested_repos_and_names_services() {
    let t = tree(
        vec![
            repo("shop/services/api", "main"),
            repo("shop/services/web", "main"),
            repo("shop/services/other", "main"),
        ],
        vec![folder("shop", Some(SHOP_COMPOSE), None)],
        &OverrideSet::default(),
    );
    assert_eq!(
        shape(&t),
        vec![
            ("other".into(), ProjectOrigin::AutoSingle, names(&["other"])),
            (
                "shop".into(),
                ProjectOrigin::AutoCompose,
                names(&["catalog-api", "storefront"])
            ),
        ]
    );
    let (_, web) = t.service(&k("shop/services/web")).unwrap();
    assert_eq!(web.name_source, NameSource::Compose);
    assert_eq!(web.docker_targets.len(), 1);
    assert_eq!(web.docker_targets[0].dockerfile, "Dockerfile.prod");
    assert_eq!(web.docker_targets[0].context, ".");
    let (_, api) = t.service(&k("shop/services/api")).unwrap();
    assert_eq!(api.docker_targets[0].image.as_deref(), Some("acme/catalog"));
}

#[test]
fn r4_with_a_single_repo_only_names_it() {
    let compose = "services:\n  backend:\n    build: ./api\n";
    let t = tree(
        vec![repo("app/api", "main"), repo("app/web", "main")],
        vec![folder("app", Some(compose), None)],
        &OverrideSet::default(),
    );
    // R1 vale comunque (due repo figli diretti); compose fornisce il nome.
    assert_eq!(
        shape(&t),
        vec![(
            "app".into(),
            ProjectOrigin::AutoFolder,
            names(&["backend", "web"])
        )]
    );
}

#[test]
fn r3_monorepo_keeps_all_targets_on_one_service() {
    let mut mono = repo("mono", "main");
    for (dir, name) in [("services/api", "api"), ("services/web", "web")] {
        mono.docker_targets.push(DockerTarget {
            name: name.into(),
            dockerfile: format!("{dir}/Dockerfile"),
            context: dir.into(),
            image: None,
            build_args: vec![],
            platforms: vec![],
            source: DockerTargetSource::Dockerfile,
            depends_on: Vec::new(),
        });
    }
    let t = tree(vec![mono], vec![], &OverrideSet::default());
    assert_eq!(t.projects.len(), 1);
    assert_eq!(t.projects[0].services.len(), 1);
    assert_eq!(t.projects[0].services[0].docker_targets.len(), 2);
}

#[test]
fn archimede_toml_names_projects_and_declares_targets() {
    let mut single = repo("blog", "main");
    single.config = Some(config(
        "blog",
        "[project]\nname = \"Il Blog\"\n[service.whatever]\nimage = \"acme/blog\"\n",
    ));
    let t = tree(
        vec![repo("shop/api", "main"), repo("shop/web", "main"), single],
        vec![folder(
            "shop",
            None,
            Some(
                "[project]\nname = \"Negozio\"\nregistry = \"ghcr.io/acme\"\n[service.api]\ndockerfile = \"./docker/Dockerfile\"\nimage = \"shop-api\"\n",
            ),
        )],
        &OverrideSet::default(),
    );
    let shop = t.project(&k("shop")).unwrap();
    assert_eq!(
        (shop.name.as_str(), shop.name_source),
        ("Negozio", NameSource::Config)
    );
    assert_eq!(shop.registry.as_deref(), Some("ghcr.io/acme"));
    let api = &shop.services[0];
    assert_eq!(api.docker_targets.len(), 1);
    assert_eq!(api.docker_targets[0].dockerfile, "docker/Dockerfile");
    assert!(matches!(
        api.docker_targets[0].source,
        DockerTargetSource::Config { .. }
    ));

    let blog = t.project(&k("blog")).unwrap();
    assert_eq!(blog.name, "Il Blog");
    // Nel toml di un repo una sola sezione [service.*] vale per il repo stesso.
    assert_eq!(
        blog.services[0].docker_targets[0].image.as_deref(),
        Some("acme/blog")
    );
}

#[test]
fn invalid_config_is_reported_not_fatal() {
    let mut api = repo("api", "main");
    api.config = Some(config("api", "[project\n"));
    let t = tree(
        vec![api, repo("shop/a", "main"), repo("shop/b", "main")],
        vec![folder("shop", None, Some("not = [valid"))],
        &OverrideSet::default(),
    );
    let (_, api) = t.service(&k("api")).unwrap();
    assert_eq!(api.health.state, Health::Warning);
    assert!(matches!(
        api.health.reasons.last(),
        Some(HealthReason::ConfigInvalid { .. })
    ));
    let shop = t.project(&k("shop")).unwrap();
    assert_eq!(shop.name, "shop");
    assert!(matches!(
        shop.health.reasons[0],
        HealthReason::ConfigInvalid { .. }
    ));
}

#[test]
fn health_aggregates_and_branch_mismatch_warns() {
    let mut dirty = repo("shop/web", "develop");
    dirty.git.as_mut().unwrap().dirty = true;
    let mut overrides = OverrideSet::default();
    overrides.groups.push(GroupRecord {
        id: 1,
        name: "Clienti".into(),
        color: None,
        sort_order: 0,
    });
    overrides.projects.push(ProjectOverride {
        project_key: k("shop"),
        group_id: Some(1),
        ..Default::default()
    });
    let t = tree(
        vec![repo("shop/api", "main"), dirty, repo("blog", "main")],
        vec![],
        &overrides,
    );
    let shop = t.project(&k("shop")).unwrap();
    assert_eq!(shop.health.state, Health::Warning);
    assert_eq!(shop.health.counts.warning, 1);
    assert_eq!(shop.health.counts.idle, 1);
    assert_eq!(
        shop.health.reasons,
        vec![HealthReason::BranchMismatch {
            branches: names(&["develop", "main"])
        }]
    );
    let group = &t.groups[0];
    assert_eq!(group.project_ids, vec![k("shop")]);
    assert_eq!(group.health.state, Health::Warning);
    assert_eq!(group.health.counts.total(), 2);
    assert_eq!(t.project(&k("blog")).unwrap().health.state, Health::Idle);
}

#[test]
fn overrides_rename_move_merge_split_and_group() {
    let repos = || {
        vec![
            repo("shop/api", "main"),
            repo("shop/web", "main"),
            repo("shop/worker", "main"),
            repo("blog", "main"),
            repo("docs", "main"),
        ]
    };
    let mut o = OverrideSet::default();
    o.groups.push(GroupRecord {
        id: 3,
        name: "Lavoro".into(),
        color: Some("#336699".into()),
        sort_order: 1,
    });
    o.manual_projects.push(ManualProjectRecord {
        id: 1,
        name: "Code".into(),
    });
    o.projects.push(ProjectOverride {
        project_key: k("shop"),
        name: Some("Negozio".into()),
        color: Some("#ff0000".into()),
        group_id: Some(3),
        ..Default::default()
    });
    // Unisci docs dentro blog.
    o.projects.push(ProjectOverride {
        project_key: k("docs"),
        merged_into: Some(k("blog")),
        ..Default::default()
    });
    // Dividi: worker va nel progetto manuale; web rinominato.
    o.services.push(ServiceOverride {
        repo_key: k("shop/worker"),
        project_key: Some(manual_project_id(1)),
        name: None,
    });
    o.services.push(ServiceOverride {
        repo_key: k("shop/web"),
        project_key: None,
        name: Some("frontend".into()),
    });

    let t = tree(repos(), vec![], &o);
    assert_eq!(
        shape(&t),
        vec![
            (
                "blog".into(),
                ProjectOrigin::AutoSingle,
                names(&["blog", "docs"])
            ),
            ("Code".into(), ProjectOrigin::Manual, names(&["worker"])),
            (
                "Negozio".into(),
                ProjectOrigin::AutoFolder,
                names(&["api", "frontend"])
            ),
        ]
    );
    let shop = t.project(&k("shop")).unwrap();
    assert_eq!(shop.name_source, NameSource::Override);
    assert_eq!(shop.color.as_deref(), Some("#ff0000"));
    assert_eq!(shop.group_id.as_deref(), Some("group:3"));
    let (_, worker) = t.service(&k("shop/worker")).unwrap();
    assert!(worker.relocated);
    assert_eq!(worker.auto_project_id, k("shop"));
    let (_, docs) = t.service(&k("docs")).unwrap();
    assert!(docs.relocated);
    assert_eq!(t.orphan_overrides, 0);

    // Riapplicati a una nuova scansione identica: stesso risultato.
    assert_eq!(shape(&tree(repos(), vec![], &o)), shape(&t));
}

#[test]
fn override_name_beats_config_name() {
    let mut o = OverrideSet::default();
    o.projects.push(ProjectOverride {
        project_key: k("shop"),
        name: Some("Mio".into()),
        ..Default::default()
    });
    let t = tree(
        vec![repo("shop/a", "main"), repo("shop/b", "main")],
        vec![folder(
            "shop",
            None,
            Some("[project]\nname = \"Dal toml\"\n"),
        )],
        &o,
    );
    assert_eq!(t.project(&k("shop")).unwrap().name, "Mio");
}

#[test]
fn orphans_are_kept_and_reported() {
    let mut o = OverrideSet::default();
    o.projects.push(ProjectOverride {
        project_key: k("gone"),
        name: Some("X".into()),
        ..Default::default()
    });
    o.projects.push(ProjectOverride {
        project_key: k("blog"),
        merged_into: Some(manual_project_id(9)),
        ..Default::default()
    });
    o.services.push(ServiceOverride {
        repo_key: k("old/repo"),
        project_key: None,
        name: Some("Y".into()),
    });
    o.services.push(ServiceOverride {
        repo_key: k("blog"),
        project_key: Some(k("nowhere")),
        name: None,
    });
    let scan = RootScan {
        root_id: 1,
        root_path: base(),
        repos: vec![repo("blog", "main")],
        folders: vec![],
        warnings: vec![],
    };
    let out = build_tree(&[root()], &BTreeMap::from([(1, scan)]), &o, 1);
    assert_eq!(out.tree.orphan_overrides, 4);
    assert_eq!(out.orphans.projects[&k("gone")], OrphanReason::PathMissing);
    assert_eq!(
        out.orphans.projects[&k("blog")],
        OrphanReason::TargetMissing
    );
    assert_eq!(
        out.orphans.services[&k("old/repo")],
        OrphanReason::PathMissing
    );
    assert_eq!(
        out.orphans.services[&k("blog")],
        OrphanReason::TargetMissing
    );
    // Il servizio resta nel suo progetto automatico.
    assert_eq!(
        shape(&out.tree),
        vec![("blog".into(), ProjectOrigin::AutoSingle, names(&["blog"]))]
    );
}

#[test]
fn merge_cycles_terminate() {
    let mut o = OverrideSet::default();
    o.projects.push(ProjectOverride {
        project_key: k("a"),
        merged_into: Some(k("b")),
        ..Default::default()
    });
    o.projects.push(ProjectOverride {
        project_key: k("b"),
        merged_into: Some(k("a")),
        ..Default::default()
    });
    let t = tree(vec![repo("a", "main"), repo("b", "main")], vec![], &o);
    assert_eq!(t.services().count(), 2);
}

#[test]
fn exclusions_hide_repos_and_empty_manual_projects_stay() {
    let mut o = OverrideSet::default();
    o.exclusions.push(Exclusion {
        path_key: k("shop"),
        path: p("shop").display().to_string(),
    });
    o.manual_projects.push(ManualProjectRecord {
        id: 2,
        name: "Vuoto".into(),
    });
    let t = tree(
        vec![
            repo("shop/api", "main"),
            repo("shop/web", "main"),
            repo("blog", "main"),
        ],
        vec![],
        &o,
    );
    assert_eq!(
        shape(&t),
        vec![
            ("blog".into(), ProjectOrigin::AutoSingle, names(&["blog"])),
            ("Vuoto".into(), ProjectOrigin::Manual, vec![]),
        ]
    );
    assert_eq!(
        t.project(&manual_project_id(2)).unwrap().health.state,
        Health::Idle
    );
}

#[test]
fn moving_into_a_merged_project_follows_the_merge() {
    let mut o = OverrideSet::default();
    o.projects.push(ProjectOverride {
        project_key: k("b"),
        merged_into: Some(k("c")),
        ..Default::default()
    });
    o.services.push(ServiceOverride {
        repo_key: k("a"),
        project_key: Some(k("b")),
        name: None,
    });
    let t = tree(
        vec![repo("a", "main"), repo("b", "main"), repo("c", "main")],
        vec![],
        &o,
    );
    assert_eq!(
        shape(&t),
        vec![(
            "c".into(),
            ProjectOrigin::AutoSingle,
            names(&["a", "b", "c"])
        )]
    );
}
