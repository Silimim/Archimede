//! Scansione delle radici del workspace (§5.1).
//!
//! 1. Si visita l'albero fino alla profondità configurata, saltando le esclusioni
//!    predefinite, i pattern dell'utente e i percorsi esclusi dall'utente.
//! 2. Una cartella con `.git` (directory o file) è un repository: non si scende oltre,
//!    salvo l'opzione "rileva repository annidati".
//! 3. Per ogni repository, in parallelo: target Docker, `archimede.toml`, stato git.
//!
//! Il risultato ([`RootScan`]) è serializzabile: è anche la cache dell'avvio rapido.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::config::{self, ConfigFile};
use super::docker::{self, ComposeFile};
use super::pathkey;
use crate::adapters::git::{self, GitDirs};
use crate::model::{DockerTarget, GitStatus, WorkspaceRoot};
use crate::{Error, Result};

/// Cartelle sempre escluse dalla scansione (§5.1).
pub const DEFAULT_EXCLUDES: &[&str] =
    &["node_modules", "target", ".venv", "dist", "build", "vendor"];

/// Profondità massima, dentro un repository, della ricerca di Dockerfile e compose.
pub const REPO_INNER_DEPTH: u32 = 4;

/// Risultato della scansione di una radice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootScan {
    /// Radice scansionata.
    pub root_id: u32,
    /// Percorso della radice.
    pub root_path: PathBuf,
    /// Repository trovati, in ordine di percorso.
    pub repos: Vec<RepoScan>,
    /// Cartelle non-repository con file compose o `archimede.toml`.
    pub folders: Vec<FolderScan>,
    /// Problemi non bloccanti (cartelle illeggibili, pattern non validi…).
    pub warnings: Vec<String>,
}

/// Un repository trovato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoScan {
    /// Percorso del repository.
    pub path: PathBuf,
    /// Path normalizzato.
    pub key: String,
    /// Dockerfile trovati e servizi compose del repository.
    pub docker_targets: Vec<DockerTarget>,
    /// File compose del repository (per i nomi dei servizi).
    pub compose_files: Vec<ComposeFile>,
    /// `archimede.toml` del repository.
    pub config: Option<ConfigFile>,
    /// Stato git.
    pub git: Option<GitStatus>,
    /// Errore di lettura git.
    pub git_error: Option<String>,
    /// Cartelle git (per il watcher).
    pub git_dirs: Option<GitDirs>,
}

/// Una cartella (non repository) con file compose o `archimede.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderScan {
    /// Percorso.
    pub path: PathBuf,
    /// Path normalizzato.
    pub key: String,
    /// File compose validi.
    pub compose_files: Vec<ComposeFile>,
    /// File compose non interpretabili (percorso, errore).
    pub compose_errors: Vec<(String, String)>,
    /// `archimede.toml`.
    pub config: Option<ConfigFile>,
}

/// Millisecondi dall'epoca Unix.
pub fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// Esclusioni applicate durante la visita.
#[derive(Debug, Clone)]
pub struct ExcludeMatcher {
    globs: GlobSet,
    excluded_keys: Vec<String>,
}

impl ExcludeMatcher {
    /// Compila i pattern dell'utente e le esclusioni per percorso (chiavi normalizzate).
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] (`SCAN_PATTERN_INVALID`) se un pattern non è un glob valido.
    pub fn new(patterns: &[String], excluded_keys: &[String]) -> Result<Self> {
        let mut builder = GlobSetBuilder::new();
        for pattern in patterns {
            let glob = GlobBuilder::new(pattern.trim())
                .case_insensitive(pathkey::CASE_INSENSITIVE)
                .literal_separator(true)
                .build()
                .map_err(|e| {
                    Error::invalid(
                        "SCAN_PATTERN_INVALID",
                        format!("pattern «{pattern}» non valido: {e}"),
                    )
                })?;
            builder.add(glob);
        }
        let globs = builder
            .build()
            .map_err(|e| Error::invalid("SCAN_PATTERN_INVALID", e.to_string()))?;
        Ok(Self {
            globs,
            excluded_keys: excluded_keys.to_vec(),
        })
    }

    /// Nessuna esclusione oltre a quelle predefinite.
    pub fn defaults_only() -> Self {
        Self {
            globs: GlobSet::empty(),
            excluded_keys: Vec::new(),
        }
    }

    /// La cartella `name` (percorso relativo alla radice `rel`, chiave `key`) va saltata.
    pub fn is_excluded(&self, name: &str, rel: &str, key: &str) -> bool {
        is_default_excluded(name)
            || self.globs.is_match(name)
            || self.globs.is_match(rel)
            || self.is_path_excluded(key)
    }

    /// La chiave è un percorso escluso dall'utente o si trova dentro uno di essi.
    pub fn is_path_excluded(&self, key: &str) -> bool {
        self.excluded_keys
            .iter()
            .any(|e| pathkey::is_within(key, e))
    }
}

/// Il nome è tra le esclusioni predefinite (o è `.git`).
pub fn is_default_excluded(name: &str) -> bool {
    pathkey::names_equal(name, ".git")
        || DEFAULT_EXCLUDES
            .iter()
            .any(|d| pathkey::names_equal(name, d))
}

/// La cartella contiene `.git` (directory, oppure file per worktree e submodule).
pub fn has_git_marker(dir: &Path) -> bool {
    fs::symlink_metadata(dir.join(".git")).is_ok_and(|m| m.is_dir() || m.is_file())
}

/// Struttura di una radice: dove sono i repository e le cartelle con compose/config.
#[derive(Debug, Default)]
pub struct Layout {
    /// Repository trovati.
    pub repos: Vec<PathBuf>,
    /// Cartelle con compose o `archimede.toml`.
    pub folders: Vec<FolderScan>,
    /// Problemi non bloccanti.
    pub warnings: Vec<String>,
}

/// Visita la radice e ne restituisce la struttura, senza leggere i repository.
pub fn walk_layout(
    root: &Path,
    max_depth: u32,
    nested_repos: bool,
    matcher: &ExcludeMatcher,
) -> Layout {
    let mut layout = Layout::default();
    if !root.is_dir() {
        layout.warnings.push(format!(
            "la radice {} non esiste o non è una cartella",
            root.display()
        ));
        return layout;
    }
    walk_dir(root, root, 0, max_depth, nested_repos, matcher, &mut layout);
    layout.repos.sort();
    layout.folders.sort_by(|a, b| a.key.cmp(&b.key));
    layout
}

fn walk_dir(
    root: &Path,
    dir: &Path,
    depth: u32,
    max_depth: u32,
    nested_repos: bool,
    matcher: &ExcludeMatcher,
    layout: &mut Layout,
) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            layout
                .warnings
                .push(format!("cartella non leggibile {}: {e}", dir.display()));
            return;
        }
    };
    let mut subdirs = Vec::new();
    let mut is_repo = false;
    let mut compose_paths = Vec::new();
    let mut has_config = false;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if pathkey::names_equal(&name, ".git") {
            is_repo |= file_type.is_dir() || file_type.is_file();
        } else if file_type.is_dir() {
            subdirs.push((name, entry.path()));
        } else if file_type.is_file() {
            if docker::is_compose_name(&name) {
                compose_paths.push(entry.path());
            } else if pathkey::names_equal(&name, config::CONFIG_FILE_NAME) {
                has_config = true;
            }
        }
        // I link simbolici (e le junction) non vengono seguiti: niente cicli.
    }

    if is_repo {
        layout.repos.push(dir.to_path_buf());
        if !nested_repos {
            return;
        }
    } else if !compose_paths.is_empty() || has_config {
        layout
            .folders
            .push(scan_folder(dir, compose_paths, has_config));
    }

    if depth >= max_depth {
        return;
    }
    subdirs.sort();
    for (name, path) in subdirs {
        let key = pathkey::path_key(&path);
        let rel = pathkey::relative(root, &path).unwrap_or_else(|| name.clone());
        if matcher.is_excluded(&name, &rel, &key) {
            continue;
        }
        walk_dir(
            root,
            &path,
            depth + 1,
            max_depth,
            nested_repos,
            matcher,
            layout,
        );
    }
}

fn scan_folder(dir: &Path, compose_paths: Vec<PathBuf>, has_config: bool) -> FolderScan {
    let mut compose_files = Vec::new();
    let mut compose_errors = Vec::new();
    let mut compose_paths = compose_paths;
    compose_paths.sort();
    for path in compose_paths {
        match docker::read_compose(&path) {
            Ok(file) => compose_files.push(file),
            Err(e) => compose_errors.push((path.display().to_string(), e)),
        }
    }
    FolderScan {
        path: dir.to_path_buf(),
        key: pathkey::path_key(dir),
        compose_files,
        compose_errors,
        config: if has_config {
            config::read_config(dir)
        } else {
            None
        },
    }
}

/// Scansiona un repository: target Docker, compose, `archimede.toml` e stato git.
pub fn scan_repo(path: &Path, matcher: &ExcludeMatcher) -> RepoScan {
    let mut repo = RepoScan {
        path: path.to_path_buf(),
        key: pathkey::path_key(path),
        docker_targets: Vec::new(),
        compose_files: Vec::new(),
        config: config::read_config(path),
        git: None,
        git_error: None,
        git_dirs: None,
    };
    scan_repo_files(&mut repo, matcher);
    refresh_git(&mut repo);
    repo
}

/// Ricalcola target Docker, compose e `archimede.toml` di un repository.
pub fn scan_repo_files(repo: &mut RepoScan, matcher: &ExcludeMatcher) {
    let mut dockerfiles = Vec::new();
    let mut compose_paths = Vec::new();
    find_docker_files(
        &repo.path,
        &repo.path,
        0,
        matcher,
        &mut dockerfiles,
        &mut compose_paths,
    );
    dockerfiles.sort();
    compose_paths.sort();

    let mut targets: Vec<DockerTarget> = dockerfiles
        .iter()
        .filter_map(|f| docker::dockerfile_target(&repo.path, f))
        .collect();
    let mut compose_files = Vec::new();
    for path in compose_paths {
        match docker::read_compose(&path) {
            Ok(file) => {
                targets.extend(
                    file.services
                        .iter()
                        .filter_map(|s| docker::compose_target(&repo.path, &file, s)),
                );
                compose_files.push(file);
            }
            Err(e) => tracing::debug!(path = %path.display(), error = %e, "file compose ignorato"),
        }
    }
    repo.docker_targets = docker::merge_targets(targets);
    repo.compose_files = compose_files;
    repo.config = config::read_config(&repo.path);
}

fn find_docker_files(
    repo: &Path,
    dir: &Path,
    depth: u32,
    matcher: &ExcludeMatcher,
    dockerfiles: &mut Vec<PathBuf>,
    compose: &mut Vec<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if file_type.is_file() {
            if docker::is_dockerfile_name(&name) {
                dockerfiles.push(entry.path());
            } else if docker::is_compose_name(&name) {
                compose.push(entry.path());
            }
        } else if file_type.is_dir() && depth < REPO_INNER_DEPTH {
            // Le cartelle nascoste (.devcontainer, .github, .idea…) non contengono
            // immagini da pubblicare; i repository annidati sono servizi a sé.
            if name.starts_with('.') || is_default_excluded(&name) {
                continue;
            }
            let path = entry.path();
            let rel = pathkey::relative(repo, &path).unwrap_or_else(|| name.clone());
            if matcher.is_excluded(&name, &rel, &pathkey::path_key(&path)) || has_git_marker(&path)
            {
                continue;
            }
            find_docker_files(repo, &path, depth + 1, matcher, dockerfiles, compose);
        }
    }
}

/// Rilegge lo stato git di un repository.
pub fn refresh_git(repo: &mut RepoScan) {
    match git::read_status(&repo.path) {
        Ok(read) => {
            repo.git = Some(read.status);
            repo.git_error = None;
            repo.git_dirs = Some(read.dirs);
        }
        Err(e) => {
            repo.git = None;
            repo.git_error = Some(e);
        }
    }
}

/// Scansione completa di una radice.
///
/// `excluded_keys` sono i percorsi esclusi dall'utente (chiavi normalizzate).
pub fn scan_root(root: &WorkspaceRoot, excluded_keys: &[String]) -> RootScan {
    rescan_root(root, excluded_keys, None, &BTreeSet::new())
}

/// Scansione incrementale: la struttura viene rivisitata, ma i repository già noti in
/// `previous` sono riusati così come sono, salvo quelli in `force` (chiavi) che vengono
/// riletti. Con `previous = None` è una scansione completa.
pub fn rescan_root(
    root: &WorkspaceRoot,
    excluded_keys: &[String],
    previous: Option<&RootScan>,
    force: &BTreeSet<String>,
) -> RootScan {
    let started = Instant::now();
    let root_path = PathBuf::from(&root.path);
    let mut warnings = Vec::new();
    let matcher = ExcludeMatcher::new(&root.options.exclude_patterns, excluded_keys)
        .unwrap_or_else(|e| {
            warnings.push(e.to_string());
            ExcludeMatcher::new(&[], excluded_keys)
                .unwrap_or_else(|_| ExcludeMatcher::defaults_only())
        });
    let layout = walk_layout(
        &root_path,
        root.options.max_depth,
        root.options.nested_repos,
        &matcher,
    );
    warnings.extend(layout.warnings);

    let known: HashMap<&str, &RepoScan> = previous
        .map(|p| p.repos.iter().map(|r| (r.key.as_str(), r)).collect())
        .unwrap_or_default();
    let repos: Vec<RepoScan> = layout
        .repos
        .par_iter()
        .map(|path| {
            let key = pathkey::path_key(path);
            match known.get(key.as_str()) {
                Some(existing) if !force.contains(&key) => (*existing).clone(),
                _ => scan_repo(path, &matcher),
            }
        })
        .collect();

    tracing::debug!(
        root = %root.path,
        repos = repos.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "radice scansionata"
    );
    RootScan {
        root_id: root.id,
        root_path,
        repos,
        folders: layout.folders,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mkdirs(base: &Path, dirs: &[&str]) {
        for d in dirs {
            fs::create_dir_all(base.join(d)).unwrap();
        }
    }

    fn root(path: &Path, options: crate::model::ScanOptions) -> WorkspaceRoot {
        WorkspaceRoot {
            id: 1,
            path: path.display().to_string(),
            options,
        }
    }

    fn rels(base: &Path, paths: &[PathBuf]) -> Vec<String> {
        paths
            .iter()
            .map(|p| pathkey::relative(base, p).unwrap())
            .collect()
    }

    #[test]
    fn walk_finds_repos_and_respects_exclusions() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        mkdirs(
            base,
            &[
                "shop/api/.git",
                "shop/web/.git",
                "shop/web/packages/inner/.git",
                "blog/.git",
                "node_modules/pkg/.git",
                "deep/a/b/c/d/.git",
                "deep/a/b/c/.git",
                "archive/old/.git",
            ],
        );
        // Worktree: `.git` è un file.
        mkdirs(base, &["wt"]);
        fs::write(base.join("wt/.git"), "gitdir: /elsewhere\n").unwrap();

        let matcher = ExcludeMatcher::new(&["archive".into()], &[]).unwrap();
        let layout = walk_layout(base, 4, false, &matcher);
        assert_eq!(
            rels(base, &layout.repos),
            ["blog", "deep/a/b/c", "shop/api", "shop/web", "wt"]
        );

        // Con profondità 3 il repo a profondità 4 non viene raggiunto.
        let layout = walk_layout(base, 3, false, &matcher);
        assert!(!rels(base, &layout.repos).contains(&"deep/a/b/c".to_owned()));

        // Repository annidati su richiesta.
        let layout = walk_layout(base, 6, true, &ExcludeMatcher::defaults_only());
        let found = rels(base, &layout.repos);
        assert!(found.contains(&"shop/web/packages/inner".to_owned()));
        assert!(found.contains(&"deep/a/b/c/d".to_owned()));
        assert!(found.contains(&"archive/old".to_owned()));
        assert!(!found.iter().any(|r| r.starts_with("node_modules")));
    }

    #[test]
    fn path_exclusions_and_relative_patterns() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        mkdirs(
            base,
            &["clients/acme/.git", "clients/legacy/x/.git", "tools/.git"],
        );
        let excluded = vec![pathkey::path_key(&base.join("tools"))];
        let matcher = ExcludeMatcher::new(&["clients/legacy".into()], &excluded).unwrap();
        let layout = walk_layout(base, 4, false, &matcher);
        assert_eq!(rels(base, &layout.repos), ["clients/acme"]);
    }

    #[test]
    fn invalid_pattern_is_reported() {
        let err = ExcludeMatcher::new(&["a[".into()], &[]).unwrap_err();
        assert_eq!(err.code(), "SCAN_PATTERN_INVALID");
    }

    #[test]
    fn missing_root_is_a_warning() {
        let tmp = tempfile::tempdir().unwrap();
        let scan = scan_root(&root(&tmp.path().join("nope"), Default::default()), &[]);
        assert!(scan.repos.is_empty());
        assert_eq!(scan.warnings.len(), 1);
    }

    #[test]
    fn folders_with_compose_or_config_are_recorded() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        mkdirs(base, &["shop/api/.git", "shop/web/.git", "plain"]);
        fs::write(
            base.join("shop/docker-compose.yml"),
            "services:\n  api:\n    build: ./api\n",
        )
        .unwrap();
        fs::write(
            base.join("shop/archimede.toml"),
            "[project]\nname = \"Shop\"\n",
        )
        .unwrap();
        fs::write(base.join("plain/notes.txt"), "x").unwrap();
        let layout = walk_layout(base, 4, false, &ExcludeMatcher::defaults_only());
        assert_eq!(layout.folders.len(), 1);
        let shop = &layout.folders[0];
        assert_eq!(shop.compose_files[0].services[0].name, "api");
        assert!(shop.config.as_ref().unwrap().config().is_some());
    }

    #[test]
    fn repo_files_find_dockerfiles_but_skip_noise() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("mono");
        mkdirs(
            &repo,
            &[
                ".git",
                "services/api",
                "services/web/docker",
                "node_modules/x",
                ".devcontainer",
                "libs/sub/.git",
            ],
        );
        for f in [
            "Dockerfile",
            "services/api/Dockerfile",
            "services/web/docker/web.Dockerfile",
            "node_modules/x/Dockerfile",
            ".devcontainer/Dockerfile",
            "libs/sub/Dockerfile",
            "Dockerfile.dockerignore",
        ] {
            fs::write(repo.join(f), "FROM scratch\n").unwrap();
        }
        let mut scan = RepoScan {
            path: repo.clone(),
            key: pathkey::path_key(&repo),
            docker_targets: Vec::new(),
            compose_files: Vec::new(),
            config: None,
            git: None,
            git_error: None,
            git_dirs: None,
        };
        scan_repo_files(&mut scan, &ExcludeMatcher::defaults_only());
        let files: Vec<_> = scan
            .docker_targets
            .iter()
            .map(|t| t.dockerfile.as_str())
            .collect();
        assert_eq!(
            files,
            [
                "Dockerfile",
                "services/api/Dockerfile",
                "services/web/docker/web.Dockerfile"
            ]
        );
    }
}
