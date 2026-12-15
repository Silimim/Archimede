//! Aggiornamenti automatici con `tauri-plugin-updater` (§14).
//!
//! Il manifest `latest.json` e i pacchetti firmati stanno nelle release di GitHub. La
//! configurazione (`plugins.updater`: chiave pubblica ed endpoint) la aggiunge solo il
//! workflow di release (`tauri.updater.conf.json` più la chiave pubblica letta dalle
//! variabili del repository): nelle build di sviluppo e nella CI il plugin non viene
//! registrato e i comandi rispondono `UPDATE_DISABLED`.

use serde::Serialize;
use tauri::{AppHandle, Runtime};
use tauri_plugin_updater::UpdaterExt;

use crate::commands::CommandError;

/// Aggiornamento disponibile.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// Versione installata.
    pub current_version: String,
    /// Versione disponibile.
    pub version: String,
    /// Note di rilascio (Markdown), se presenti nel manifest.
    pub notes: Option<String>,
}

/// Registra il plugin solo se la build ha una configurazione dell'updater con una chiave
/// pubblica: senza, il plugin non potrebbe verificare le firme e non deve partire.
pub fn register<R: Runtime>(app: &tauri::App<R>) -> tauri::Result<()> {
    if is_configured(app.config()) {
        app.handle()
            .plugin(tauri_plugin_updater::Builder::new().build())?;
        tracing::info!("aggiornamenti automatici attivi");
    } else {
        tracing::debug!("aggiornamenti automatici non configurati in questa build");
    }
    Ok(())
}

fn is_configured(config: &tauri::Config) -> bool {
    config
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("pubkey"))
        .and_then(|key| key.as_str())
        .is_some_and(|key| !key.trim().is_empty())
}

fn updater<R: Runtime>(app: &AppHandle<R>) -> Result<tauri_plugin_updater::Updater, CommandError> {
    if !is_configured(app.config()) {
        return Err(CommandError::new(
            "UPDATE_DISABLED",
            "gli aggiornamenti automatici non sono attivi in questa build",
        ));
    }
    app.updater().map_err(update_error)
}

fn update_error(err: tauri_plugin_updater::Error) -> CommandError {
    tracing::warn!(error = %err, "aggiornamento non riuscito");
    CommandError::new("UPDATE_FAILED", err.to_string())
}

/// Controlla se c'è una versione più recente.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<UpdateInfo>, CommandError> {
    let update = updater(&app)?.check().await.map_err(update_error)?;
    Ok(update.map(|u| UpdateInfo {
        current_version: u.current_version,
        version: u.version,
        notes: u.body,
    }))
}

/// Scarica e installa la versione `version` (quella mostrata all'utente), poi riavvia.
/// Se nel frattempo il manifest annuncia un'altra versione non installa nulla.
#[tauri::command]
pub async fn install_update(app: AppHandle, version: String) -> Result<(), CommandError> {
    let Some(update) = updater(&app)?.check().await.map_err(update_error)? else {
        return Err(CommandError::new(
            "UPDATE_FAILED",
            "nessun aggiornamento disponibile",
        ));
    };
    if update.version != version {
        return Err(CommandError::new(
            "UPDATE_FAILED",
            format!(
                "è disponibile la versione {} invece della {version}: ricontrolla",
                update.version
            ),
        ));
    }
    tracing::info!(version = %update.version, "installazione dell'aggiornamento");
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(update_error)?;
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(updater: serde_json::Value) -> tauri::Config {
        let mut config: tauri::Config = serde_json::from_value(serde_json::json!({
            "identifier": "io.github.silimim.archimede"
        }))
        .unwrap();
        config.plugins.0.insert("updater".into(), updater);
        config
    }

    #[test]
    fn the_updater_needs_a_public_key() {
        assert!(!is_configured(&config(serde_json::json!({}))));
        assert!(!is_configured(&config(
            serde_json::json!({ "pubkey": " " })
        )));
        assert!(is_configured(&config(
            serde_json::json!({ "pubkey": "dW50cnVzdGVk" })
        )));
    }
}
