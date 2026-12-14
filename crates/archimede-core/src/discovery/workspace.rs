//! Gestore del workspace: stato in memoria, persistenza, scansioni, override, watcher
//! incrementale ed eventi verso la shell.
//!
//! - All'apertura l'albero viene ricostruito dalla **cache SQLite** (avvio rapido); la
//!   shell lancia poi una scansione completa in background.
//! - Ogni cambiamento ricostruisce l'albero con [`grouping::build_tree`] (override
//!   compresi) ed emette un evento: [`WorkspaceEvent::TreeChanged`] se è cambiata la
//!   struttura, [`WorkspaceEvent::NodeHealthChanged`] se è cambiato solo lo stato di
//!   alcuni nodi.
//! - Il watcher aggiorna solo i nodi toccati: rilegge lo stato git dei repository
//!   modificati, i target Docker se cambia un Dockerfile/compose, e rivisita la struttura
//!   di una radice (riusando i repository già noti) se compaiono o spariscono cartelle.
//!
//! Ordine dei lock (per evitare stalli): `scan_lock` → `db` → `state`. Gli eventi sono
//! emessi senza lock attivi.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use rayon::prelude::*;

use super::config::CONFIG_FILE_NAME;
use super::docker;
use super::grouping::{self, Orphans};
use super::pathkey::{self, is_within, path_key};
use super::scan::{self, ExcludeMatcher, RootScan};
use super::watcher::{self, FsWatcher, WatchBatch, WatchTarget};
use crate::adapters::git;
use crate::engine::model::{OpsOverlay, ResolvedNode, ServiceRef, ServiceResolver};
use crate::model::{
    ExclusionView, GroupNode, Health, HealthChange, HealthCounts, HealthReason, HealthSummary,
    MAX_SCAN_DEPTH, NodeHealthUpdate, OrphanReason, OverrideAction, OverrideOutcome, OverrideSet,
    OverrideTarget, OverridesView, ProjectNode, ProjectOverrideView, ScanOptions,
    ServiceHealthUpdate, ServiceOverrideView, TreeChange, TreeChangeReason, WorkspaceEvent,
    WorkspaceRoot, WorkspaceTree, group_id, manual_project_id, parse_group_id,
    parse_manual_project_id,
};
use crate::store::Database;
use crate::{Error, Result};

mod docker_config;

/// Destinatario degli eventi del workspace. Viene chiamato senza lock attivi, ma non
/// deve richiamare il workspace in modo sincrono e bloccante.
pub type EventSink = Arc<dyn Fn(WorkspaceEvent) + Send + Sync>;

/// Lunghezza massima dei nomi scelti dall'utente.
pub const MAX_NAME_LEN: usize = 80;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Lo stato viene sempre ricostruito per intero: un panic a metà non lascia dati
    // incoerenti che valga la pena di propagare.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Default)]
struct State {
    roots: Vec<WorkspaceRoot>,
    scans: BTreeMap<u32, RootScan>,
    scanned_at_ms: Option<f64>,
    scan_duration_ms: Option<f64>,
    from_cache: bool,
    overrides: OverrideSet,
    orphans: Orphans,
    tree: WorkspaceTree,
    revision: u32,
    /// Operazioni in corso ed errori aperti (dall'engine), sovrapposti alla salute.
    ops: OpsOverlay,
}

impl State {
    fn excluded_keys(&self) -> Vec<String> {
        self.overrides
            .exclusions
            .iter()
            .map(|e| e.path_key.clone())
            .collect()
    }
}

struct Inner {
    db: Arc<Mutex<Database>>,
    state: Mutex<State>,
    scan_lock: Mutex<()>,
    sink: EventSink,
    watcher: Mutex<Option<FsWatcher>>,
}

/// Il workspace: radici, scansioni, override e albero risultante.
#[derive(Clone)]
pub struct Workspace {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Workspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workspace").finish_non_exhaustive()
    }
}

impl Workspace {
    /// Apre il workspace dal database: radici, override e cache dell'ultima scansione.
    /// Non scansiona nulla (vedi [`Workspace::rescan`]).
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la lettura fallisce.
    pub fn open(db: Arc<Mutex<Database>>, sink: EventSink) -> Result<Self> {
        let (roots, overrides, cached) = {
            let db = lock(&db);
            (db.list_roots()?, db.load_overrides()?, db.load_scans()?)
        };
        let mut state = State {
            roots,
            overrides,
            ..State::default()
        };
        for cached in cached {
            if state.roots.iter().any(|r| r.id == cached.scan.root_id) {
                if state.scanned_at_ms.is_none_or(|t| cached.scanned_at_ms > t) {
                    state.scanned_at_ms = Some(cached.scanned_at_ms);
                    state.scan_duration_ms = Some(cached.duration_ms);
                }
                state.scans.insert(cached.scan.root_id, cached.scan);
            }
        }
        state.from_cache = !state.scans.is_empty();
        let workspace = Self {
            inner: Arc::new(Inner {
                db,
                state: Mutex::new(State::default()),
                scan_lock: Mutex::new(()),
                sink,
                watcher: Mutex::new(None),
            }),
        };
        rebuild(&mut state);
        *lock(&workspace.inner.state) = state;
        Ok(workspace)
    }

    /// Albero corrente.
    pub fn tree(&self) -> WorkspaceTree {
        lock(&self.inner.state).tree.clone()
    }

    /// Radici del workspace.
    pub fn roots(&self) -> Vec<WorkspaceRoot> {
        lock(&self.inner.state).roots.clone()
    }

    /// Ci sono radici da scansionare.
    pub fn has_roots(&self) -> bool {
        !lock(&self.inner.state).roots.is_empty()
    }

    fn emit(&self, event: Option<WorkspaceEvent>) {
        if let Some(event) = event {
            (self.inner.sink)(event);
        }
    }

    /// Ricostruisce l'albero e restituisce l'evento da emettere.
    fn commit(
        &self,
        state: &mut State,
        reason: Option<TreeChangeReason>,
    ) -> Option<WorkspaceEvent> {
        let previous = state.tree.clone();
        rebuild(state);
        let event = match reason {
            Some(reason) => Some(WorkspaceEvent::TreeChanged(TreeChange {
                revision: state.revision,
                reason,
            })),
            None => diff(&previous, &state.tree),
        };
        if event.is_none() {
            // Nulla di visibile è cambiato: si mantiene la revisione precedente.
            state.revision = previous.revision;
            state.tree.revision = previous.revision;
        }
        event
    }

    // --- Radici -----------------------------------------------------------------------

    /// Aggiunge una radice e la scansiona.
    ///
    /// # Errors
    ///
    /// `WORKSPACE_ROOT_INVALID` se il percorso non è una cartella esistente o le opzioni
    /// non sono valide, `WORKSPACE_ROOT_DUPLICATE` / `WORKSPACE_ROOT_OVERLAP` se coincide
    /// o si sovrappone a una radice esistente, `SCAN_PATTERN_INVALID` per un pattern
    /// non valido; errori del database.
    pub fn add_root(&self, path: &str, options: Option<ScanOptions>) -> Result<WorkspaceTree> {
        let options = options.unwrap_or_default();
        validate_options(&options)?;
        let path = path.trim();
        if path.is_empty() || !Path::new(path).is_absolute() {
            return Err(Error::invalid(
                "WORKSPACE_ROOT_INVALID",
                "indica il percorso assoluto di una cartella",
            ));
        }
        let abs = pathkey::absolute(Path::new(path));
        if !abs.is_dir() {
            return Err(Error::invalid(
                "WORKSPACE_ROOT_INVALID",
                format!("{} non esiste o non è una cartella", abs.display()),
            ));
        }
        let key = path_key(&abs);
        for root in self.roots() {
            let other = path_key(Path::new(&root.path));
            if other == key {
                return Err(Error::invalid(
                    "WORKSPACE_ROOT_DUPLICATE",
                    format!(
                        "la cartella {} è già una radice del workspace",
                        abs.display()
                    ),
                ));
            }
            if is_within(&key, &other) || is_within(&other, &key) {
                return Err(Error::invalid(
                    "WORKSPACE_ROOT_OVERLAP",
                    format!("{} si sovrappone alla radice {}", abs.display(), root.path),
                ));
            }
        }
        let root = lock(&self.inner.db).insert_root(&abs.display().to_string(), &key, &options)?;
        lock(&self.inner.state).roots.push(root.clone());
        tracing::info!(path = %root.path, "radice aggiunta");
        let tree = self.scan_roots(Some(&[root.id]), TreeChangeReason::Roots);
        self.restart_watcher();
        Ok(tree)
    }

    /// Cambia le opzioni di scansione di una radice e la riscansiona.
    ///
    /// # Errors
    ///
    /// `WORKSPACE_ROOT_NOT_FOUND`, `WORKSPACE_ROOT_INVALID`, `SCAN_PATTERN_INVALID`;
    /// errori del database.
    pub fn update_root(&self, id: u32, options: ScanOptions) -> Result<WorkspaceTree> {
        validate_options(&options)?;
        lock(&self.inner.db).update_root_options(id, &options)?;
        if let Some(root) = lock(&self.inner.state)
            .roots
            .iter_mut()
            .find(|r| r.id == id)
        {
            root.options = options;
        }
        let tree = self.scan_roots(Some(&[id]), TreeChangeReason::Roots);
        self.restart_watcher();
        Ok(tree)
    }

    /// Rimuove una radice. Gli override dei suoi repository restano (orfani).
    ///
    /// # Errors
    ///
    /// `WORKSPACE_ROOT_NOT_FOUND`; errori del database.
    pub fn remove_root(&self, id: u32) -> Result<WorkspaceTree> {
        let _scan = lock(&self.inner.scan_lock);
        lock(&self.inner.db).delete_root(id)?;
        let (tree, event) = {
            let mut state = lock(&self.inner.state);
            state.roots.retain(|r| r.id != id);
            state.scans.remove(&id);
            let event = self.commit(&mut state, Some(TreeChangeReason::Roots));
            (state.tree.clone(), event)
        };
        drop(_scan);
        self.emit(event);
        self.restart_watcher();
        Ok(tree)
    }

    // --- Scansione --------------------------------------------------------------------

    /// Scansione completa di tutte le radici.
    pub fn rescan(&self) -> WorkspaceTree {
        let tree = self.scan_roots(None, TreeChangeReason::Scan);
        self.restart_watcher();
        tree
    }

    fn scan_roots(&self, only: Option<&[u32]>, reason: TreeChangeReason) -> WorkspaceTree {
        let _scan = lock(&self.inner.scan_lock);
        let (roots, excluded) = {
            let state = lock(&self.inner.state);
            let roots: Vec<WorkspaceRoot> = state
                .roots
                .iter()
                .filter(|r| only.is_none_or(|ids| ids.contains(&r.id)))
                .cloned()
                .collect();
            (roots, state.excluded_keys())
        };
        let started = Instant::now();
        let scans: Vec<RootScan> = roots
            .iter()
            .map(|r| scan::scan_root(r, &excluded))
            .collect();
        let duration_ms = started.elapsed().as_secs_f64() * 1000.0;
        let scanned_at_ms = scan::now_ms();
        tracing::info!(
            roots = scans.len(),
            repos = scans.iter().map(|s| s.repos.len()).sum::<usize>(),
            duration_ms = duration_ms.round(),
            "scansione completata"
        );

        {
            let db = lock(&self.inner.db);
            for scan in &scans {
                if let Err(err) = db.save_scan(scan, scanned_at_ms, duration_ms) {
                    tracing::warn!(%err, root_id = scan.root_id, "cache della scansione non salvata");
                }
            }
        }
        let (tree, event) = {
            let mut state = lock(&self.inner.state);
            for scan in scans {
                // La radice potrebbe essere stata rimossa nel frattempo.
                if state.roots.iter().any(|r| r.id == scan.root_id) {
                    state.scans.insert(scan.root_id, scan);
                }
            }
            state.scanned_at_ms = Some(scanned_at_ms);
            state.scan_duration_ms = Some(duration_ms);
            state.from_cache = false;
            let event = self.commit(&mut state, Some(reason));
            (state.tree.clone(), event)
        };
        drop(_scan);
        self.emit(event);
        tree
    }

    // --- Watcher ----------------------------------------------------------------------

    /// Avvia (o riavvia) il watcher sulle radici correnti.
    ///
    /// # Errors
    ///
    /// [`Error::Watcher`] se il backend del sistema operativo non è disponibile.
    pub fn start_watching(&self) -> Result<()> {
        let targets = watch_targets(&lock(&self.inner.state));
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let watcher = FsWatcher::start(&targets, move |batch: WatchBatch| {
            if let Some(inner) = weak.upgrade() {
                let workspace = Workspace { inner };
                if batch.rescan {
                    // Eventi persi: i percorsi ricevuti non bastano, si rilegge tutto.
                    workspace.scan_roots(None, TreeChangeReason::Watcher);
                } else {
                    workspace.handle_changes(&batch.paths);
                }
            }
        })?;
        let previous = lock(&self.inner.watcher).replace(watcher);
        drop(previous);
        Ok(())
    }

    /// Ferma il watcher.
    pub fn stop_watching(&self) {
        let previous = lock(&self.inner.watcher).take();
        drop(previous);
    }

    /// Il watcher è attivo.
    pub fn is_watching(&self) -> bool {
        lock(&self.inner.watcher).is_some()
    }

    fn restart_watcher(&self) {
        if self.is_watching()
            && let Err(err) = self.start_watching()
        {
            tracing::warn!(%err, "riavvio del watcher fallito");
        }
    }

    /// Aggiorna il workspace per un insieme di percorsi modificati (dal watcher, o dai
    /// test). Tocca solo i nodi coinvolti.
    pub fn handle_changes(&self, paths: &BTreeSet<PathBuf>) {
        let _scan = lock(&self.inner.scan_lock);
        let (mut plan, repo_paths) = {
            let state = lock(&self.inner.state);
            let plan = plan_changes(&state.roots, &state.scans, &state.excluded_keys(), paths);
            let repo_paths: HashMap<String, PathBuf> = plan
                .worktree
                .keys()
                .filter_map(|(root_id, key)| {
                    let scan = state.scans.get(root_id)?;
                    let repo = scan.repos.iter().find(|r| &r.key == key)?;
                    Some((key.clone(), repo.path.clone()))
                })
                .collect();
            (plan, repo_paths)
        };
        // Fuori dal lock dello stato: gix legge indice e `.gitignore`.
        plan.resolve_ignored(|key, changed| {
            repo_paths
                .get(key)
                .is_some_and(|path| git::all_ignored(path, changed))
        });
        if plan.is_empty() {
            return;
        }
        let (roots, excluded, mut scans) = {
            let state = lock(&self.inner.state);
            let affected: BTreeSet<u32> = plan.affected_roots();
            let scans: BTreeMap<u32, RootScan> = state
                .scans
                .iter()
                .filter(|(id, _)| affected.contains(id))
                .map(|(id, s)| (*id, s.clone()))
                .collect();
            (state.roots.clone(), state.excluded_keys(), scans)
        };
        tracing::debug!(?plan, "modifiche dal filesystem");

        for root in roots.iter().filter(|r| plan.structure.contains(&r.id)) {
            let force: BTreeSet<String> = plan
                .files
                .iter()
                .chain(&plan.git)
                .filter(|(id, _)| *id == root.id)
                .map(|(_, key)| key.clone())
                .collect();
            let previous = scans.get(&root.id);
            let fresh = scan::rescan_root(root, &excluded, previous, &force);
            scans.insert(root.id, fresh);
        }
        let matcher_for = |root_id: u32| {
            roots
                .iter()
                .find(|r| r.id == root_id)
                .and_then(|r| ExcludeMatcher::new(&r.options.exclude_patterns, &excluded).ok())
                .unwrap_or_else(ExcludeMatcher::defaults_only)
        };
        for (root_id, scan) in scans.iter_mut() {
            if plan.structure.contains(root_id) {
                continue;
            }
            let matcher = matcher_for(*root_id);
            scan.repos.par_iter_mut().for_each(|repo| {
                let id = (*root_id, repo.key.clone());
                if plan.files.contains(&id) {
                    scan::scan_repo_files(repo, &matcher);
                    scan::refresh_git(repo);
                } else if plan.git.contains(&id) {
                    scan::refresh_git(repo);
                }
            });
        }

        let (event, meta) = {
            let mut state = lock(&self.inner.state);
            for (id, scan) in &scans {
                if state.scans.contains_key(id) {
                    state.scans.insert(*id, scan.clone());
                }
            }
            let event = self.commit(&mut state, None);
            (
                event,
                (
                    state.scanned_at_ms.unwrap_or_else(scan::now_ms),
                    state.scan_duration_ms.unwrap_or(0.0),
                ),
            )
        };
        {
            let db = lock(&self.inner.db);
            for scan in scans.values() {
                if let Err(err) = db.save_scan(scan, meta.0, meta.1) {
                    tracing::warn!(%err, "cache della scansione non aggiornata");
                }
            }
        }
        drop(_scan);
        self.emit(event);
    }

    // --- Override ---------------------------------------------------------------------

    /// Applica un'azione dell'utente sul raggruppamento e restituisce l'albero aggiornato.
    ///
    /// # Errors
    ///
    /// `OVERRIDE_INVALID` per dati non validi, `NODE_NOT_FOUND` per nodi inesistenti;
    /// errori del database.
    pub fn apply_override(&self, action: OverrideAction) -> Result<OverrideOutcome> {
        let (tree, overrides, roots) = {
            let state = lock(&self.inner.state);
            (
                state.tree.clone(),
                state.overrides.clone(),
                state.roots.clone(),
            )
        };
        let mut created_id = None;
        let mut rescan_root = None;
        {
            let db = lock(&self.inner.db);
            match action {
                OverrideAction::RenameProject { project_id, name } => {
                    require_project(&tree, &project_id)?;
                    let mut po = db.project_override(&project_id)?;
                    po.name = name.map(|n| validate_name(&n)).transpose()?;
                    db.save_project_override(&po)?;
                }
                OverrideAction::SetProjectAppearance {
                    project_id,
                    color,
                    icon,
                } => {
                    require_project(&tree, &project_id)?;
                    let mut po = db.project_override(&project_id)?;
                    po.color = validate_color(color)?;
                    po.icon = validate_icon(icon)?;
                    db.save_project_override(&po)?;
                }
                OverrideAction::RenameService { service_id, name } => {
                    require_service(&tree, &service_id)?;
                    let mut so = db.service_override(&service_id)?;
                    so.name = name.map(|n| validate_name(&n)).transpose()?;
                    db.save_service_override(&so)?;
                }
                OverrideAction::MergeProjects {
                    source_id,
                    target_id,
                } => {
                    require_project(&tree, &source_id)?;
                    require_project(&tree, &target_id)?;
                    if source_id == target_id {
                        return Err(Error::invalid(
                            "OVERRIDE_INVALID",
                            "un progetto non può essere unito a sé stesso",
                        ));
                    }
                    let mut po = db.project_override(&source_id)?;
                    po.merged_into = Some(target_id);
                    db.save_project_override(&po)?;
                    // I servizi spostati esplicitamente nel progetto unito lo seguono.
                    for service in &require_project(&tree, &source_id)?.services {
                        let mut so = db.service_override(&service.id)?;
                        if so.project_key.as_deref() == Some(source_id.as_str()) {
                            so.project_key = po.merged_into.clone();
                            db.save_service_override(&so)?;
                        }
                    }
                }
                OverrideAction::SplitProject {
                    project_id,
                    service_ids,
                    name,
                } => {
                    let project = require_project(&tree, &project_id)?;
                    if service_ids.is_empty() {
                        return Err(Error::invalid(
                            "OVERRIDE_INVALID",
                            "scegli almeno un servizio da spostare",
                        ));
                    }
                    for id in &service_ids {
                        if !project.services.iter().any(|s| &s.id == id) {
                            return Err(Error::invalid(
                                "OVERRIDE_INVALID",
                                format!(
                                    "il servizio {id} non appartiene al progetto {}",
                                    project.name
                                ),
                            ));
                        }
                    }
                    let name = validate_name(&name)?;
                    let new_id = manual_project_id(db.insert_manual_project(&name)?);
                    for id in &service_ids {
                        let mut so = db.service_override(id)?;
                        so.project_key = Some(new_id.clone());
                        db.save_service_override(&so)?;
                    }
                    created_id = Some(new_id);
                }
                OverrideAction::MoveService {
                    service_id,
                    target_project_id,
                } => {
                    let (_, service) = require_service(&tree, &service_id)?;
                    if let Some(target) = &target_project_id {
                        require_project(&tree, target)?;
                    }
                    let mut so = db.service_override(&service_id)?;
                    so.project_key = target_project_id.filter(|t| t != &service.auto_project_id);
                    db.save_service_override(&so)?;
                }
                OverrideAction::ExcludePath { path } => {
                    let abs = pathkey::absolute(Path::new(path.trim()));
                    let key = path_key(&abs);
                    if !Path::new(path.trim()).is_absolute()
                        || root_containing(&roots, &key).is_none()
                    {
                        return Err(Error::invalid(
                            "OVERRIDE_INVALID",
                            "si possono escludere solo percorsi dentro una radice del workspace",
                        ));
                    }
                    db.insert_exclusion(&key, &abs.display().to_string())?;
                }
                OverrideAction::IncludePath { path } => {
                    let key = path_key(Path::new(path.trim()));
                    if !db.delete_exclusion(&key)? {
                        return Err(Error::not_found(
                            "NODE_NOT_FOUND",
                            format!("{path} non è escluso"),
                        ));
                    }
                    rescan_root = root_containing(&roots, &key);
                }
                OverrideAction::CreateProject { name } => {
                    let name = validate_name(&name)?;
                    created_id = Some(manual_project_id(db.insert_manual_project(&name)?));
                }
                OverrideAction::DeleteProject { project_id } => {
                    let id = parse_manual_project_id(&project_id)
                        .filter(|id| overrides.manual_projects.iter().any(|m| m.id == *id))
                        .ok_or_else(|| {
                            Error::not_found(
                                "NODE_NOT_FOUND",
                                format!("progetto manuale {project_id} non trovato"),
                            )
                        })?;
                    db.delete_manual_project(id, &project_id)?;
                }
                OverrideAction::CreateGroup { name, color } => {
                    let name = validate_name(&name)?;
                    let color = validate_color(color)?;
                    created_id = Some(group_id(db.insert_group(&name, color.as_deref())?));
                }
                OverrideAction::UpdateGroup {
                    group_id: id,
                    name,
                    color,
                    order,
                } => {
                    let id = require_group(&overrides, &id)?;
                    db.update_group(
                        id,
                        &validate_name(&name)?,
                        validate_color(color)?.as_deref(),
                        order,
                    )?;
                }
                OverrideAction::DeleteGroup { group_id: id } => {
                    db.delete_group(require_group(&overrides, &id)?)?;
                }
                OverrideAction::SetProjectGroup {
                    project_id,
                    group_id: group,
                } => {
                    require_project(&tree, &project_id)?;
                    let group = group.map(|g| require_group(&overrides, &g)).transpose()?;
                    let mut po = db.project_override(&project_id)?;
                    po.group_id = group;
                    db.save_project_override(&po)?;
                }
            }
        }
        let tree = self.reload_overrides()?;
        let tree = match rescan_root {
            Some(id) => self.scan_roots(Some(&[id]), TreeChangeReason::Override),
            None => tree,
        };
        Ok(OverrideOutcome { tree, created_id })
    }

    /// Rimuove un override (pulizia degli orfani o annullamento di un'unione).
    ///
    /// # Errors
    ///
    /// Errori del database.
    pub fn remove_override(&self, target: OverrideTarget) -> Result<WorkspaceTree> {
        let mut rescan_root = None;
        {
            let db = lock(&self.inner.db);
            match &target {
                OverrideTarget::Project { project_key } => {
                    db.delete_project_override(project_key)?
                }
                OverrideTarget::Service { repo_key } => db.delete_service_override(repo_key)?,
                OverrideTarget::Exclusion { path_key } => {
                    if db.delete_exclusion(path_key)? {
                        rescan_root = root_containing(&self.roots(), path_key);
                    }
                }
            }
        }
        let tree = self.reload_overrides()?;
        Ok(match rescan_root {
            Some(id) => self.scan_roots(Some(&[id]), TreeChangeReason::Override),
            None => tree,
        })
    }

    fn reload_overrides(&self) -> Result<WorkspaceTree> {
        let overrides = lock(&self.inner.db).load_overrides()?;
        let (tree, event) = {
            let mut state = lock(&self.inner.state);
            state.overrides = overrides;
            let event = self.commit(&mut state, Some(TreeChangeReason::Override));
            (state.tree.clone(), event)
        };
        self.emit(event);
        Ok(tree)
    }

    /// Tutti gli override, con quelli orfani segnalati.
    pub fn overrides(&self) -> OverridesView {
        let state = lock(&self.inner.state);
        let o = &state.overrides;
        OverridesView {
            projects: o
                .projects
                .iter()
                .map(|p| ProjectOverrideView {
                    project_key: p.project_key.clone(),
                    name: p.name.clone(),
                    color: p.color.clone(),
                    icon: p.icon.clone(),
                    group_id: p.group_id.map(group_id),
                    merged_into: p.merged_into.clone(),
                    orphan: state.orphans.projects.get(&p.project_key).copied(),
                })
                .collect(),
            services: o
                .services
                .iter()
                .map(|s| ServiceOverrideView {
                    repo_key: s.repo_key.clone(),
                    project_key: s.project_key.clone(),
                    name: s.name.clone(),
                    orphan: state.orphans.services.get(&s.repo_key).copied(),
                })
                .collect(),
            exclusions: o
                .exclusions
                .iter()
                .map(|e| ExclusionView {
                    path: e.path.clone(),
                    path_key: e.path_key.clone(),
                    orphan: (!Path::new(&e.path).exists()).then_some(OrphanReason::PathMissing),
                })
                .collect(),
        }
    }

    /// URL "apri su GitHub" di un servizio (del branch corrente, se `branch`).
    ///
    /// # Errors
    ///
    /// `NODE_NOT_FOUND` se il servizio non esiste, `GH_NOT_FOUND` se non ha un remote
    /// GitHub.
    pub fn github_url(&self, service_id: &str, branch: bool) -> Result<String> {
        let state = lock(&self.inner.state);
        let (_, service) = require_service(&state.tree, service_id)?;
        let github = service
            .git
            .as_ref()
            .and_then(|g| g.github.as_ref())
            .ok_or_else(|| {
                Error::not_found(
                    "GH_NOT_FOUND",
                    format!("{} non ha un remote GitHub", service.name),
                )
            })?;
        Ok(if branch {
            github
                .branch_url
                .clone()
                .unwrap_or_else(|| github.url.clone())
        } else {
            github.url.clone()
        })
    }

    /// Cartella di un nodo sul disco: il repository di un servizio o la cartella da cui
    /// nasce un progetto automatico. Il percorso viene dall'albero, mai dalla UI.
    ///
    /// # Errors
    ///
    /// `NODE_NOT_FOUND` se il nodo non esiste, `NODE_NO_PATH` per un progetto manuale (non
    /// ha una cartella propria).
    pub fn node_path(&self, id: &str) -> Result<PathBuf> {
        let state = lock(&self.inner.state);
        if let Some((_, service)) = state.tree.service(id) {
            return Ok(PathBuf::from(&service.path));
        }
        let project = require_project(&state.tree, id)?;
        project
            .anchor_path
            .as_ref()
            .map(PathBuf::from)
            .ok_or_else(|| {
                Error::not_found(
                    "NODE_NO_PATH",
                    format!("{} è un progetto manuale senza cartella", project.name),
                )
            })
    }
}

impl ServiceResolver for Workspace {
    fn resolve(&self, node_id: &str) -> Result<ResolvedNode> {
        let state = lock(&self.inner.state);
        let tree = &state.tree;
        let refs = |project: &ProjectNode| -> Vec<ServiceRef> {
            project
                .services
                .iter()
                .map(|s| ServiceRef {
                    id: s.id.clone(),
                    name: s.name.clone(),
                    path: s.path.clone(),
                    project: project.name.clone(),
                })
                .collect()
        };
        if let Some(group) = tree.groups.iter().find(|g| g.id == node_id) {
            return Ok(ResolvedNode {
                label: group.name.clone(),
                services: group
                    .project_ids
                    .iter()
                    .filter_map(|id| tree.project(id))
                    .flat_map(refs)
                    .collect(),
            });
        }
        if let Some(project) = tree.project(node_id) {
            return Ok(ResolvedNode {
                label: project.name.clone(),
                services: refs(project),
            });
        }
        let (project, service) = require_service(tree, node_id)?;
        Ok(ResolvedNode {
            label: service.name.clone(),
            services: vec![ServiceRef {
                id: service.id.clone(),
                name: service.name.clone(),
                path: service.path.clone(),
                project: project.name.clone(),
            }],
        })
    }

    fn docker_services(&self, services: &[ServiceRef]) -> Vec<crate::model::DockerServiceInfo> {
        self.docker_service_infos(services)
    }
}

impl Workspace {
    /// Sovrappone alla salute dei servizi le operazioni in corso e gli errori aperti
    /// (dall'engine) ed emette le variazioni di salute.
    pub fn set_operations(&self, ops: OpsOverlay) {
        let event = {
            let mut state = lock(&self.inner.state);
            if state.ops == ops {
                return;
            }
            state.ops = ops;
            self.commit(&mut state, None)
        };
        self.emit(event);
    }

    /// Rilegge lo stato git dei repository indicati (dopo un'operazione: non si aspetta
    /// il watcher, che potrebbe essere spento).
    pub fn refresh_git(&self, paths: &[String]) {
        let keys: BTreeSet<String> = paths.iter().map(|p| path_key(Path::new(p))).collect();
        if keys.is_empty() {
            return;
        }
        let _scan = lock(&self.inner.scan_lock);
        let mut scans: BTreeMap<u32, RootScan> = {
            let state = lock(&self.inner.state);
            state
                .scans
                .iter()
                .filter(|(_, s)| s.repos.iter().any(|r| keys.contains(&r.key)))
                .map(|(id, s)| (*id, s.clone()))
                .collect()
        };
        if scans.is_empty() {
            return;
        }
        for scan in scans.values_mut() {
            scan.repos
                .par_iter_mut()
                .filter(|r| keys.contains(&r.key))
                .for_each(scan::refresh_git);
        }
        let (event, meta) = {
            let mut state = lock(&self.inner.state);
            for (id, scan) in &scans {
                if state.scans.contains_key(id) {
                    state.scans.insert(*id, scan.clone());
                }
            }
            let event = self.commit(&mut state, None);
            (
                event,
                (
                    state.scanned_at_ms.unwrap_or_else(scan::now_ms),
                    state.scan_duration_ms.unwrap_or(0.0),
                ),
            )
        };
        {
            let db = lock(&self.inner.db);
            for scan in scans.values() {
                if let Err(err) = db.save_scan(scan, meta.0, meta.1) {
                    tracing::warn!(%err, "cache della scansione non aggiornata");
                }
            }
        }
        drop(_scan);
        self.emit(event);
    }
}

/// Servizi in esecuzione → `running`, errori aperti → `error` con il motivo, sessione AI
/// al lavoro → `analyzing` (vince sull'errore che sta analizzando, §4); progetti e gruppi
/// vengono riaggregati.
fn apply_operations(tree: &mut WorkspaceTree, ops: &OpsOverlay) {
    if ops.running.is_empty() && ops.errors.is_empty() && ops.analyzing.is_empty() {
        return;
    }
    for project in &mut tree.projects {
        let mut touched = false;
        for service in &mut project.services {
            let running = ops.running.contains(&service.id);
            let analyzing = ops.analyzing.contains(&service.id);
            let errors = ops.errors.get(&service.id).filter(|e| !e.is_empty());
            if !running && !analyzing && errors.is_none() {
                continue;
            }
            touched = true;
            let health = &mut service.health;
            if running {
                health.state = health.state.worst(Health::Running);
                health.reasons.push(HealthReason::OperationRunning);
            }
            if let Some(errors) = errors {
                health.state = health.state.worst(Health::Error);
                health.open_errors = u32::try_from(errors.len()).unwrap_or(u32::MAX);
                health
                    .reasons
                    .extend(errors.iter().map(|e| HealthReason::OperationFailed {
                        code: e.code.clone(),
                        message: e.message.clone(),
                        job_id: e.job_id.clone(),
                        step_id: e.step_id.clone(),
                    }));
            }
            if analyzing {
                health.state = Health::Analyzing;
                health.reasons.push(HealthReason::AiAnalyzing);
            }
            health.counts = HealthCounts::of(health.state);
        }
        if touched {
            project.health = HealthSummary::aggregate(
                project.services.iter().map(|s| &s.health),
                project.health.reasons.clone(),
            );
        }
    }
    let projects: HashMap<&str, &HealthSummary> = tree
        .projects
        .iter()
        .map(|p| (p.id.as_str(), &p.health))
        .collect();
    for group in &mut tree.groups {
        group.health = HealthSummary::aggregate(
            group
                .project_ids
                .iter()
                .filter_map(|id| projects.get(id.as_str()).copied()),
            group.health.reasons.clone(),
        );
    }
}

fn rebuild(state: &mut State) {
    state.revision = state.revision.wrapping_add(1);
    let out = grouping::build_tree(&state.roots, &state.scans, &state.overrides, state.revision);
    let mut tree = out.tree;
    apply_operations(&mut tree, &state.ops);
    tree.from_cache = state.from_cache;
    tree.scanned_at_ms = state.scanned_at_ms;
    tree.scan_duration_ms = state.scan_duration_ms;
    let missing_exclusions = state
        .overrides
        .exclusions
        .iter()
        .filter(|e| !Path::new(&e.path).exists())
        .count();
    tree.orphan_overrides = tree
        .orphan_overrides
        .saturating_add(u32::try_from(missing_exclusions).unwrap_or(u32::MAX));
    state.tree = tree;
    state.orphans = out.orphans;
}

/// La radice che contiene la chiave.
fn root_containing(roots: &[WorkspaceRoot], key: &str) -> Option<u32> {
    roots
        .iter()
        .find(|r| is_within(key, &path_key(Path::new(&r.path))))
        .map(|r| r.id)
}

fn require_project<'a>(tree: &'a WorkspaceTree, id: &str) -> Result<&'a ProjectNode> {
    tree.project(id)
        .ok_or_else(|| Error::not_found("NODE_NOT_FOUND", format!("progetto {id} non trovato")))
}

fn require_service<'a>(
    tree: &'a WorkspaceTree,
    id: &str,
) -> Result<(&'a ProjectNode, &'a crate::model::ServiceNode)> {
    tree.service(id)
        .ok_or_else(|| Error::not_found("NODE_NOT_FOUND", format!("servizio {id} non trovato")))
}

fn require_group(overrides: &OverrideSet, id: &str) -> Result<u32> {
    parse_group_id(id)
        .filter(|n| overrides.groups.iter().any(|g| g.id == *n))
        .ok_or_else(|| Error::not_found("NODE_NOT_FOUND", format!("gruppo {id} non trovato")))
}

fn validate_options(options: &ScanOptions) -> Result<()> {
    if options.max_depth > MAX_SCAN_DEPTH {
        return Err(Error::invalid(
            "WORKSPACE_ROOT_INVALID",
            format!("la profondità massima è {MAX_SCAN_DEPTH}"),
        ));
    }
    ExcludeMatcher::new(&options.exclude_patterns, &[]).map(|_| ())
}

/// Nome scelto dall'utente: senza spazi ai lati, non vuoto, senza caratteri di controllo.
pub fn validate_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::invalid(
            "OVERRIDE_INVALID",
            "il nome non può essere vuoto",
        ));
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(Error::invalid(
            "OVERRIDE_INVALID",
            format!("il nome supera {MAX_NAME_LEN} caratteri"),
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(Error::invalid(
            "OVERRIDE_INVALID",
            "il nome contiene caratteri non validi",
        ));
    }
    Ok(name.to_owned())
}

fn validate_color(color: Option<String>) -> Result<Option<String>> {
    match color.map(|c| c.trim().to_ascii_lowercase()) {
        None => Ok(None),
        Some(c)
            if c.len() == 7
                && c.starts_with('#')
                && c[1..].chars().all(|x| x.is_ascii_hexdigit()) =>
        {
            Ok(Some(c))
        }
        Some(c) => Err(Error::invalid(
            "OVERRIDE_INVALID",
            format!("colore «{c}» non valido (formato #rrggbb)"),
        )),
    }
}

fn validate_icon(icon: Option<String>) -> Result<Option<String>> {
    match icon.map(|i| i.trim().to_owned()) {
        None => Ok(None),
        Some(i)
            if !i.is_empty()
                && i.len() <= 32
                && i.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') =>
        {
            Ok(Some(i))
        }
        Some(i) => Err(Error::invalid(
            "OVERRIDE_INVALID",
            format!("icona «{i}» non valida"),
        )),
    }
}

// --- Diff tra alberi --------------------------------------------------------------------

/// Copia dell'albero senza i dati che cambiano spesso (stato git e di salute, revisione).
fn structure(tree: &WorkspaceTree) -> WorkspaceTree {
    let mut s = tree.clone();
    s.revision = 0;
    s.from_cache = false;
    s.scanned_at_ms = None;
    s.scan_duration_ms = None;
    for group in &mut s.groups {
        group.health = Default::default();
    }
    for project in &mut s.projects {
        project.health = Default::default();
        for service in &mut project.services {
            service.git = None;
            service.git_error = None;
            service.health = Default::default();
        }
    }
    s
}

/// Evento che descrive il passaggio da `old` a `new` (`None` se nulla è cambiato).
fn diff(old: &WorkspaceTree, new: &WorkspaceTree) -> Option<WorkspaceEvent> {
    if structure(old) != structure(new) {
        return Some(WorkspaceEvent::TreeChanged(TreeChange {
            revision: new.revision,
            reason: TreeChangeReason::Watcher,
        }));
    }
    let old_services: HashMap<&str, _> = old.services().map(|s| (s.id.as_str(), s)).collect();
    let services: Vec<ServiceHealthUpdate> = new
        .services()
        .filter(|s| {
            old_services.get(s.id.as_str()).is_none_or(|o| {
                o.git != s.git || o.git_error != s.git_error || o.health != s.health
            })
        })
        .map(|s| ServiceHealthUpdate {
            id: s.id.clone(),
            git: s.git.clone(),
            git_error: s.git_error.clone(),
            health: s.health.clone(),
        })
        .collect();
    let projects = changed_health(
        old.projects.iter().map(|p| (&p.id, &p.health)),
        new.projects.iter().map(|p| (&p.id, &p.health)),
    );
    let groups = changed_health(
        old.groups.iter().map(|g: &GroupNode| (&g.id, &g.health)),
        new.groups.iter().map(|g| (&g.id, &g.health)),
    );
    if services.is_empty() && projects.is_empty() && groups.is_empty() {
        return None;
    }
    Some(WorkspaceEvent::NodeHealthChanged(HealthChange {
        revision: new.revision,
        services,
        projects,
        groups,
    }))
}

fn changed_health<'a>(
    old: impl Iterator<Item = (&'a String, &'a crate::model::HealthSummary)>,
    new: impl Iterator<Item = (&'a String, &'a crate::model::HealthSummary)>,
) -> Vec<NodeHealthUpdate> {
    let old: HashMap<&String, _> = old.collect();
    new.filter(|(id, h)| old.get(id).is_none_or(|o| o != h))
        .map(|(id, h)| NodeHealthUpdate {
            id: id.clone(),
            health: h.clone(),
        })
        .collect()
}

// --- Piano delle modifiche del watcher ----------------------------------------------------

/// Cosa aggiornare per un lotto di percorsi modificati.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ChangePlan {
    /// Radici di cui rivisitare la struttura (nuove cartelle/repo, compose, config).
    pub structure: BTreeSet<u32>,
    /// Repository di cui rileggere i file Docker/config (e lo stato git).
    pub files: BTreeSet<(u32, String)>,
    /// Repository di cui rileggere solo lo stato git.
    pub git: BTreeSet<(u32, String)>,
    /// File del worktree modificati (fuori da `.git`): lo stato git si rilegge solo se
    /// almeno uno non è ignorato da git ([`ChangePlan::resolve_ignored`]).
    pub worktree: BTreeMap<(u32, String), Vec<PathBuf>>,
}

impl ChangePlan {
    /// Nessun aggiornamento necessario.
    pub fn is_empty(&self) -> bool {
        self.structure.is_empty()
            && self.files.is_empty()
            && self.git.is_empty()
            && self.worktree.is_empty()
    }

    /// Sposta in [`ChangePlan::git`] i repository con modifiche nel worktree non tutte
    /// ignorate; `all_ignored(chiave del repo, percorsi)` decide. I repository già da
    /// rileggere per altri motivi non vengono controllati.
    pub fn resolve_ignored(&mut self, mut all_ignored: impl FnMut(&str, &[PathBuf]) -> bool) {
        for (id, paths) in std::mem::take(&mut self.worktree) {
            let pending = self.structure.contains(&id.0)
                || self.files.contains(&id)
                || self.git.contains(&id);
            if !pending && !all_ignored(&id.1, &paths) {
                self.git.insert(id);
            }
        }
    }

    fn affected_roots(&self) -> BTreeSet<u32> {
        self.structure
            .iter()
            .copied()
            .chain(self.files.iter().map(|(id, _)| *id))
            .chain(self.git.iter().map(|(id, _)| *id))
            .collect()
    }
}

fn is_git_noise(rel: &str) -> bool {
    let first = rel.split('/').next().unwrap_or("");
    watcher::GIT_NOISE_DIRS.contains(&first) || rel.ends_with(".lock") || rel.is_empty()
}

fn components(rel: &str) -> impl Iterator<Item = &str> {
    rel.split('/').filter(|c| !c.is_empty())
}

/// Classifica i percorsi modificati (funzione pura, testabile senza filesystem reale
/// salvo il controllo "è una cartella / esiste ancora").
pub fn plan_changes(
    roots: &[WorkspaceRoot],
    scans: &BTreeMap<u32, RootScan>,
    excluded: &[String],
    paths: &BTreeSet<PathBuf>,
) -> ChangePlan {
    struct RepoRef<'a> {
        root_id: u32,
        key: &'a str,
        git_dirs: Vec<String>,
    }
    let repos: Vec<RepoRef<'_>> = scans
        .iter()
        .flat_map(|(root_id, scan)| {
            scan.repos.iter().map(move |r| RepoRef {
                root_id: *root_id,
                key: &r.key,
                git_dirs: r
                    .git_dirs
                    .iter()
                    .flat_map(|d| [path_key(&d.git_dir), path_key(&d.common_dir)])
                    .collect(),
            })
        })
        .collect();
    struct RootRef<'a> {
        id: u32,
        key: String,
        options: &'a ScanOptions,
        matcher: ExcludeMatcher,
    }
    let root_refs: Vec<RootRef<'_>> = roots
        .iter()
        .map(|r| RootRef {
            id: r.id,
            key: path_key(Path::new(&r.path)),
            options: &r.options,
            matcher: ExcludeMatcher::new(&r.options.exclude_patterns, excluded)
                .unwrap_or_else(|_| ExcludeMatcher::defaults_only()),
        })
        .collect();

    let mut plan = ChangePlan::default();
    for path in paths {
        let key = path_key(path);

        // 1. Dentro una cartella git: cambia lo stato (HEAD, index, refs).
        let mut in_git_dir = false;
        for repo in &repos {
            for dir in &repo.git_dirs {
                if is_within(&key, dir) {
                    in_git_dir = true;
                    let rel = key[dir.len()..].trim_start_matches('/');
                    if !is_git_noise(rel) {
                        plan.git.insert((repo.root_id, repo.key.to_owned()));
                    }
                }
            }
        }
        if in_git_dir {
            continue;
        }

        // 2. Dentro il worktree di un repository (il più interno).
        if let Some(repo) = repos
            .iter()
            .filter(|r| is_within(&key, r.key))
            .max_by_key(|r| r.key.len())
        {
            if key == repo.key {
                plan.structure.insert(repo.root_id);
                continue;
            }
            let rel = &key[repo.key.len()..];
            if components(rel).any(scan::is_default_excluded) {
                continue;
            }
            let name = pathkey::file_name(path);
            if docker::is_dockerfile_name(&name)
                || docker::is_compose_name(&name)
                || pathkey::names_equal(&name, CONFIG_FILE_NAME)
            {
                plan.files.insert((repo.root_id, repo.key.to_owned()));
            } else {
                plan.worktree
                    .entry((repo.root_id, repo.key.to_owned()))
                    .or_default()
                    .push(path.clone());
            }
            continue;
        }

        // 3. Nella struttura di una radice (fuori dai repository).
        if let Some(root) = root_refs.iter().find(|r| is_within(&key, &r.key)) {
            let rel: Vec<&str> = components(&key[root.key.len()..]).collect();
            let name = pathkey::file_name(path);
            let is_marker = pathkey::names_equal(&name, ".git")
                || docker::is_compose_name(&name)
                || pathkey::names_equal(&name, CONFIG_FILE_NAME);
            // La scansione legge le cartelle fino a `max_depth`: più in profondità (es.
            // i dati di un volume Docker) nulla cambia la struttura.
            let limit = root.options.max_depth as usize + usize::from(is_marker);
            if rel.len() > limit || is_structure_excluded(&root.key, &rel, is_marker, &root.matcher)
            {
                continue;
            }
            if is_marker || path.is_dir() || !path.exists() {
                plan.structure.insert(root.id);
            }
        }
    }
    // Una radice da rivisitare rilegge comunque i repository indicati.
    plan
}

/// Il percorso (componenti `rel` relativi alla radice `root_key`) è dentro una cartella
/// che la scansione salta: esclusioni predefinite e pattern/percorsi esclusi dall'utente.
/// Per un file marcatore (`.git`, compose, `archimede.toml`) conta solo la cartella che
/// lo contiene.
fn is_structure_excluded(
    root_key: &str,
    rel: &[&str],
    is_marker: bool,
    matcher: &ExcludeMatcher,
) -> bool {
    let dirs = if is_marker {
        &rel[..rel.len().saturating_sub(1)]
    } else {
        rel
    };
    let mut prefix = String::new();
    dirs.iter().any(|name| {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(name);
        let key = if root_key.ends_with('/') {
            format!("{root_key}{prefix}")
        } else {
            format!("{root_key}/{prefix}")
        };
        matcher.is_excluded(name, &prefix, &key)
    })
}

/// Cartelle da osservare: le radici (ricorsive) e le cartelle git fuori dalle radici.
fn watch_targets(state: &State) -> Vec<WatchTarget> {
    let root_keys: Vec<String> = state
        .roots
        .iter()
        .map(|r| path_key(Path::new(&r.path)))
        .collect();
    let mut targets: Vec<WatchTarget> = state
        .roots
        .iter()
        .filter(|r| Path::new(&r.path).is_dir())
        .map(|r| WatchTarget {
            path: PathBuf::from(&r.path),
            recursive: true,
        })
        .collect();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for dirs in state
        .scans
        .values()
        .flat_map(|s| s.repos.iter())
        .filter_map(|r| r.git_dirs.as_ref())
    {
        for (dir, recursive) in [
            (dirs.git_dir.clone(), false),
            (dirs.common_dir.clone(), false),
            (dirs.common_dir.join("refs"), true),
        ] {
            let key = path_key(&dir);
            if root_keys.iter().any(|r| is_within(&key, r)) || !seen.insert(key) || !dir.is_dir() {
                continue;
            }
            targets.push(WatchTarget {
                path: dir,
                recursive,
            });
        }
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::git::GitDirs;
    use crate::discovery::scan::RepoScan;

    fn setup() -> (
        tempfile::TempDir,
        Vec<WorkspaceRoot>,
        BTreeMap<u32, RootScan>,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        std::fs::create_dir_all(base.join("shop/api/.git")).unwrap();
        std::fs::create_dir_all(base.join("shop/api/src")).unwrap();
        let repo = RepoScan {
            path: base.join("shop/api"),
            key: path_key(&base.join("shop/api")),
            docker_targets: vec![],
            compose_files: vec![],
            config: None,
            git: None,
            git_error: None,
            git_dirs: Some(GitDirs {
                git_dir: base.join("shop/api/.git"),
                common_dir: base.join("shop/api/.git"),
            }),
        };
        let roots = vec![WorkspaceRoot {
            id: 1,
            path: base.display().to_string(),
            options: ScanOptions::default(),
        }];
        let scans = BTreeMap::from([(
            1,
            RootScan {
                root_id: 1,
                root_path: base,
                repos: vec![repo],
                folders: vec![],
                warnings: vec![],
            },
        )]);
        (tmp, roots, scans)
    }

    fn plan(roots: &[WorkspaceRoot], scans: &BTreeMap<u32, RootScan>, rels: &[&str]) -> ChangePlan {
        let base = PathBuf::from(&roots[0].path);
        let paths = rels.iter().map(|r| base.join(r)).collect();
        plan_changes(roots, scans, &[], &paths)
    }

    #[test]
    fn classifies_watcher_paths() {
        let (_tmp, roots, scans) = setup();
        let api = (1, scans[&1].repos[0].key.clone());

        let p = plan(
            &roots,
            &scans,
            &["shop/api/.git/HEAD", "shop/api/.git/objects/ab/cdef"],
        );
        assert_eq!(p.git, BTreeSet::from([api.clone()]));
        assert!(p.structure.is_empty() && p.files.is_empty());

        let p = plan(
            &roots,
            &scans,
            &["shop/api/.git/index.lock", "shop/api/.git/logs/HEAD"],
        );
        assert!(p.is_empty(), "rumore di git ignorato: {p:?}");

        let mut p = plan(&roots, &scans, &["shop/api/src/main.rs"]);
        assert!(p.git.is_empty());
        assert_eq!(
            p.worktree.keys().cloned().collect::<Vec<_>>(),
            vec![api.clone()]
        );
        p.resolve_ignored(|_, _| false);
        assert_eq!(p.git, BTreeSet::from([api.clone()]));
        assert!(p.worktree.is_empty());

        // Solo file ignorati da git: nulla da rileggere.
        let mut p = plan(&roots, &scans, &["shop/api/dist/bundle.js"]);
        p.resolve_ignored(|key, paths| {
            assert_eq!(key, api.1);
            assert!(paths[0].ends_with("bundle.js"));
            true
        });
        assert!(p.is_empty(), "{p:?}");

        // Repository già da rileggere per altri motivi: il controllo non serve.
        let mut p = plan(
            &roots,
            &scans,
            &["shop/api/.git/HEAD", "shop/api/dist/a.js"],
        );
        p.resolve_ignored(|_, _| panic!("controllo inutile"));
        assert_eq!(p.git, BTreeSet::from([api.clone()]));

        let p = plan(
            &roots,
            &scans,
            &[
                "shop/api/node_modules/x/index.js",
                "shop/api/target/debug/a",
            ],
        );
        assert!(p.is_empty(), "cartelle escluse ignorate: {p:?}");

        let p = plan(
            &roots,
            &scans,
            &["shop/api/services/Dockerfile", "shop/api/archimede.toml"],
        );
        assert_eq!(p.files, BTreeSet::from([api]));

        // Nuova cartella / repo / compose nella struttura.
        std::fs::create_dir_all(PathBuf::from(&roots[0].path).join("shop/web")).unwrap();
        let p = plan(&roots, &scans, &["shop/web"]);
        assert_eq!(p.structure, BTreeSet::from([1]));
        let p = plan(&roots, &scans, &["shop/docker-compose.yml"]);
        assert_eq!(p.structure, BTreeSet::from([1]));
        let p = plan(&roots, &scans, &["shop/web/.git"]);
        assert_eq!(p.structure, BTreeSet::from([1]));

        // Oltre la profondità della scansione (es. i dati di un volume Docker) nulla
        // cambia la struttura; un marcatore conta fino a un livello più in basso.
        let p = plan(
            &roots,
            &scans,
            &["kiwi/temporal/postgresql/18/docker/base/1"],
        );
        assert!(p.is_empty(), "troppo in profondità: {p:?}");
        let p = plan(&roots, &scans, &["a/b/c/d/docker-compose.yml"]);
        assert_eq!(p.structure, BTreeSet::from([1]));
        let p = plan(&roots, &scans, &["a/b/c/d/e/docker-compose.yml"]);
        assert!(p.is_empty(), "compose oltre la profondità: {p:?}");
        let p = plan(
            &roots,
            &scans,
            &["shop/node_modules/x", "shop/web/.git/HEAD"],
        );
        assert!(p.is_empty(), "cartelle escluse ignorate: {p:?}");

        // File qualsiasi fuori dai repository: niente da fare.
        std::fs::write(PathBuf::from(&roots[0].path).join("notes.txt"), "x").unwrap();
        assert!(plan(&roots, &scans, &["notes.txt"]).is_empty());
        // Fuori dalle radici: ignorato.
        let outside: BTreeSet<PathBuf> = [std::env::temp_dir().join("elsewhere.txt")].into();
        assert!(plan_changes(&roots, &scans, &[], &outside).is_empty());
    }

    #[test]
    fn user_exclusions_hide_structure_changes() {
        let (_tmp, mut roots, scans) = setup();
        roots[0].options.exclude_patterns = vec!["volumi".into(), "archivio/*".into()];
        let base = PathBuf::from(&roots[0].path);
        let excluded = [path_key(&base.join("vecchi"))];
        let plan = |rels: &[&str]| {
            let paths = rels.iter().map(|r| base.join(r)).collect();
            plan_changes(&roots, &scans, &excluded, &paths)
        };
        assert!(plan(&["volumi/pg", "volumi/pg/docker-compose.yml"]).is_empty());
        assert!(plan(&["archivio/x/nuovo", "vecchi/nuovo"]).is_empty());
        // Il compose direttamente in `archivio` resta visibile (come nella scansione).
        assert_eq!(
            plan(&["archivio/docker-compose.yml"]).structure,
            BTreeSet::from([1])
        );
    }

    #[test]
    fn names_colors_and_icons_are_validated() {
        assert_eq!(validate_name("  Shop ").unwrap(), "Shop");
        assert!(validate_name("   ").is_err());
        assert!(validate_name("a\u{7}b").is_err());
        assert!(validate_name(&"x".repeat(MAX_NAME_LEN + 1)).is_err());
        assert_eq!(
            validate_color(Some("#A0b1C2".into())).unwrap().as_deref(),
            Some("#a0b1c2")
        );
        assert!(validate_color(Some("red".into())).is_err());
        assert_eq!(
            validate_icon(Some("rocket-2".into())).unwrap().as_deref(),
            Some("rocket-2")
        );
        assert!(validate_icon(Some("<svg>".into())).is_err());
    }
}
