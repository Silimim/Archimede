//! Errore interno di base di `archimede-core`.
//!
//! Questo tipo descrive i guasti *di Archimede stesso* (I/O, database, configurazione).
//! La tassonomia degli errori delle operazioni sui progetti (git, Docker, AI…) vive nel
//! modulo [`crate::errors`] (§8.3) e verrà introdotta nella Fase 3.

use std::path::PathBuf;

/// Risultato con l'errore di base del core.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Errore interno di base del core.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Il sistema operativo non fornisce una cartella home per l'utente corrente.
    #[error("impossibile determinare la cartella home dell'utente")]
    HomeDirNotFound,

    /// Errore di I/O su un percorso specifico.
    #[error("errore di I/O su {path}: {source}", path = path.display())]
    Io {
        /// Percorso coinvolto.
        path: PathBuf,
        /// Errore originale.
        source: std::io::Error,
    },

    /// Errore generico di SQLite.
    #[error("errore del database: {0}")]
    Database(#[from] rusqlite::Error),

    /// Una migrazione dello schema è fallita (ed è stata annullata).
    #[error("migrazione {version} ({name}) fallita: {source}")]
    Migration {
        /// Versione della migrazione fallita.
        version: u32,
        /// Nome della migrazione fallita.
        name: &'static str,
        /// Errore SQLite originale.
        source: rusqlite::Error,
    },

    /// Il database è stato creato da una versione di Archimede più recente.
    #[error(
        "lo schema del database (versione {found}) è più recente di quello supportato \
         ({supported}): aggiorna Archimede"
    )]
    SchemaTooNew {
        /// Versione trovata nel database.
        found: u32,
        /// Versione massima supportata da questo binario.
        supported: u32,
    },

    /// Il sistema di logging non può essere inizializzato.
    #[error("inizializzazione del logging fallita: {0}")]
    Logging(String),

    /// Input non valido ricevuto dall'esterno (UI, file di configurazione).
    #[error("{message}")]
    Invalid {
        /// Codice stabile, inoltrato alla UI (es. `WORKSPACE_ROOT_INVALID`).
        code: &'static str,
        /// Messaggio leggibile.
        message: String,
    },

    /// L'elemento richiesto non esiste.
    #[error("{message}")]
    NotFound {
        /// Codice stabile, inoltrato alla UI (es. `NODE_NOT_FOUND`).
        code: &'static str,
        /// Messaggio leggibile.
        message: String,
    },

    /// Serializzazione JSON fallita (cache della scansione).
    #[error("serializzazione fallita: {0}")]
    Serialization(#[from] serde_json::Error),

    /// Il watcher del filesystem non può essere avviato.
    #[error("watcher del filesystem non disponibile: {0}")]
    Watcher(String),
}

impl Error {
    /// Costruisce un [`Error::Io`] associando il percorso coinvolto.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    /// Costruisce un [`Error::Invalid`].
    pub fn invalid(code: &'static str, message: impl Into<String>) -> Self {
        Self::Invalid {
            code,
            message: message.into(),
        }
    }

    /// Costruisce un [`Error::NotFound`].
    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self::NotFound {
            code,
            message: message.into(),
        }
    }

    /// Codice stabile dell'errore, da inoltrare alla UI (§8.3).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid { code, .. } | Self::NotFound { code, .. } => code,
            Self::Database(_)
            | Self::Migration { .. }
            | Self::SchemaTooNew { .. }
            | Self::Serialization(_) => "INTERNAL_DB",
            Self::Io { .. } => "INTERNAL_IO",
            Self::HomeDirNotFound | Self::Logging(_) => "INTERNAL_INIT",
            Self::Watcher(_) => "INTERNAL_WATCHER",
        }
    }
}
