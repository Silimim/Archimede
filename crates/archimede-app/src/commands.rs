//! Comandi IPC esposti alla UI. I tipi TypeScript sono generati da tauri-specta.
//!
//! I comandi restano sottili: validano poco e delegano ad `archimede-core`, che è il
//! solo responsabile della logica (e dei controlli sui percorsi, §13). Le operazioni sul
//! filesystem girano su un thread bloccante, mai sul thread dell'IPC.

use archimede_core::discovery::Workspace;
use archimede_core::model::{
    OverrideAction, OverrideOutcome, OverrideTarget, OverridesView, ScanOptions, WorkspaceRoot,
    WorkspaceTree,
};
use archimede_core::tools::{self, ToolStatus};
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::state::{Core, CoreState};
use crate::window_effects::{self, WindowEffect, WindowEffectOutcome};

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

impl From<archimede_core::Error> for CommandError {
    fn from(err: archimede_core::Error) -> Self {
        Self::new(err.code(), err.to_string())
    }
}

fn core<'a>(state: &'a State<'_, CoreState>) -> Result<&'a Core, CommandError> {
    match state.inner() {
        CoreState::Ready(core) => Ok(core),
        CoreState::Failed(reason) => Err(CommandError::new("INTERNAL_INIT", reason.clone())),
    }
}

/// Esegue `f` sul workspace in un thread bloccante.
async fn on_workspace<T, F>(state: &State<'_, CoreState>, f: F) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: FnOnce(Workspace) -> Result<T, CommandError> + Send + 'static,
{
    let workspace = core(state)?.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || f(workspace))
        .await
        .map_err(|e| CommandError::new("INTERNAL_PANIC", e.to_string()))?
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
    let core = core(&state)?;
    let schema_version = core
        .db
        .lock()
        .map_err(|_| CommandError::new("INTERNAL_DB", "database non disponibile"))?
        .schema_version()?;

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

/// Radici del workspace.
#[tauri::command]
pub async fn list_roots(state: State<'_, CoreState>) -> Result<Vec<WorkspaceRoot>, CommandError> {
    Ok(core(&state)?.workspace.roots())
}

/// Apre il selettore di cartelle del sistema e restituisce la cartella scelta (`null`
/// se l'utente annulla). Non aggiunge nulla: la UI chiama poi `add_root`.
#[tauri::command]
pub async fn pick_root_folder(app: AppHandle) -> Result<Option<String>, CommandError> {
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("Scegli una cartella radice del workspace")
            .blocking_pick_folder()
    })
    .await
    .map_err(|e| CommandError::new("INTERNAL_PANIC", e.to_string()))?;
    picked
        .map(|p| {
            p.into_path()
                .map(|p| p.display().to_string())
                .map_err(|e| CommandError::new("WORKSPACE_ROOT_INVALID", e.to_string()))
        })
        .transpose()
}

/// Aggiunge una radice del workspace e la scansiona.
#[tauri::command]
pub async fn add_root(
    state: State<'_, CoreState>,
    path: String,
    options: Option<ScanOptions>,
) -> Result<WorkspaceTree, CommandError> {
    on_workspace(&state, move |w| Ok(w.add_root(&path, options)?)).await
}

/// Cambia le opzioni di scansione di una radice e la riscansiona.
#[tauri::command]
pub async fn update_root(
    state: State<'_, CoreState>,
    id: u32,
    options: ScanOptions,
) -> Result<WorkspaceTree, CommandError> {
    on_workspace(&state, move |w| Ok(w.update_root(id, options)?)).await
}

/// Rimuove una radice del workspace (gli override restano, eventualmente orfani).
#[tauri::command]
pub async fn remove_root(
    state: State<'_, CoreState>,
    id: u32,
) -> Result<WorkspaceTree, CommandError> {
    on_workspace(&state, move |w| Ok(w.remove_root(id)?)).await
}

/// Albero corrente del workspace (all'avvio: dalla cache, in attesa della scansione).
#[tauri::command]
pub async fn get_tree(state: State<'_, CoreState>) -> Result<WorkspaceTree, CommandError> {
    Ok(core(&state)?.workspace.tree())
}

/// Scansione completa di tutte le radici.
#[tauri::command]
pub async fn rescan(state: State<'_, CoreState>) -> Result<WorkspaceTree, CommandError> {
    on_workspace(&state, |w| Ok(w.rescan())).await
}

/// Applica un override dell'utente (rinomina, unisci, dividi, sposta, escludi, gruppi).
#[tauri::command]
pub async fn apply_override(
    state: State<'_, CoreState>,
    action: OverrideAction,
) -> Result<OverrideOutcome, CommandError> {
    on_workspace(&state, move |w| Ok(w.apply_override(action)?)).await
}

/// Tutti gli override, con quelli orfani segnalati.
#[tauri::command]
pub async fn list_overrides(state: State<'_, CoreState>) -> Result<OverridesView, CommandError> {
    Ok(core(&state)?.workspace.overrides())
}

/// Rimuove un override (pulizia degli orfani o annullamento).
#[tauri::command]
pub async fn remove_override(
    state: State<'_, CoreState>,
    target: OverrideTarget,
) -> Result<WorkspaceTree, CommandError> {
    on_workspace(&state, move |w| Ok(w.remove_override(target)?)).await
}

/// Apre la pagina GitHub di un servizio (del branch corrente se `branch`) nel browser
/// predefinito. L'URL è ricavato dal remote del repository, mai passato dalla UI.
#[tauri::command]
pub async fn open_on_github(
    app: AppHandle,
    state: State<'_, CoreState>,
    service_id: String,
    branch: bool,
) -> Result<(), CommandError> {
    let url = core(&state)?.workspace.github_url(&service_id, branch)?;
    if !url.starts_with("https://github.com/") {
        return Err(CommandError::new("GH_NOT_FOUND", "URL GitHub non valido"));
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| CommandError::new("PROCESS_SPAWN_FAILED", e.to_string()))
}

/// Apre la cartella di un servizio o di un progetto nel file manager del sistema. Il
/// percorso è ricavato dall'albero del workspace, mai passato dalla UI.
#[tauri::command]
pub async fn open_in_file_manager(
    app: AppHandle,
    state: State<'_, CoreState>,
    node_id: String,
) -> Result<(), CommandError> {
    let path = on_workspace(&state, move |w| Ok(w.node_path(&node_id)?)).await?;
    if !path.is_dir() {
        return Err(CommandError::new(
            "NODE_NO_PATH",
            format!("la cartella {} non esiste più", path.display()),
        ));
    }
    app.opener()
        .open_path(path.display().to_string(), None::<&str>)
        .map_err(|e| CommandError::new("PROCESS_SPAWN_FAILED", e.to_string()))
}

/// Rileva gli strumenti esterni (git, docker, agy, gh): presenza nel `PATH` e, per
/// Docker, se il demone sembra avviato. Non lancia processi.
#[tauri::command]
pub async fn detect_tools() -> Result<Vec<ToolStatus>, CommandError> {
    tauri::async_runtime::spawn_blocking(tools::detect)
        .await
        .map_err(|e| CommandError::new("INTERNAL_PANIC", e.to_string()))
}

/// Applica un effetto di sistema dietro la finestra (Mica su Windows 11) per il tier
/// "Alto". Comando sincrono: Tauri lo esegue sul thread principale, come richiesto
/// dalle API della finestra.
#[tauri::command]
pub fn set_window_effect(
    window: tauri::WebviewWindow,
    effect: WindowEffect,
    dark: bool,
) -> WindowEffectOutcome {
    window_effects::apply(&window, effect, dark)
}
