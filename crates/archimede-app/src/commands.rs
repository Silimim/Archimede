//! Comandi IPC esposti alla UI. I tipi TypeScript sono generati da tauri-specta.

use serde::Serialize;
use specta::Type;
use tauri::State;

use crate::state::CoreState;

/// Errore restituito da un comando alla UI.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    /// Codice stabile (es. `INTERNAL_INIT`), vedi la tassonomia in §8.3.
    pub code: String,
    /// Messaggio leggibile.
    pub message: String,
}

impl CommandError {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
        }
    }
}

/// Informazioni di base sull'app e sull'ambiente.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    /// Versione dell'app.
    pub version: String,
    /// Versione di `archimede-core`.
    pub core_version: String,
    /// Sistema operativo (`windows`, `linux`, `macos`).
    pub os: String,
    /// Architettura della CPU (`x86_64`, `aarch64`…).
    pub arch: String,
    /// Cartella dei dati (database, log).
    pub data_dir: String,
    /// Cartella di configurazione.
    pub config_dir: String,
    /// Versione dello schema del database.
    pub schema_version: u32,
}

/// Restituisce versione, sistema operativo e percorsi dei dati.
#[tauri::command]
pub async fn app_info(state: State<'_, CoreState>) -> Result<AppInfo, CommandError> {
    let core = match state.inner() {
        CoreState::Ready(core) => core,
        CoreState::Failed(reason) => {
            return Err(CommandError::new("INTERNAL_INIT", reason.clone()));
        }
    };

    let schema_version = core
        .db
        .lock()
        .map_err(|_| CommandError::new("INTERNAL_DB", "database non disponibile"))?
        .schema_version()
        .map_err(|e| CommandError::new("INTERNAL_DB", e.to_string()))?;

    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        core_version: archimede_core::VERSION.to_owned(),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        data_dir: core.paths.data_dir().display().to_string(),
        config_dir: core.paths.config_dir().display().to_string(),
        schema_version,
    })
}
