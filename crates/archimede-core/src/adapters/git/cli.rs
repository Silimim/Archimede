//! Azioni con la CLI `git` di sistema (§3.1: "CLI per agire").
//!
//! Ogni comando è **programma + argomenti** (mai una stringa di shell) e gira con un
//! ambiente controllato:
//! - `LC_ALL=C`: messaggi in inglese, stabili per il parser degli errori (§8.3);
//! - `GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`: niente richieste di credenziali che
//!   resterebbero appese (le credenziali restano ai credential helper dell'utente, §13);
//! - `color.ui=never`, `core.quotepath=false`: output leggibile e nomi di file in chiaro.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::errors::{OpError, codes};
use crate::process::{NullSink, ProcessSpec, run};
use crate::tools::find_executable;

/// Versione minima: `git switch` esiste dalla 2.23.
pub const MIN_VERSION: (u32, u32) = (2, 23);

/// La CLI git trovata nel sistema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCli {
    /// Percorso assoluto dell'eseguibile.
    pub program: PathBuf,
    /// Versione (`major`, `minor`, `patch`).
    pub version: (u32, u32, u32),
    /// Versione come la stampa git (`2.51.2.windows.1`).
    pub version_text: String,
}

impl GitCli {
    /// Cerca git nel `PATH` e ne legge la versione.
    ///
    /// # Errors
    ///
    /// `ENV_GIT_MISSING` se git non c'è o non si avvia, `ENV_GIT_TOO_OLD` se è più
    /// vecchio di [`MIN_VERSION`].
    pub async fn detect() -> Result<Self, OpError> {
        let path_var = std::env::var_os("PATH").unwrap_or_default();
        let pathext = std::env::var_os("PATHEXT");
        let program = find_executable("git", &path_var, pathext.as_deref())
            .ok_or_else(|| OpError::new(codes::ENV_GIT_MISSING))?;
        Self::from_program(program).await
    }

    /// Legge la versione di un eseguibile git specifico.
    ///
    /// # Errors
    ///
    /// Come [`GitCli::detect`].
    pub async fn from_program(program: PathBuf) -> Result<Self, OpError> {
        let spec = ProcessSpec::new(program.as_os_str())
            .arg("--version")
            .env("LC_ALL", "C")
            .timeout(Duration::from_secs(15))
            .capture_stdout();
        let out = run(&spec, Arc::new(NullSink), &CancellationToken::new())
            .await
            .map_err(|e| OpError::new(codes::ENV_GIT_MISSING).with_detail(e.to_string()))?;
        let text = out.stdout.first().cloned().unwrap_or_default();
        if !out.success() {
            return Err(OpError::new(codes::ENV_GIT_MISSING).with_detail(text));
        }
        let version_text = text
            .trim()
            .trim_start_matches("git version")
            .trim()
            .to_owned();
        let version = parse_version(&version_text).ok_or_else(|| {
            OpError::new(codes::ENV_GIT_MISSING)
                .with_detail(format!("versione non riconosciuta: {text}"))
        })?;
        if (version.0, version.1) < MIN_VERSION {
            return Err(OpError::new(codes::ENV_GIT_TOO_OLD)
                .with_detail(format!("trovata {version_text}, serve almeno 2.23")));
        }
        Ok(Self {
            program,
            version,
            version_text,
        })
    }

    /// Comando git nel repository `repo` con l'ambiente controllato.
    pub fn command<I, S>(&self, repo: &Path, args: I, timeout: Duration) -> ProcessSpec
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        ProcessSpec::new(self.program.as_os_str())
            .args(["-c", "color.ui=never", "-c", "core.quotepath=false"])
            .args(args)
            .cwd(repo)
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .env_remove("LANGUAGE")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .env("GIT_PAGER", "cat")
            .timeout(timeout)
    }

    /// Descrizione per i report (`git 2.51.2`).
    pub fn describe(&self) -> String {
        format!("git {}", self.version_text)
    }
}

/// `2.51.2.windows.1` → `(2, 51, 2)`.
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty());
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    Some((major, minor, patch))
}

/// Messaggio degli stash automatici di un job (§7.1).
pub fn stash_message(job_id: &str) -> String {
    format!("archimede:auto:{job_id}")
}

/// Cerca lo stash con il messaggio indicato nell'output di
/// `git stash list --format=%gd%x09%gs` e ne restituisce il riferimento (`stash@{n}`).
pub fn find_stash(list: &[String], message: &str) -> Option<String> {
    list.iter().find_map(|line| {
        let (reference, subject) = line.split_once('\t')?;
        // Il soggetto è "On <branch>: <messaggio>" o "WIP on …".
        let matches = subject
            .rsplit_once(": ")
            .is_some_and(|(_, msg)| msg.trim() == message);
        (matches && reference.starts_with("stash@{")).then(|| reference.to_owned())
    })
}

/// Il path di un `index.lock` lasciato da un nostro processo interrotto: esiste ed è
/// stato modificato dopo l'avvio del processo.
pub fn stale_lock(lock: &Path, since: std::time::SystemTime) -> bool {
    std::fs::metadata(lock)
        .and_then(|m| m.modified())
        .is_ok_and(|modified| modified >= since)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_parsed() {
        assert_eq!(parse_version("2.51.2.windows.1"), Some((2, 51, 2)));
        assert_eq!(parse_version("2.39.5 (Apple Git-154)"), Some((2, 39, 5)));
        assert_eq!(parse_version("2.23"), Some((2, 23, 0)));
        assert_eq!(parse_version("abc"), None);
    }

    #[test]
    fn stashes_are_found_by_message() {
        let list = vec![
            "stash@{0}\tOn main: lavoro mio".to_owned(),
            "stash@{1}\tOn feature/x: archimede:auto:j1".to_owned(),
            "stash@{2}\tWIP on main: 1a2b3c4 commit".to_owned(),
        ];
        assert_eq!(
            find_stash(&list, "archimede:auto:j1").as_deref(),
            Some("stash@{1}")
        );
        assert_eq!(find_stash(&list, "archimede:auto:j2"), None);
    }

    #[tokio::test]
    async fn git_is_detected() {
        let git = GitCli::detect().await.expect("git nel PATH per i test");
        assert!(git.program.is_absolute());
        assert!(git.version >= (2, 23, 0));
        let spec = git.command(Path::new("."), ["status"], Duration::from_secs(5));
        assert_eq!(
            spec.display(),
            "git -c color.ui=never -c core.quotepath=false status"
        );
    }
}
