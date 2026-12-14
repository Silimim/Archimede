//! Raggruppamento automatico (§5.2) e override dell'utente (§5.3) → albero del workspace.
//!
//! È una funzione pura: dati i risultati delle scansioni e gli override salvati,
//! costruisce l'albero. Viene rieseguita a ogni cambiamento (scansione, watcher,
//! override), quindi gli override si riapplicano sempre al risultato aggiornato.
//!
//! Regole automatiche, in ordine:
//! - **R4** — un file compose in una cartella (non repository) che costruisce almeno due
//!   repository al suo interno crea un progetto con quei repository (anche se non sono
//!   figli diretti) e ne fornisce i nomi dei servizi e i path di build. Con più compose
//!   annidati vince la cartella più esterna.
//! - **R1** — una cartella (diversa dalla radice) con almeno due repository come figli
//!   diretti, non già assegnati da R4, diventa un progetto con il nome della cartella.
//! - **R2** — ogni altro repository (anche se direttamente nella radice) è un progetto
//!   con un solo servizio.
//! - **R3** — i Dockerfile di un repository diventano più target dello stesso servizio
//!   (gestito dalla scansione).
//!
//! Precedenza dei nomi e dei target: **override UI > `archimede.toml` > rilevamento**.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::config::{ArchimedeConfig, ConfigFile, ServiceConfig};
use super::docker;
use super::pathkey;
use super::scan::{FolderScan, RepoScan, RootScan};
use crate::model::DockerDefaults;
use crate::model::{
    DockerTarget, DockerTargetSource, GroupNode, HealthReason, HealthSummary, NameSource,
    OrphanReason, OverrideSet, ProjectNode, ProjectOrigin, RootNode, ServiceNode, WorkspaceRoot,
    WorkspaceTree, group_id, manual_project_id, service_health,
};

/// Override che non si applicano più, per chiave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Orphans {
    /// Override di progetto orfani (per id progetto).
    pub projects: HashMap<String, OrphanReason>,
    /// Override di servizio orfani (per chiave del repository).
    pub services: HashMap<String, OrphanReason>,
}

impl Orphans {
    /// Numero di override orfani.
    pub fn len(&self) -> usize {
        self.projects.len() + self.services.len()
    }

    /// Nessun override orfano.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Albero costruito, con gli override orfani.
#[derive(Debug, Clone)]
pub struct TreeOutput {
    /// Albero.
    pub tree: WorkspaceTree,
    /// Override orfani.
    pub orphans: Orphans,
}

struct RepoEntry<'a> {
    scan: &'a RepoScan,
    root_id: u32,
}

struct AutoProject {
    key: String,
    anchor: PathBuf,
    origin: ProjectOrigin,
}

/// Costruisce l'albero del workspace.
///
/// `scans` contiene l'ultima scansione di ciascuna radice (le radici senza scansione
/// compaiono senza repository). `revision` è copiata nell'albero.
pub fn build_tree(
    roots: &[WorkspaceRoot],
    scans: &BTreeMap<u32, RootScan>,
    overrides: &OverrideSet,
    revision: u32,
) -> TreeOutput {
    let excluded: Vec<&str> = overrides
        .exclusions
        .iter()
        .map(|e| e.path_key.as_str())
        .collect();
    let is_excluded = |key: &str| excluded.iter().any(|e| pathkey::is_within(key, e));

    // 1. Repository e cartelle di tutte le radici (un repository compare una volta sola).
    let mut repos: Vec<RepoEntry<'_>> = Vec::new();
    let mut seen = HashSet::new();
    let mut folders: Vec<&FolderScan> = Vec::new();
    let mut root_keys: HashMap<u32, String> = HashMap::new();
    let mut root_nodes = Vec::new();
    for root in roots {
        root_keys.insert(root.id, pathkey::path_key(Path::new(&root.path)));
        let scan = scans.get(&root.id);
        let mut warnings = scan.map(|s| s.warnings.clone()).unwrap_or_default();
        let mut repo_count = 0u32;
        if let Some(scan) = scan {
            for repo in &scan.repos {
                if is_excluded(&repo.key) || !seen.insert(repo.key.clone()) {
                    continue;
                }
                repo_count += 1;
                repos.push(RepoEntry {
                    scan: repo,
                    root_id: root.id,
                });
            }
            for folder in &scan.folders {
                if is_excluded(&folder.key) {
                    continue;
                }
                for (path, error) in &folder.compose_errors {
                    warnings.push(format!("file compose non valido {path}: {error}"));
                }
                folders.push(folder);
            }
        }
        root_nodes.push(RootNode {
            root: root.clone(),
            repo_count,
            warnings,
        });
    }
    let by_key: HashMap<&str, usize> = repos
        .iter()
        .enumerate()
        .map(|(i, r)| (r.scan.key.as_str(), i))
        .collect();
    let folder_by_key: HashMap<&str, &FolderScan> =
        folders.iter().map(|f| (f.key.as_str(), *f)).collect();

    // 2. Regole automatiche.
    let n = repos.len();
    let mut auto_of: Vec<Option<String>> = vec![None; n];
    let mut autos: BTreeMap<String, AutoProject> = BTreeMap::new();
    let mut compose_name: Vec<Option<String>> = vec![None; n];
    let mut extra_targets: Vec<Vec<DockerTarget>> = vec![Vec::new(); n];

    // R4: dalla cartella più esterna.
    let mut compose_folders: Vec<&FolderScan> = folders
        .iter()
        .copied()
        .filter(|f| !f.compose_files.is_empty())
        .collect();
    compose_folders.sort_by(|a, b| a.key.len().cmp(&b.key.len()).then(a.key.cmp(&b.key)));
    for folder in compose_folders {
        let mut referenced: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        for file in &folder.compose_files {
            for service in &file.services {
                let context_key = pathkey::path_key(&service.context);
                if !pathkey::is_within(&context_key, &folder.key) {
                    continue;
                }
                let Some(idx) = owning_repo(&context_key, &by_key) else {
                    continue;
                };
                referenced
                    .entry(idx)
                    .or_default()
                    .insert(service.name.clone());
                if let Some(target) = docker::compose_target(&repos[idx].scan.path, file, service) {
                    extra_targets[idx].push(target);
                }
            }
        }
        for (idx, names) in &referenced {
            if names.len() == 1 && compose_name[*idx].is_none() {
                compose_name[*idx] = names.iter().next().cloned();
            }
        }
        let free: Vec<usize> = referenced
            .keys()
            .copied()
            .filter(|i| auto_of[*i].is_none())
            .collect();
        if free.len() >= 2 {
            for idx in &free {
                auto_of[*idx] = Some(folder.key.clone());
            }
            autos.insert(
                folder.key.clone(),
                AutoProject {
                    key: folder.key.clone(),
                    anchor: folder.path.clone(),
                    origin: ProjectOrigin::AutoCompose,
                },
            );
        }
    }

    // R1: figli diretti della stessa cartella (non la radice).
    let mut by_parent: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, repo) in repos.iter().enumerate() {
        if auto_of[idx].is_some() {
            continue;
        }
        let root_key = root_keys.get(&repo.root_id).map_or("", String::as_str);
        let Some(parent) = pathkey::parent_key(&repo.scan.key) else {
            continue;
        };
        if repo.scan.key == root_key || parent == root_key {
            continue;
        }
        by_parent.entry(parent.to_owned()).or_default().push(idx);
    }
    for (parent, members) in by_parent {
        if members.len() < 2 {
            continue;
        }
        let anchor = repos[members[0]]
            .scan
            .path
            .parent()
            .map_or_else(|| PathBuf::from(&parent), Path::to_path_buf);
        for idx in &members {
            auto_of[*idx] = Some(parent.clone());
        }
        autos.insert(
            parent.clone(),
            AutoProject {
                key: parent,
                anchor,
                origin: ProjectOrigin::AutoFolder,
            },
        );
    }

    // R2: tutti gli altri.
    for (idx, repo) in repos.iter().enumerate() {
        if auto_of[idx].is_none() {
            auto_of[idx] = Some(repo.scan.key.clone());
            autos.insert(
                repo.scan.key.clone(),
                AutoProject {
                    key: repo.scan.key.clone(),
                    anchor: repo.scan.path.clone(),
                    origin: ProjectOrigin::AutoSingle,
                },
            );
        }
    }
    let auto_of: Vec<String> = auto_of.into_iter().map(Option::unwrap_or_default).collect();

    // 3. Override: unioni e spostamenti.
    let manual_keys: HashSet<String> = overrides
        .manual_projects
        .iter()
        .map(|m| manual_project_id(m.id))
        .collect();
    let exists = |key: &str| autos.contains_key(key) || manual_keys.contains(key);
    let project_overrides: HashMap<&str, _> = overrides
        .projects
        .iter()
        .map(|p| (p.project_key.as_str(), p))
        .collect();
    let service_overrides: HashMap<&str, _> = overrides
        .services
        .iter()
        .map(|s| (s.repo_key.as_str(), s))
        .collect();
    let resolve = |key: &str| -> String {
        let mut current = key.to_owned();
        let mut visited = HashSet::from([current.clone()]);
        while let Some(next) = project_overrides
            .get(current.as_str())
            .and_then(|p| p.merged_into.as_deref())
        {
            if !exists(next) || !visited.insert(next.to_owned()) {
                break;
            }
            current = next.to_owned();
        }
        current
    };

    let mut orphans = Orphans::default();
    for po in &overrides.projects {
        if !exists(&po.project_key) {
            orphans
                .projects
                .insert(po.project_key.clone(), OrphanReason::PathMissing);
        } else if po.merged_into.as_deref().is_some_and(|t| !exists(t)) {
            orphans
                .projects
                .insert(po.project_key.clone(), OrphanReason::TargetMissing);
        }
    }
    for so in &overrides.services {
        if !by_key.contains_key(so.repo_key.as_str()) {
            orphans
                .services
                .insert(so.repo_key.clone(), OrphanReason::PathMissing);
        } else if so.project_key.as_deref().is_some_and(|t| !exists(t)) {
            orphans
                .services
                .insert(so.repo_key.clone(), OrphanReason::TargetMissing);
        }
    }

    // 4. Servizi.
    let mut services_by_project: BTreeMap<String, Vec<ServiceNode>> = BTreeMap::new();
    for (idx, repo) in repos.iter().enumerate() {
        let scan = repo.scan;
        let auto_key = &auto_of[idx];
        let auto = &autos[auto_key];

        let folder_name = pathkey::file_name(&scan.path);
        let (mut name, mut name_source) = match &compose_name[idx] {
            Some(n) => (n.clone(), NameSource::Compose),
            None => (folder_name.clone(), NameSource::Folder),
        };

        let mut targets = scan.docker_targets.clone();
        targets.extend(extra_targets[idx].iter().cloned());
        let mut targets = docker::merge_targets(targets);

        // archimede.toml: prima quello del repository, poi quello della cartella del progetto.
        let project_config = match auto.origin {
            ProjectOrigin::AutoSingle | ProjectOrigin::Manual => None,
            ProjectOrigin::AutoFolder | ProjectOrigin::AutoCompose => folder_by_key
                .get(auto.key.as_str())
                .and_then(|f| f.config.as_ref()),
        };
        let service_config = scan
            .config
            .as_ref()
            .and_then(|c| find_service_config(c, &[&name, &folder_name], true))
            .or_else(|| {
                project_config.and_then(|c| find_service_config(c, &[&name, &folder_name], false))
            });
        if let Some((file, config)) = service_config
            && config.declares_target()
        {
            targets = vec![config_target(&name, file, config)];
        }

        if let Some(custom) = service_overrides
            .get(scan.key.as_str())
            .and_then(|o| o.name.clone())
        {
            name = custom;
            name_source = NameSource::Override;
        }

        let mut health = service_health(scan.git.as_ref(), scan.git_error.as_deref());
        if let Some(ConfigFile {
            path,
            parsed: Err(message),
        }) = &scan.config
        {
            health = HealthSummary::aggregate(
                [&health],
                vec![HealthReason::ConfigInvalid {
                    path: path.clone(),
                    message: message.clone(),
                }],
            );
        }

        let target = service_overrides
            .get(scan.key.as_str())
            .and_then(|o| o.project_key.as_deref())
            .filter(|k| exists(k))
            .unwrap_or(auto_key);
        let effective = resolve(target);
        let relocated = &effective != auto_key;

        services_by_project
            .entry(effective)
            .or_default()
            .push(ServiceNode {
                id: scan.key.clone(),
                path: scan.path.display().to_string(),
                name,
                name_source,
                root_id: repo.root_id,
                auto_project_id: auto_key.clone(),
                relocated,
                git: scan.git.clone(),
                git_error: scan.git_error.clone(),
                docker_targets: targets,
                health,
            });
    }

    // 5. Progetti.
    let group_ids: HashSet<u32> = overrides.groups.iter().map(|g| g.id).collect();
    let mut project_keys: BTreeSet<String> = services_by_project.keys().cloned().collect();
    project_keys.extend(manual_keys.iter().cloned());
    let mut projects = Vec::with_capacity(project_keys.len());
    for key in project_keys {
        let mut services = services_by_project.remove(&key).unwrap_or_default();
        services.sort_by_key(|s| sort_key(&s.name, &s.id));

        let mut own_reasons = Vec::new();
        let mut docker_defaults = DockerDefaults::default();
        let (mut name, mut name_source, origin, anchor_path, mut registry) =
            if let Some(auto) = autos.get(&key) {
                let config = match auto.origin {
                    ProjectOrigin::AutoSingle => services
                        .first()
                        .and_then(|s| by_key.get(s.id.as_str()))
                        .and_then(|i| repos[*i].scan.config.as_ref()),
                    _ => folder_by_key
                        .get(key.as_str())
                        .and_then(|f| f.config.as_ref()),
                };
                let mut name = pathkey::file_name(&auto.anchor);
                let mut source = NameSource::Folder;
                let mut registry = None;
                match config.map(|c| &c.parsed) {
                    Some(Ok(cfg)) => {
                        if let Some(project) = &cfg.project {
                            if let Some(n) = &project.name {
                                name = n.trim().to_owned();
                                source = NameSource::Config;
                            }
                            registry = project.registry.clone();
                            docker_defaults = project.docker_defaults();
                        }
                    }
                    Some(Err(message)) if auto.origin != ProjectOrigin::AutoSingle => {
                        own_reasons.push(HealthReason::ConfigInvalid {
                            path: config.map(|c| c.path.clone()).unwrap_or_default(),
                            message: message.clone(),
                        });
                    }
                    _ => {}
                }
                (
                    name,
                    source,
                    auto.origin,
                    Some(auto.anchor.display().to_string()),
                    registry,
                )
            } else {
                let id = crate::model::overrides::parse_manual_project_id(&key);
                let name = overrides
                    .manual_projects
                    .iter()
                    .find(|m| Some(m.id) == id)
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| key.clone());
                (
                    name,
                    NameSource::Override,
                    ProjectOrigin::Manual,
                    None,
                    None,
                )
            };

        let (mut color, mut icon, mut group) = (None, None, None);
        if let Some(po) = project_overrides.get(key.as_str()) {
            if let Some(n) = &po.name {
                name = n.clone();
                name_source = NameSource::Override;
            }
            color = po.color.clone();
            icon = po.icon.clone();
            group = po.group_id.filter(|g| group_ids.contains(g)).map(group_id);
        }
        if registry.as_deref().is_some_and(|r| r.trim().is_empty()) {
            registry = None;
        }

        let branches: BTreeSet<&str> = services
            .iter()
            .filter_map(|s| s.git.as_ref().and_then(|g| g.branch.as_deref()))
            .collect();
        if branches.len() > 1 {
            own_reasons.push(HealthReason::BranchMismatch {
                branches: branches.into_iter().map(ToOwned::to_owned).collect(),
            });
        }
        let health = HealthSummary::aggregate(services.iter().map(|s| &s.health), own_reasons);

        projects.push(ProjectNode {
            id: key,
            name,
            name_source,
            origin,
            anchor_path,
            group_id: group,
            color,
            icon,
            registry,
            docker_defaults,
            services,
            health,
        });
    }
    projects.sort_by_key(|p| sort_key(&p.name, &p.id));

    // 6. Gruppi.
    let mut group_records = overrides.groups.clone();
    group_records.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then(sort_key(&a.name, "").cmp(&sort_key(&b.name, "")))
    });
    let groups = group_records
        .into_iter()
        .map(|g| {
            let id = group_id(g.id);
            let members: Vec<&ProjectNode> = projects
                .iter()
                .filter(|p| p.group_id.as_deref() == Some(id.as_str()))
                .collect();
            GroupNode {
                health: HealthSummary::aggregate(members.iter().map(|p| &p.health), Vec::new()),
                project_ids: members.iter().map(|p| p.id.clone()).collect(),
                id,
                name: g.name,
                color: g.color,
                order: g.sort_order,
            }
        })
        .collect();

    let orphan_count = u32::try_from(orphans.len()).unwrap_or(u32::MAX);
    TreeOutput {
        tree: WorkspaceTree {
            revision,
            from_cache: false,
            scanned_at_ms: None,
            scan_duration_ms: None,
            roots: root_nodes,
            groups,
            projects,
            orphan_overrides: orphan_count,
        },
        orphans,
    }
}

fn sort_key(name: &str, id: &str) -> (String, String) {
    (name.to_lowercase(), id.to_owned())
}

/// Il repository che contiene `key` (il più vicino risalendo le cartelle).
fn owning_repo(key: &str, by_key: &HashMap<&str, usize>) -> Option<usize> {
    let mut current = key;
    loop {
        if let Some(idx) = by_key.get(current) {
            return Some(*idx);
        }
        current = pathkey::parent_key(current)?;
        if current == "/" {
            return by_key.get(current).copied();
        }
    }
}

/// Sezione `[service.<nome>]` per un servizio, cercata tra i nomi indicati. In un file
/// di repository (`single_applies`) una sola sezione vale per il repository stesso.
fn find_service_config<'a>(
    file: &'a ConfigFile,
    names: &[&str],
    single_applies: bool,
) -> Option<(&'a ConfigFile, &'a ServiceConfig)> {
    let config: &ArchimedeConfig = file.config()?;
    names
        .iter()
        .find_map(|n| config.service.get(*n))
        .or_else(|| {
            (single_applies && config.service.len() == 1)
                .then(|| config.service.values().next())
                .flatten()
        })
        .map(|c| (file, c))
}

fn config_target(name: &str, file: &ConfigFile, config: &ServiceConfig) -> DockerTarget {
    let clean = |p: &str| {
        let p = p.trim().replace('\\', "/");
        let p = p.trim_start_matches("./").trim_end_matches('/');
        if p.is_empty() {
            ".".to_owned()
        } else {
            p.to_owned()
        }
    };
    DockerTarget {
        name: name.to_owned(),
        dockerfile: clean(config.dockerfile.as_deref().unwrap_or("Dockerfile")),
        context: clean(config.context.as_deref().unwrap_or(".")),
        image: config.image.clone(),
        build_args: Vec::new(),
        platforms: config.platforms.clone(),
        source: DockerTargetSource::Config {
            file: file.path.clone(),
        },
        depends_on: Vec::new(),
    }
}
