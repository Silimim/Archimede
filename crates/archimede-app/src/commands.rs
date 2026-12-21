//! Comandi IPC esposti alla UI. I tipi TypeScript sono generati da tauri-specta.
//!
//! I comandi restano sottili: validano poco e delegano ad `archimede-core`, che è il
//! solo responsabile della logica (e dei controlli sui percorsi, §13). Le operazioni sul
//! filesystem girano su un thread bloccante, mai sul thread dell'IPC.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

use archimede_core::adapters::docker::settings::KeyringStore;
use archimede_core::adapters::docker::{self, DockerStatus};

use archimede_core::adapters::ai::ProviderHealth;
use archimede_core::adapters::github::auth::GithubAuthStatus;
use archimede_core::adapters::github::model::GithubServiceStatus;
use archimede_core::discovery::Workspace;
use archimede_core::engine::Engine;
use archimede_core::engine::ai_session::AiSession;
use archimede_core::engine::commit_message::{CommitMessageDraft, CommitMessageOptions};
use archimede_core::engine::model::{BranchUnion, JobPlan, JobRequest, JobSummary};
use archimede_core::logs::{LogBatch, LogPage, batch_lines};
use archimede_core::model::{
    DockerConfigView, DockerSettings, OverrideAction, OverrideOutcome, OverrideTarget,
    OverridesView, ScanOptions, WorkspaceRoot, WorkspaceTree,
};
use archimede_core::tools::{self, ToolStatus};
use serde::Serialize;
use specta::Type;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tokio_util::sync::CancellationToken;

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
    pub(crate) fn new(code: &str, message: impl Into<String>) -> Self {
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
    // E2E: il dialog nativo non è pilotabile via WebDriver; solo nelle build di debug.
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("ARCHIMEDE_E2E_PICK_FOLDER").filter(|v| !v.is_empty()) {
        return Ok(Some(std::path::PathBuf::from(path).display().to_string()));
    }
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

// --- Operazioni (Fase 3) ------------------------------------------------------------------

/// Intervallo dei lotti di log verso la UI.
const LOG_BATCH_INTERVAL: Duration = Duration::from_millis(50);
/// Righe di storico per lotto.
const BACKLOG_CHUNK: usize = 5000;

fn engine<'a>(state: &'a State<'_, CoreState>) -> Result<&'a Engine, CommandError> {
    core(state)?
        .engine
        .as_ref()
        .map_err(|reason| CommandError::new("ENGINE_UNAVAILABLE", reason.clone()))
}

/// Anteprima di un'operazione: preflight su tutti i servizi, nessuna modifica.
#[tauri::command]
pub async fn plan_job(
    state: State<'_, CoreState>,
    request: JobRequest,
) -> Result<JobPlan, CommandError> {
    Ok(engine(&state)?.plan(request).await?)
}

/// Avvia un'operazione (ripete il preflight; `PREFLIGHT_BLOCKED` se non può partire).
#[tauri::command]
pub async fn start_job(
    state: State<'_, CoreState>,
    request: JobRequest,
) -> Result<JobSummary, CommandError> {
    Ok(engine(&state)?.start(request).await?)
}

/// Annulla un job in corso (`false` se è già terminato).
#[tauri::command]
pub async fn cancel_job(state: State<'_, CoreState>, job_id: String) -> Result<bool, CommandError> {
    Ok(engine(&state)?.cancel(&job_id))
}

/// Gli ultimi job, dal più recente.
#[tauri::command]
pub async fn list_jobs(
    state: State<'_, CoreState>,
    limit: u32,
) -> Result<Vec<JobSummary>, CommandError> {
    let engine = engine(&state)?.clone();
    tauri::async_runtime::spawn_blocking(move || engine.list_jobs(limit.clamp(1, 500)))
        .await
        .map_err(|e| CommandError::new("INTERNAL_PANIC", e.to_string()))?
        .map_err(Into::into)
}

/// Un job.
#[tauri::command]
pub async fn get_job(
    state: State<'_, CoreState>,
    job_id: String,
) -> Result<JobSummary, CommandError> {
    Ok(engine(&state)?.job(&job_id)?)
}

/// Segue il log di un job: lo storico e poi le nuove righe arrivano sul canale a lotti
/// (~50 ms). Restituisce l'id della sottoscrizione per `unsubscribe_job_log`.
#[tauri::command]
pub async fn subscribe_job_log(
    state: State<'_, CoreState>,
    job_id: String,
    channel: Channel<LogBatch>,
) -> Result<u32, CommandError> {
    let core = core(&state)?;
    let engine = engine(&state)?.clone();
    let (backlog, live) = engine.subscribe_logs(&job_id);
    let id = core.next_subscription.fetch_add(1, Ordering::Relaxed);
    let token = CancellationToken::new();
    if let Ok(mut subs) = core.log_subscriptions.lock() {
        subs.insert(id, token.clone());
    }
    tauri::async_runtime::spawn(async move {
        for chunk in backlog.chunks(BACKLOG_CHUNK) {
            let batch = LogBatch {
                job_id: job_id.clone(),
                lines: chunk.to_vec(),
                dropped: 0,
            };
            if channel.send(batch).is_err() {
                return;
            }
        }
        if let Some(rx) = live {
            tokio::select! {
                () = batch_lines(job_id, rx, LOG_BATCH_INTERVAL, |batch| channel.send(batch).is_ok()) => {}
                () = token.cancelled() => {}
            }
        }
    });
    Ok(id)
}

/// Smette di seguire un log.
#[tauri::command]
pub async fn unsubscribe_job_log(
    state: State<'_, CoreState>,
    subscription: u32,
) -> Result<(), CommandError> {
    let core = core(&state)?;
    if let Ok(mut subs) = core.log_subscriptions.lock()
        && let Some(token) = subs.remove(&subscription)
    {
        token.cancel();
    }
    Ok(())
}

/// Log completo (dal file) di un tentativo di uno step.
#[tauri::command]
pub async fn read_step_log(
    state: State<'_, CoreState>,
    job_id: String,
    step_id: String,
    attempt: u32,
    max_lines: u32,
) -> Result<LogPage, CommandError> {
    let engine = engine(&state)?.clone();
    tauri::async_runtime::spawn_blocking(move || {
        engine.read_log(
            &job_id,
            &step_id,
            attempt.max(1),
            max_lines.clamp(1, 200_000) as usize,
        )
    })
    .await
    .map_err(|e| CommandError::new("INTERNAL_PANIC", e.to_string()))?
    .map_err(|e| CommandError::new("LOG_NOT_FOUND", e.to_string()))
}

/// Report Markdown di uno step fallito (§8.6).
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ErrorReportView {
    /// Percorso del file.
    pub path: String,
    /// Contenuto Markdown.
    pub markdown: String,
}

/// Il report di uno step fallito.
#[tauri::command]
pub async fn get_error_report(
    state: State<'_, CoreState>,
    job_id: String,
    step_id: String,
) -> Result<ErrorReportView, CommandError> {
    let (path, markdown) = engine(&state)?.error_report(&job_id, &step_id)?;
    Ok(ErrorReportView {
        path: path.display().to_string(),
        markdown,
    })
}

/// Archivia gli errori aperti dei servizi di un nodo; restituisce quanti ne ha chiusi.
#[tauri::command]
pub async fn archive_errors(
    state: State<'_, CoreState>,
    node_id: String,
) -> Result<u32, CommandError> {
    let closed = engine(&state)?.archive_errors(&node_id)?;
    Ok(u32::try_from(closed).unwrap_or(u32::MAX))
}

/// Unione dei branch dei servizi di un nodo (dialog di cambio branch, §7.1).
#[tauri::command]
pub async fn list_branches(
    state: State<'_, CoreState>,
    node_id: String,
) -> Result<BranchUnion, CommandError> {
    Ok(engine(&state)?.list_branches(&node_id).await?)
}

/// Apre la cartella dei log di un job nel file manager.
#[tauri::command]
pub async fn open_job_folder(
    app: AppHandle,
    state: State<'_, CoreState>,
    job_id: String,
) -> Result<(), CommandError> {
    let dir = engine(&state)?.job_dir(&job_id)?;
    app.opener()
        .open_path(dir.display().to_string(), None::<&str>)
        .map_err(|e| CommandError::new("PROCESS_SPAWN_FAILED", e.to_string()))
}

// --- Docker (Fase 4) ----------------------------------------------------------------------

/// Stato di Docker per la barra superiore: CLI, daemon (letto con l'API) e buildx.
/// Chiamato all'avvio, al ritorno del focus e su richiesta: nessun polling.
#[tauri::command]
pub async fn docker_status() -> Result<DockerStatus, CommandError> {
    Ok(docker::status().await)
}

/// Configurazione Docker di un progetto: impostazioni della UI, valori di
/// `archimede.toml`, target con le impostazioni effettive e i tag che verrebbero
/// prodotti. Dei build arg segreti si dice solo se hanno un valore nel keyring.
#[tauri::command]
pub async fn get_docker_config(
    state: State<'_, CoreState>,
    project_id: String,
) -> Result<DockerConfigView, CommandError> {
    on_workspace(&state, move |ws| {
        Ok(ws.docker_config(&project_id, &KeyringStore)?)
    })
    .await
}

/// Salva le impostazioni Docker della UI di un progetto. I valori dei build arg segreti
/// (`secretValues`, per nome) vanno solo nel keyring di sistema; una stringa vuota
/// elimina il valore salvato.
#[tauri::command]
pub async fn set_docker_config(
    state: State<'_, CoreState>,
    project_id: String,
    settings: DockerSettings,
    secret_values: BTreeMap<String, String>,
) -> Result<DockerConfigView, CommandError> {
    on_workspace(&state, move |ws| {
        Ok(ws.set_docker_settings(&project_id, &settings, &secret_values, &KeyringStore)?)
    })
    .await
}

// --- AI (Fase 5) ---------------------------------------------------------------------------

/// Stato del provider AI (installato, versione, accesso; con `models` anche i modelli
/// del piano). Senza `refresh` riusa una verifica recente: la UI lo chiede all'avvio e al
/// ritorno del focus, mai a intervalli.
#[tauri::command]
pub async fn ai_health(
    state: State<'_, CoreState>,
    models: bool,
    refresh: bool,
) -> Result<ProviderHealth, CommandError> {
    Ok(engine(&state)?.ai_health(models, refresh).await)
}

/// Le ultime sessioni AI, dalla più recente.
#[tauri::command]
pub async fn list_ai_sessions(
    state: State<'_, CoreState>,
    limit: u32,
) -> Result<Vec<AiSession>, CommandError> {
    let engine = engine(&state)?.clone();
    tauri::async_runtime::spawn_blocking(move || engine.ai_sessions(limit.clamp(1, 200)))
        .await
        .map_err(|e| CommandError::new("INTERNAL_PANIC", e.to_string()))?
        .map_err(Into::into)
}

/// Una sessione AI.
#[tauri::command]
pub async fn get_ai_session(
    state: State<'_, CoreState>,
    session_id: String,
) -> Result<AiSession, CommandError> {
    Ok(engine(&state)?.ai_session(&session_id)?)
}

/// Diff unificato del fix proposto da una sessione AI.
#[tauri::command]
pub async fn get_ai_diff(
    state: State<'_, CoreState>,
    session_id: String,
) -> Result<String, CommandError> {
    Ok(engine(&state)?.ai_diff(&session_id).await?)
}

/// Accetta il fix di una sessione: il repository resta sul branch di fix.
#[tauri::command]
pub async fn accept_ai_fix(
    state: State<'_, CoreState>,
    session_id: String,
) -> Result<AiSession, CommandError> {
    Ok(engine(&state)?.ai_accept(&session_id)?)
}

/// Messaggio di commit proposto dall'AI per le modifiche di un servizio (dialog del push
/// con commit). Usa il modello scelto per i commit o il più leggero disponibile; non tocca
/// il repository.
#[tauri::command]
pub async fn ai_commit_message(
    state: State<'_, CoreState>,
    service_id: String,
    options: CommitMessageOptions,
) -> Result<CommitMessageDraft, CommandError> {
    Ok(engine(&state)?
        .ai_commit_message(&service_id, options)
        .await?)
}

// --- GitHub (Fase 6) -----------------------------------------------------------------------

/// Stato dell'autenticazione GitHub. Con `refresh` rilegge il token (`gh auth token`, poi
/// keyring) e lo verifica.
#[tauri::command]
pub async fn github_auth_status(
    state: State<'_, CoreState>,
    refresh: bool,
) -> Result<GithubAuthStatus, CommandError> {
    let core = core(&state)?;
    if refresh {
        Ok(core.github.authenticate(core.engine.as_ref().ok()).await)
    } else {
        Ok(core.github.status())
    }
}

/// Salva nel keyring il token GitHub inserito dall'utente (`None`: lo elimina), poi
/// rifà l'autenticazione. Il token non torna mai alla UI.
#[tauri::command]
pub async fn set_github_token(
    state: State<'_, CoreState>,
    token: Option<String>,
) -> Result<GithubAuthStatus, CommandError> {
    let core = core(&state)?;
    core.github
        .set_token(token, core.engine.as_ref().ok())
        .await
        .map_err(|e| CommandError::new(&e.code, e.to_string()))
}

/// Servizi visibili nella UI (polling adattivo), servizi di sfondo dentro le bolle a
/// schermo (solo ogni 5 minuti) e pagina visibile; con il focus della finestra (dagli
/// eventi nativi) si interroga GitHub (§10.3).
#[tauri::command]
pub async fn github_watch(
    state: State<'_, CoreState>,
    visible: Vec<String>,
    background: Vec<String>,
    shown: bool,
) -> Result<(), CommandError> {
    core(&state)?.github.watch(
        visible.into_iter().collect(),
        background.into_iter().collect(),
        shown,
    );
    Ok(())
}

/// Rilegge subito lo stato GitHub di un servizio.
#[tauri::command]
pub async fn github_refresh(
    state: State<'_, CoreState>,
    service_id: String,
) -> Result<(), CommandError> {
    core(&state)?.github.monitor.refresh(&service_id);
    Ok(())
}

/// Ultimi stati GitHub noti dei servizi.
#[tauri::command]
pub async fn github_statuses(
    state: State<'_, CoreState>,
) -> Result<Vec<GithubServiceStatus>, CommandError> {
    Ok(core(&state)?.github.monitor.statuses())
}

/// Apre nel browser un link di GitHub (run, job, pull request). Solo `https://github.com/`.
#[tauri::command]
pub async fn open_github_link(app: AppHandle, url: String) -> Result<(), CommandError> {
    if !is_github_link(&url) {
        return Err(CommandError::new("GH_NOT_FOUND", "link GitHub non valido"));
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| CommandError::new("PROCESS_SPAWN_FAILED", e.to_string()))
}

fn is_github_link(url: &str) -> bool {
    url.len() < 2048
        && url
            .strip_prefix("https://github.com/")
            .is_some_and(|rest| !rest.is_empty())
        && !url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_github_links_are_opened() {
        assert!(is_github_link(
            "https://github.com/acme/shop/actions/runs/1"
        ));
        assert!(!is_github_link("https://github.com/"));
        assert!(!is_github_link("https://github.com.evil.io/x"));
        assert!(!is_github_link("http://github.com/acme"));
        assert!(!is_github_link("file:///etc/passwd"));
        assert!(!is_github_link("https://github.com/a b"));
    }
}
