//! Percorsi standard di configurazione e dati (§11.5).
//!
//! I percorsi sono quelli convenzionali di ogni sistema operativo, ottenuti con il crate
//! [`directories`]:
//!
//! | OS      | Configurazione                          | Dati (DB, log, run)                     |
//! |---------|-----------------------------------------|-----------------------------------------|
//! | Windows | `%APPDATA%\Archimede\config`            | `%LOCALAPPDATA%\Archimede\data`         |
//! | Linux   | `$XDG_CONFIG_HOME/archimede`            | `$XDG_DATA_HOME/archimede`              |
//! | macOS   | `~/Library/Application Support/Archimede` | `~/Library/Application Support/Archimede` |
//!
//! La variabile d'ambiente [`HOME_ENV_VAR`] (`ARCHIMEDE_HOME`) permette di spostare tutto
//! sotto un'unica cartella (sviluppo, test, installazioni portabili).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use crate::{Error, Result};

/// Nome dell'applicazione usato per le cartelle di sistema.
pub const APP_NAME: &str = "Archimede";

/// Variabile d'ambiente che, se valorizzata, sostituisce i percorsi di sistema.
pub const HOME_ENV_VAR: &str = "ARCHIMEDE_HOME";

/// Cartelle e file usati da Archimede sul disco.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    config_dir: PathBuf,
    data_dir: PathBuf,
}

impl AppPaths {
    /// Risolve i percorsi leggendo [`HOME_ENV_VAR`] dall'ambiente, con ripiego sulle
    /// cartelle standard del sistema operativo.
    ///
    /// # Errors
    ///
    /// [`Error::HomeDirNotFound`] se il sistema non fornisce una cartella home.
    pub fn resolve() -> Result<Self> {
        Self::resolve_with(std::env::var_os(HOME_ENV_VAR))
    }

    /// Come [`AppPaths::resolve`], ma con l'eventuale override passato esplicitamente
    /// (così è testabile senza toccare l'ambiente del processo).
    ///
    /// Un override vuoto è ignorato.
    ///
    /// # Errors
    ///
    /// [`Error::HomeDirNotFound`] se il sistema non fornisce una cartella home.
    pub fn resolve_with(home_override: Option<OsString>) -> Result<Self> {
        match home_override {
            Some(root) if !root.is_empty() => Ok(Self::from_root(PathBuf::from(root))),
            _ => Self::system(),
        }
    }

    /// Percorsi standard del sistema operativo.
    ///
    /// # Errors
    ///
    /// [`Error::HomeDirNotFound`] se il sistema non fornisce una cartella home.
    pub fn system() -> Result<Self> {
        let dirs = ProjectDirs::from("", "", APP_NAME).ok_or(Error::HomeDirNotFound)?;
        Ok(Self {
            config_dir: dirs.config_dir().to_path_buf(),
            data_dir: dirs.data_local_dir().to_path_buf(),
        })
    }

    /// Tutti i percorsi sotto una singola radice (`<root>/config`, `<root>/data`).
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
        }
    }

    /// Cartella di configurazione.
    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    /// Cartella dei dati (database, log, report).
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// File di configurazione utente (`config.toml`).
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    /// File del database SQLite.
    pub fn database_file(&self) -> PathBuf {
        self.data_dir.join("archimede.db")
    }

    /// Cartella dei log interni dell'applicazione.
    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }

    /// Cartella dei log e dei report delle operazioni (`runs/<jobId>/…`, §8.5).
    pub fn runs_dir(&self) -> PathBuf {
        self.data_dir.join("runs")
    }

    /// Crea (se mancano) tutte le cartelle gestite.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] se una cartella non può essere creata.
    pub fn ensure_dirs(&self) -> Result<()> {
        for dir in [
            self.config_dir.clone(),
            self.data_dir.clone(),
            self.logs_dir(),
            self.runs_dir(),
        ] {
            std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_root_places_everything_under_the_root() {
        let paths = AppPaths::from_root("/tmp/arch");
        let root = Path::new("/tmp/arch");
        assert_eq!(paths.config_dir(), root.join("config"));
        assert_eq!(paths.data_dir(), root.join("data"));
        assert_eq!(paths.config_file(), root.join("config").join("config.toml"));
        assert_eq!(
            paths.database_file(),
            root.join("data").join("archimede.db")
        );
        assert_eq!(paths.logs_dir(), root.join("data").join("logs"));
        assert_eq!(paths.runs_dir(), root.join("data").join("runs"));
    }

    #[test]
    fn override_wins_over_system_dirs() {
        let paths = AppPaths::resolve_with(Some(OsString::from("/opt/archimede"))).unwrap();
        assert_eq!(paths, AppPaths::from_root("/opt/archimede"));
    }

    #[test]
    fn empty_override_falls_back_to_system_dirs() {
        let paths = AppPaths::resolve_with(Some(OsString::new())).unwrap();
        assert_eq!(paths, AppPaths::system().unwrap());
    }

    #[test]
    fn system_dirs_are_absolute_and_named_after_the_app() {
        let paths = AppPaths::system().unwrap();
        for dir in [paths.config_dir(), paths.data_dir()] {
            assert!(dir.is_absolute(), "{} non è assoluto", dir.display());
            let lower = dir.to_string_lossy().to_lowercase();
            assert!(
                lower.contains("archimede"),
                "{lower} non contiene il nome app"
            );
        }
    }

    #[test]
    fn ensure_dirs_creates_all_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path());
        paths.ensure_dirs().unwrap();
        for dir in [
            paths.config_dir().to_path_buf(),
            paths.data_dir().to_path_buf(),
            paths.logs_dir(),
            paths.runs_dir(),
        ] {
            assert!(dir.is_dir(), "{} non creata", dir.display());
        }
        // Idempotente.
        paths.ensure_dirs().unwrap();
    }
}
