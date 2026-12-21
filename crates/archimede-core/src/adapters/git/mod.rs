//! Adapter git: lettura con `gix` (Fase 1), azioni con la CLI `git` di sistema (Fase 3).
//!
//! Principio "API per leggere lo stato, CLI per agire" (§3.1): qui si legge soltanto,
//! senza processi esterni, senza rete (niente fetch) e senza scrivere nel repository.

pub mod cli;
pub mod inspect;

use std::path::{Path, PathBuf};

use gix::bstr::ByteSlice;
use gix::remote::Direction;

use crate::adapters::github;
use crate::model::GitStatus;

/// Limite ai commit contati per ahead/behind: con storie molto divergenti il conteggio
/// si ferma qui invece di percorrere tutta la storia.
pub const AHEAD_BEHIND_LIMIT: usize = 10_000;

/// Cartelle git di un repository (per il watcher).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct GitDirs {
    /// Cartella git del worktree (per un worktree collegato: `.git/worktrees/<nome>`).
    pub git_dir: PathBuf,
    /// Cartella git condivisa (refs, oggetti, config).
    pub common_dir: PathBuf,
}

/// Esito della lettura di un repository.
#[derive(Debug, Clone)]
pub struct GitRead {
    /// Stato letto.
    pub status: GitStatus,
    /// Cartelle git.
    pub dirs: GitDirs,
}

/// Tutti i `paths` (assoluti, dentro il worktree del repository in `repo_path`) sono
/// ignorati da git: non tracciati e coperti da `.gitignore`, `.git/info/exclude` o dalle
/// esclusioni globali. Serve al watcher per non rileggere lo stato quando cambiano solo
/// file ignorati (`dist/`, `.venv/`, log, …). Nel dubbio (repository non apribile,
/// percorso fuori dal worktree) restituisce `false`: lo stato si rilegge.
pub fn all_ignored(repo_path: &Path, paths: &[PathBuf]) -> bool {
    if paths.is_empty() {
        return false;
    }
    let Ok(repo) = gix::open(repo_path) else {
        return false;
    };
    let Some(workdir) = repo.workdir().map(Path::to_path_buf) else {
        return false;
    };
    let Ok(index) = repo.index_or_empty() else {
        return false;
    };
    let Ok(mut excludes) = repo.excludes(
        &index,
        None,
        gix::worktree::stack::state::ignore::Source::WorktreeThenIdMappingIfNotSkipped,
    ) else {
        return false;
    };
    paths.iter().all(|path| {
        let Some(rel) = path
            .strip_prefix(&workdir)
            .or_else(|_| path.strip_prefix(repo_path))
            .ok()
            .filter(|r| !r.as_os_str().is_empty())
        else {
            return false;
        };
        let Ok(rel_bytes) = gix::path::into_bstr(rel) else {
            return false;
        };
        let rel_bytes = gix::path::to_unix_separators_on_windows(rel_bytes);
        // Un file tracciato cambia lo stato anche se un pattern lo coprirebbe.
        if index.entry_by_path(rel_bytes.as_ref()).is_some() {
            return false;
        }
        let is_dir = path.is_dir();
        if is_dir {
            let mut prefix = rel_bytes.clone().into_owned();
            prefix.push(b'/');
            if index
                .prefixed_entries(prefix.as_bstr())
                .is_some_and(|e| !e.is_empty())
            {
                return false;
            }
        }
        let mode = is_dir.then_some(gix::index::entry::Mode::DIR);
        excludes
            .at_entry(rel_bytes.as_ref(), mode)
            .is_ok_and(|platform| platform.is_excluded())
    })
}

/// Legge lo stato git del repository in `path` (cartella con `.git` directory o file).
///
/// # Errors
///
/// Un messaggio leggibile se il repository non è apribile. Le letture parziali che
/// falliscono (es. il calcolo di dirty) finiscono in [`GitStatus::warnings`].
pub fn read_status(path: &Path) -> Result<GitRead, String> {
    let repo = gix::open(path).map_err(|e| format!("repository non apribile: {e}"))?;
    let mut status = GitStatus::default();
    let mut warnings = Vec::new();

    let head = repo
        .head()
        .map_err(|e| format!("HEAD non leggibile: {e}"))?;
    status.unborn = head.is_unborn();
    status.detached = head.is_detached();
    let head_name = head.referent_name().map(ToOwned::to_owned);
    status.branch = head_name
        .as_ref()
        .map(|name| name.shorten().to_str_lossy().into_owned());
    let head_id = repo.head_id().ok().map(gix::Id::detach);
    status.head = head_id.map(|id| id.to_hex().to_string());

    // Upstream e ahead/behind, solo con dati locali.
    if let Some(name) = head_name.as_ref() {
        match repo.branch_remote_tracking_ref_name(name.as_ref(), Direction::Fetch) {
            Some(Ok(tracking)) => {
                status.upstream = Some(tracking.shorten().to_str_lossy().into_owned());
                let upstream_id = repo
                    .try_find_reference(tracking.as_ref())
                    .ok()
                    .flatten()
                    .and_then(|mut r| r.peel_to_id().ok().map(gix::Id::detach));
                if let (Some(local), Some(remote)) = (head_id, upstream_id) {
                    match ahead_behind(&repo, local, remote) {
                        Ok((ahead, behind)) => {
                            status.ahead = Some(ahead);
                            status.behind = Some(behind);
                        }
                        Err(e) => warnings.push(format!("ahead/behind non calcolabile: {e}")),
                    }
                }
            }
            Some(Err(e)) => warnings.push(format!("upstream non leggibile: {e}")),
            None => {}
        }
    }

    match repo.is_dirty() {
        Ok(dirty) => status.dirty = dirty,
        Err(e) => warnings.push(format!("modifiche non calcolabili: {e}")),
    }

    status.remote_url = remote_url(&repo);
    status.github = status
        .remote_url
        .as_deref()
        .and_then(|url| github::github_repo(url, status.branch.as_deref()));
    status.linked_worktree = repo.git_dir() != repo.common_dir();
    status.warnings = warnings;

    Ok(GitRead {
        status,
        dirs: GitDirs {
            git_dir: repo.git_dir().to_path_buf(),
            common_dir: repo.common_dir().to_path_buf(),
        },
    })
}

/// URL del remote `origin` (o dell'unico remote, se ce n'è uno solo), senza credenziali.
fn remote_url(repo: &gix::Repository) -> Option<String> {
    let names = repo.remote_names();
    let name = if names.iter().any(|n| n.to_str_lossy() == "origin") {
        "origin".to_owned()
    } else if names.len() == 1 {
        names.iter().next()?.to_str_lossy().into_owned()
    } else {
        return None;
    };
    let remote = repo.find_remote(name.as_str()).ok()?;
    let url = remote.url(Direction::Fetch)?;
    Some(github::sanitize_remote_url(
        &url.to_bstring().to_str_lossy(),
    ))
}

/// Ahead/behind di HEAD rispetto a un riferimento (es. `refs/remotes/origin/main`), con i
/// soli dati locali. `Ok(None)` se il riferimento o HEAD non esistono.
///
/// # Errors
///
/// Un messaggio leggibile se il repository non è apribile o il calcolo fallisce.
pub fn ahead_behind_ref(path: &Path, reference: &str) -> Result<Option<(u32, u32)>, String> {
    let repo = gix::open(path).map_err(|e| format!("repository non apribile: {e}"))?;
    let Ok(head) = repo.head_id() else {
        return Ok(None);
    };
    let target = repo
        .try_find_reference(reference)
        .map_err(|e| e.to_string())?
        .map(|mut r| r.peel_to_id().map(gix::Id::detach))
        .transpose()
        .map_err(|e| e.to_string())?;
    match target {
        Some(target) => ahead_behind(&repo, head.detach(), target).map(Some),
        None => Ok(None),
    }
}

/// Commit raggiungibili da `local` ma non da `upstream` (ahead) e viceversa (behind).
fn ahead_behind(
    repo: &gix::Repository,
    local: gix::ObjectId,
    upstream: gix::ObjectId,
) -> Result<(u32, u32), String> {
    if local == upstream {
        return Ok((0, 0));
    }
    let count = |tip: gix::ObjectId, hidden: gix::ObjectId| -> Result<u32, String> {
        let walk = repo
            .rev_walk([tip])
            .with_hidden([hidden])
            .all()
            .map_err(|e| e.to_string())?;
        let mut n = 0u32;
        for info in walk.take(AHEAD_BEHIND_LIMIT) {
            info.map_err(|e| e.to_string())?;
            n += 1;
        }
        Ok(n)
    };
    Ok((count(local, upstream)?, count(upstream, local)?))
}
