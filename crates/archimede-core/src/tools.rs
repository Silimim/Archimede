//! Rilevamento degli strumenti esterni usati da Archimede (git, docker, agy, gh).
//!
//! Fase 2: si verifica solo la **presenza** dell'eseguibile nel `PATH` e, per Docker, se il
//! demone sembra avviato (esistenza del socket o della named pipe). Nessun processo viene
//! lanciato: le versioni e i controlli completi arrivano con i preflight (§8.2).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::Serialize;
use specta::Type;

/// Strumento esterno.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum ToolId {
    /// CLI di git.
    Git,
    /// CLI di Docker.
    Docker,
    /// Antigravity CLI.
    Agy,
    /// GitHub CLI.
    Gh,
}

impl ToolId {
    /// Tutti gli strumenti, nell'ordine mostrato dalla UI.
    pub const ALL: [Self; 4] = [Self::Git, Self::Docker, Self::Agy, Self::Gh];

    /// Nome dell'eseguibile (senza estensione).
    pub fn program(self) -> &'static str {
        match self {
            Self::Git => "git",
            Self::Docker => "docker",
            Self::Agy => "agy",
            Self::Gh => "gh",
        }
    }
}

/// Stato del demone Docker, ricavato senza lanciare processi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum DaemonState {
    /// Il socket (o la named pipe) del demone esiste.
    Running,
    /// Il socket non esiste: Docker non è avviato.
    Stopped,
    /// Non verificabile (es. `DOCKER_HOST` remoto via TCP).
    Unknown,
}

/// Esito del rilevamento di uno strumento.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    /// Strumento.
    pub id: ToolId,
    /// L'eseguibile è nel `PATH`.
    pub found: bool,
    /// Percorso dell'eseguibile trovato.
    pub path: Option<String>,
    /// Solo per Docker: stato del demone.
    pub daemon: Option<DaemonState>,
}

/// Rileva tutti gli strumenti usando le variabili d'ambiente del processo.
pub fn detect() -> Vec<ToolStatus> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let pathext = std::env::var_os("PATHEXT");
    ToolId::ALL
        .iter()
        .map(|&id| {
            let exe = find_executable(id.program(), &path_var, pathext.as_deref());
            let daemon = (id == ToolId::Docker).then(docker_daemon);
            ToolStatus {
                id,
                found: exe.is_some(),
                path: exe.map(|p| p.display().to_string()),
                daemon,
            }
        })
        .collect()
}

/// Cerca un eseguibile nelle cartelle di `path_var`. Su Windows prova le estensioni di
/// `PATHEXT` (default `.COM;.EXE;.BAT;.CMD`).
pub fn find_executable(name: &str, path_var: &OsStr, pathext: Option<&OsStr>) -> Option<PathBuf> {
    let extensions: Vec<String> = if cfg!(windows) {
        pathext
            .and_then(OsStr::to_str)
            .unwrap_or(".COM;.EXE;.BAT;.CMD")
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    };
    std::env::split_paths(path_var)
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| candidate_in(&dir, name, &extensions))
}

fn candidate_in(dir: &Path, name: &str, extensions: &[String]) -> Option<PathBuf> {
    if extensions.is_empty() {
        let file = dir.join(name);
        return is_executable(&file).then_some(file);
    }
    extensions.iter().find_map(|ext| {
        let file = dir.join(format!("{name}{}", ext.to_ascii_lowercase()));
        file.is_file().then_some(file)
    })
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Stato del demone Docker secondo `DOCKER_HOST` o il socket predefinito.
fn docker_daemon() -> DaemonState {
    match std::env::var("DOCKER_HOST") {
        Ok(host) if !host.trim().is_empty() => daemon_from_host(host.trim()),
        _ => default_daemon(),
    }
}

fn daemon_from_host(host: &str) -> DaemonState {
    if let Some(path) = host.strip_prefix("unix://") {
        return presence(Path::new(path).exists());
    }
    if let Some(pipe) = host.strip_prefix("npipe://") {
        // `npipe:////./pipe/docker_engine` → `docker_engine`
        let name = pipe.rsplit(['/', '\\']).next().unwrap_or_default();
        return named_pipe_exists(name).map_or(DaemonState::Unknown, presence);
    }
    DaemonState::Unknown
}

#[cfg(windows)]
fn default_daemon() -> DaemonState {
    // Docker Desktop crea `docker_engine` (e `dockerDesktopLinuxEngine`) quando è avviato.
    let any = ["docker_engine", "dockerDesktopLinuxEngine"]
        .iter()
        .filter_map(|name| named_pipe_exists(name))
        .reduce(|a, b| a || b);
    any.map_or(DaemonState::Unknown, presence)
}

#[cfg(not(windows))]
fn default_daemon() -> DaemonState {
    let mut candidates = vec![PathBuf::from("/var/run/docker.sock")];
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        candidates.push(PathBuf::from(runtime).join("docker.sock"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home).join(".docker/desktop/docker.sock"));
    }
    presence(candidates.iter().any(|p| p.exists()))
}

fn presence(exists: bool) -> DaemonState {
    if exists {
        DaemonState::Running
    } else {
        DaemonState::Stopped
    }
}

/// Elenca le named pipe senza aprirle (aprirle consumerebbe un'istanza del server).
#[cfg(windows)]
fn named_pipe_exists(name: &str) -> Option<bool> {
    let entries = std::fs::read_dir(r"\\.\pipe\").ok()?;
    Some(
        entries
            .flatten()
            .any(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name)),
    )
}

#[cfg(not(windows))]
fn named_pipe_exists(_name: &str) -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_executable_in_path_order() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let file_name = if cfg!(windows) { "tool.exe" } else { "tool" };
        let make = |dir: &Path| {
            let file = dir.join(file_name);
            std::fs::write(&file, b"").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            file
        };
        make(second.path());
        let expected = make(first.path());
        let path_var = std::env::join_paths([first.path(), second.path()]).unwrap();
        let found = find_executable("tool", &path_var, Some(OsStr::new(".EXE;.CMD")));
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn missing_executable_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let path_var = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(find_executable("assente", &path_var, None), None);
    }

    #[cfg(unix)]
    #[test]
    fn non_executable_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tool"), b"").unwrap();
        let path_var = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(find_executable("tool", &path_var, None), None);
    }

    #[test]
    fn docker_host_forms() {
        assert_eq!(
            daemon_from_host("tcp://10.0.0.1:2376"),
            DaemonState::Unknown
        );
        assert_eq!(
            daemon_from_host("unix:///percorso/che/non/esiste.sock"),
            DaemonState::Stopped
        );
    }

    #[test]
    fn detect_reports_every_tool() {
        let report = detect();
        let ids: Vec<_> = report.iter().map(|t| t.id).collect();
        assert_eq!(ids, ToolId::ALL);
        assert!(report.iter().all(|t| t.found == t.path.is_some()));
        assert!(
            report
                .iter()
                .all(|t| (t.id == ToolId::Docker) == t.daemon.is_some())
        );
    }
}
