//! Ispezione di un repository per i controlli preliminari (§8.2) e il dialog dei branch
//! (§7.1): solo lettura con gix, nessun processo, nessuna rete.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gix::bstr::ByteSlice;
use gix::remote::Direction;

/// Operazione git lasciata a metà nel repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InProgress {
    /// Merge (`MERGE_HEAD`).
    Merge,
    /// Rebase (`rebase-merge/`, `rebase-apply/`).
    Rebase,
    /// Cherry-pick (`CHERRY_PICK_HEAD`).
    CherryPick,
    /// Revert (`REVERT_HEAD`).
    Revert,
}

impl InProgress {
    /// Nome leggibile.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
        }
    }
}

/// Branch remoto (`<remote>/<branch>`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RemoteBranch {
    /// Nome del remote.
    pub remote: String,
    /// Nome del branch sul remote.
    pub branch: String,
}

/// Stato di un repository rilevante per le azioni git.
#[derive(Debug, Clone)]
pub struct RepoInspection {
    /// Cartella git del worktree (dove stanno `index` e `index.lock`).
    pub git_dir: PathBuf,
    /// Branch corrente.
    pub branch: Option<String>,
    /// HEAD (esadecimale).
    pub head: Option<String>,
    /// HEAD staccato.
    pub detached: bool,
    /// Branch senza commit.
    pub unborn: bool,
    /// Modifiche non committate su file tracciati (o il motivo per cui non si sa).
    pub dirty: Result<bool, String>,
    /// Operazione lasciata a metà.
    pub in_progress: Option<InProgress>,
    /// `index.lock` presente, con la sua data di modifica.
    pub index_lock: Option<(PathBuf, Option<SystemTime>)>,
    /// Remote configurati.
    pub remotes: Vec<String>,
    /// Upstream del branch corrente (es. `origin/main`), se configurato.
    pub upstream: Option<String>,
    /// Branch locali.
    pub local_branches: Vec<String>,
    /// Branch remoti (senza `HEAD`).
    pub remote_branches: Vec<RemoteBranch>,
    /// Punto di partenza per "crea da branch di default" (`origin/main`, `main`…).
    pub default_branch: Option<String>,
}

impl RepoInspection {
    /// Il branch esiste in locale.
    pub fn has_local(&self, branch: &str) -> bool {
        self.local_branches.iter().any(|b| b == branch)
    }

    /// Remote su cui esiste il branch (preferendo `origin`).
    pub fn remote_with(&self, branch: &str) -> Option<&str> {
        let candidates = || self.remote_branches.iter().filter(|r| r.branch == branch);
        candidates()
            .find(|r| r.remote == "origin")
            .or_else(|| candidates().next())
            .map(|r| r.remote.as_str())
    }
}

/// Percorso di `index.lock` di un repository (anche per i worktree collegati).
///
/// # Errors
///
/// Se il repository non è apribile.
pub fn index_lock_path(path: &Path) -> Result<PathBuf, String> {
    let repo = gix::open(path).map_err(|e| format!("repository non apribile: {e}"))?;
    Ok(repo.git_dir().join("index.lock"))
}

/// Ispeziona il repository in `path`.
///
/// # Errors
///
/// Un messaggio leggibile se il percorso non esiste o non è un repository apribile.
pub fn inspect(path: &Path) -> Result<RepoInspection, String> {
    if !path.is_dir() {
        return Err(format!("la cartella {} non esiste più", path.display()));
    }
    let repo = gix::open(path).map_err(|e| format!("repository non apribile: {e}"))?;
    let git_dir = repo.git_dir().to_path_buf();

    let head = repo
        .head()
        .map_err(|e| format!("HEAD non leggibile: {e}"))?;
    let unborn = head.is_unborn();
    let detached = head.is_detached();
    let head_name = head.referent_name().map(ToOwned::to_owned);
    let branch = head_name
        .as_ref()
        .map(|n| n.shorten().to_str_lossy().into_owned());
    let head_id = repo
        .head_id()
        .ok()
        .map(|id| id.detach().to_hex().to_string());

    let upstream = head_name.as_ref().and_then(|name| {
        match repo.branch_remote_tracking_ref_name(name.as_ref(), Direction::Fetch) {
            Some(Ok(tracking)) => Some(tracking.shorten().to_str_lossy().into_owned()),
            _ => None,
        }
    });

    let remotes: Vec<String> = repo
        .remote_names()
        .iter()
        .map(|n| n.to_str_lossy().into_owned())
        .collect();

    let mut local_branches = Vec::new();
    let mut remote_branches = Vec::new();
    if let Ok(platform) = repo.references() {
        if let Ok(iter) = platform.local_branches() {
            for reference in iter.flatten() {
                local_branches.push(reference.name().shorten().to_str_lossy().into_owned());
            }
        }
        if let Ok(iter) = platform.remote_branches() {
            for reference in iter.flatten() {
                let short = reference.name().shorten().to_str_lossy().into_owned();
                if let Some(rb) = split_remote(&short, &remotes)
                    && rb.branch != "HEAD"
                {
                    remote_branches.push(rb);
                }
            }
        }
    }
    local_branches.sort();
    remote_branches.sort();

    let default_branch = default_branch(&repo, &remotes, &local_branches);

    let dirty = repo.is_dirty().map_err(|e| e.to_string());
    let in_progress = in_progress(&git_dir);
    let lock = git_dir.join("index.lock");
    let index_lock = lock.exists().then(|| {
        let modified = std::fs::metadata(&lock).and_then(|m| m.modified()).ok();
        (lock, modified)
    });

    Ok(RepoInspection {
        git_dir,
        branch,
        head: head_id,
        detached,
        unborn,
        dirty,
        in_progress,
        index_lock,
        remotes,
        upstream,
        local_branches,
        remote_branches,
        default_branch,
    })
}

/// File da committare (preflight del push con commit).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkingChanges {
    /// File tracciati modificati, eliminati o già nell'index.
    pub tracked: Vec<String>,
    /// File non tracciati (non ignorati).
    pub untracked: Vec<String>,
}

impl WorkingChanges {
    /// Nessuna modifica da committare con questa scelta sui non tracciati.
    pub fn is_empty(&self, include_untracked: bool) -> bool {
        self.tracked.is_empty() && (!include_untracked || self.untracked.is_empty())
    }
}

/// Modifiche del working tree e dell'index rispetto a HEAD, con i file non tracciati uno
/// per uno (`is_dirty` di gix non li considera). Solo lettura, nessun processo.
///
/// # Errors
///
/// Repository non apribile o status non calcolabile.
pub fn working_changes(path: &Path) -> Result<WorkingChanges, String> {
    use gix::status::index_worktree::iter::Summary;
    use std::collections::BTreeSet;

    let repo = gix::open(path).map_err(|e| e.to_string())?;
    let iter = repo
        .status(gix::progress::Discard)
        .map_err(|e| e.to_string())?
        .untracked_files(gix::status::UntrackedFiles::Files)
        .into_iter(Vec::new())
        .map_err(|e| e.to_string())?;
    let mut tracked = BTreeSet::new();
    let mut staged = BTreeSet::new();
    let mut untracked = BTreeSet::new();
    for item in iter {
        match item.map_err(|e| e.to_string())? {
            gix::status::Item::IndexWorktree(item) => {
                let path = item.rela_path().to_str_lossy().into_owned();
                match item.summary() {
                    Some(Summary::Added) => {
                        untracked.insert(path);
                    }
                    Some(_) => {
                        tracked.insert(path);
                    }
                    None => {}
                }
            }
            gix::status::Item::TreeIndex(change) => {
                staged.insert(change.location().to_str_lossy().into_owned());
            }
        }
    }
    // Un file in stage e poi riportato com'era in HEAD nel working tree: `git add` annulla
    // la differenza, quindi non è una modifica da committare.
    let both: Vec<String> = staged.intersection(&tracked).cloned().collect();
    if !both.is_empty() {
        let head = repo.head_tree().ok();
        if let Ok((mut pipeline, index)) = repo.filter_pipeline(None) {
            for path in both {
                if matches_head(&repo, &mut pipeline, &index, head.as_ref(), &path) {
                    staged.remove(&path);
                    tracked.remove(&path);
                }
            }
        }
    }
    tracked.extend(staged);
    untracked.retain(|p| !tracked.contains(p));
    Ok(WorkingChanges {
        tracked: tracked.into_iter().collect(),
        untracked: untracked.into_iter().collect(),
    })
}

/// Il file nel working tree coincide con quello in HEAD, letto come lo leggerebbe
/// `git add` (filtri di fine riga e simili). Nel dubbio no: resta una modifica.
fn matches_head(
    repo: &gix::Repository,
    pipeline: &mut gix::filter::Pipeline<'_>,
    index: &gix::index::State,
    head: Option<&gix::Tree<'_>>,
    rela: &str,
) -> bool {
    use gix::filter::plumbing::pipeline::convert::ToGitOutcome;
    use std::io::Read as _;

    let entry = match head.map(|tree| tree.lookup_entry_by_path(rela)) {
        None => None,
        Some(Ok(entry)) => entry,
        Some(Err(_)) => return false,
    };
    let Some(workdir) = repo.workdir() else {
        return false;
    };
    let full = workdir.join(rela);
    let meta = match std::fs::symlink_metadata(&full) {
        Ok(meta) => meta,
        // Aggiunto in stage e poi cancellato: con `git add` sparisce anche dall'indice.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return entry.is_none(),
        Err(_) => return false,
    };
    let Some(entry) = entry else {
        return false;
    };
    if !meta.file_type().is_file() || !entry.mode().is_blob() {
        return false;
    }
    // Con `core.filemode` anche il bit di esecuzione conta: `git add` lo metterebbe in stage.
    let filemode = repo
        .config_snapshot()
        .boolean("core.filemode")
        .unwrap_or(cfg!(unix));
    if filemode && entry.mode().is_executable() != is_executable(&meta) {
        return false;
    }
    let Ok(file) = std::fs::File::open(&full) else {
        return false;
    };
    let mut data = Vec::new();
    let read = match pipeline.convert_to_git(file, Path::new(rela), index) {
        Ok(ToGitOutcome::Unchanged(mut r)) => r.read_to_end(&mut data).is_ok(),
        Ok(ToGitOutcome::Process(mut r)) => r.read_to_end(&mut data).is_ok(),
        Ok(ToGitOutcome::Buffer(buf)) => {
            data.extend_from_slice(buf);
            true
        }
        Err(_) => false,
    };
    read && gix::objs::compute_hash(repo.object_hash(), gix::objs::Kind::Blob, &data)
        .is_ok_and(|id| id == entry.object_id())
}

#[cfg(unix)]
fn is_executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_meta: &std::fs::Metadata) -> bool {
    false
}

/// `origin/feature/x` → remote `origin`, branch `feature/x` (il remote più lungo che
/// fa da prefisso, perché anche i nomi dei remote possono contenere `/`).
fn split_remote(short: &str, remotes: &[String]) -> Option<RemoteBranch> {
    remotes
        .iter()
        .filter(|r| {
            short.len() > r.len() + 1
                && short.starts_with(r.as_str())
                && short.as_bytes()[r.len()] == b'/'
        })
        .max_by_key(|r| r.len())
        .map(|r| RemoteBranch {
            remote: r.clone(),
            branch: short[r.len() + 1..].to_owned(),
        })
}

fn default_branch(repo: &gix::Repository, remotes: &[String], local: &[String]) -> Option<String> {
    let remote = if remotes.iter().any(|r| r == "origin") {
        Some("origin")
    } else {
        remotes.first().map(String::as_str)
    };
    if let Some(remote) = remote {
        let head_ref = format!("refs/remotes/{remote}/HEAD");
        if let Ok(Some(reference)) = repo.try_find_reference(head_ref.as_str())
            && let gix::refs::TargetRef::Symbolic(target) = reference.target()
        {
            return Some(target.shorten().to_str_lossy().into_owned());
        }
    }
    ["main", "master", "develop"]
        .into_iter()
        .find(|b| local.iter().any(|l| l == b))
        .map(ToOwned::to_owned)
}

fn in_progress(git_dir: &Path) -> Option<InProgress> {
    if git_dir.join("rebase-merge").is_dir() || git_dir.join("rebase-apply").is_dir() {
        Some(InProgress::Rebase)
    } else if git_dir.join("MERGE_HEAD").is_file() {
        Some(InProgress::Merge)
    } else if git_dir.join("CHERRY_PICK_HEAD").is_file() {
        Some(InProgress::CherryPick)
    } else if git_dir.join("REVERT_HEAD").is_file() {
        Some(InProgress::Revert)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_prefix_is_the_longest_match() {
        let remotes = vec![
            "origin".to_owned(),
            "team/fork".to_owned(),
            "team".to_owned(),
        ];
        assert_eq!(
            split_remote("origin/feature/x", &remotes),
            Some(RemoteBranch {
                remote: "origin".into(),
                branch: "feature/x".into()
            })
        );
        assert_eq!(
            split_remote("team/fork/main", &remotes).unwrap().remote,
            "team/fork"
        );
        assert_eq!(split_remote("altro/main", &remotes), None);
        assert_eq!(split_remote("origin", &remotes), None);
    }

    #[test]
    fn missing_folder_is_reported() {
        let err = inspect(Path::new("/percorso/che/non/esiste")).unwrap_err();
        assert!(err.contains("non esiste"));
    }
}
