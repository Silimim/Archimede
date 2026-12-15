//! Stato condiviso dell'app: inizializzazione del core all'avvio.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use archimede_core::discovery::Workspace;
use archimede_core::engine::model::{JobStatus, JobSummary, OpsOverlay, Resource, StepStatus};
use archimede_core::engine::{Engine, EngineConfig, EngineEvent, EngineSink};
use archimede_core::logging::{self, LogGuard};
use archimede_core::model::WorkspaceEvent;
use archimede_core::{AppPaths, Database};
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_specta::Event;
use tokio_util::sync::CancellationToken;

use crate::events::{AiSessionChanged, JobFinished, JobUpdated, NodeHealthChanged, TreeChanged};
use crate::github::Github;

/// Il core inizializzato, oppure il motivo per cui non è stato possibile farlo.
///
/// Un errore di avvio non chiude l'app in silenzio: la UI parte comunque e mostra il
/// problema (nessuna operazione muta, §8.1).
pub enum CoreState {
    Ready(Core),
    Failed(String),
}

pub struct Core {
    pub paths: AppPaths,
    pub db: Arc<Mutex<Database>>,
    pub workspace: Workspace,
    /// Operation Engine (con una sua connessione al database), o il motivo per cui non
    /// è partito: le altre funzioni restano disponibili.
    pub engine: Result<Engine, String>,
    /// Sottoscrizioni attive ai log dei job (id → annullamento).
    pub log_subscriptions: Mutex<HashMap<u32, CancellationToken>>,
    pub next_subscription: AtomicU32,
    /// Handle dell'app, disponibile dopo il `setup` di Tauri: serve per emettere gli
    /// eventi del workspace verso la UI.
    pub app: Arc<OnceLock<AppHandle>>,
    /// GitHub: autenticazione e monitor della CI (Fase 6).
    pub github: Arc<Github>,
}

/// Lavoro sul workspace chiesto dall'engine, eseguito in ordine su un thread dedicato
/// (l'engine non aspetta il workspace).
enum WorkspaceTask {
    Overlay(OpsOverlay),
    RefreshGit(Vec<String>),
}

impl CoreState {
    /// Risolve i percorsi, avvia il logging, apre il database, il workspace (dalla
    /// cache dell'ultima scansione) e l'engine.
    pub fn init() -> (Self, Option<LogGuard>) {
        let paths = match AppPaths::resolve().and_then(|p| p.ensure_dirs().map(|()| p)) {
            Ok(paths) => paths,
            Err(err) => {
                eprintln!("Archimede: impossibile preparare le cartelle dei dati: {err}");
                return (Self::Failed(err.to_string()), None);
            }
        };

        let guard = match logging::init(&paths.logs_dir()) {
            Ok(guard) => Some(guard),
            Err(err) => {
                eprintln!("Archimede: logging su file non disponibile: {err}");
                None
            }
        };

        tracing::info!(
            version = env!("CARGO_PKG_VERSION"),
            data_dir = %paths.data_dir().display(),
            "avvio di Archimede"
        );

        let db = match Database::open(&paths.database_file()) {
            Ok(db) => Arc::new(Mutex::new(db)),
            Err(err) => {
                tracing::error!(%err, "apertura del database fallita");
                return (Self::Failed(err.to_string()), guard);
            }
        };

        let app: Arc<OnceLock<AppHandle>> = Arc::new(OnceLock::new());
        let github_slot: Arc<OnceLock<Arc<Github>>> = Arc::new(OnceLock::new());
        let sink_app = Arc::clone(&app);
        let sink_github = Arc::clone(&github_slot);
        let sink = Arc::new(move |event: WorkspaceEvent| {
            // Branch, HEAD o servizi possono essere cambiati: GitHub ricalcola cosa
            // controllare (su un suo thread).
            if let Some(github) = sink_github.get() {
                github.refresh_targets();
            }
            let Some(handle) = sink_app.get() else {
                return;
            };
            let result = match event {
                WorkspaceEvent::TreeChanged(change) => TreeChanged(change).emit(handle),
                WorkspaceEvent::NodeHealthChanged(change) => NodeHealthChanged(change).emit(handle),
            };
            if let Err(err) = result {
                tracing::warn!(%err, "evento verso la UI non inviato");
            }
        });

        let workspace = match Workspace::open(Arc::clone(&db), sink) {
            Ok(workspace) => workspace,
            Err(err) => {
                tracing::error!(%err, "apertura del workspace fallita");
                return (Self::Failed(err.to_string()), guard);
            }
        };
        let engine = open_engine(&paths, &workspace, &app);
        let github = Github::start(&workspace, engine.as_ref().ok().cloned(), Arc::clone(&app));
        let _ = github_slot.set(Arc::clone(&github));
        let state = Self::Ready(Core {
            paths,
            db,
            workspace,
            engine,
            log_subscriptions: Mutex::default(),
            next_subscription: AtomicU32::new(1),
            app,
            github,
        });
        (state, guard)
    }
}

fn open_engine(
    paths: &AppPaths,
    workspace: &Workspace,
    app: &Arc<OnceLock<AppHandle>>,
) -> Result<Engine, String> {
    let (config, warning) = EngineConfig::load(&paths.config_file());
    if let Some(warning) = warning {
        tracing::warn!(%warning, "configurazione dell'engine non valida: uso i valori predefiniti");
    }
    let (tx, rx) = mpsc::channel::<WorkspaceTask>();
    spawn_workspace_worker(workspace.clone(), rx);
    let sink_app = Arc::clone(app);
    let sink: EngineSink = Arc::new(move |event| on_engine_event(&sink_app, &tx, event));
    let db = Database::open(&paths.database_file()).map_err(|e| e.to_string())?;
    let engine = Engine::open(
        db,
        paths.runs_dir(),
        config,
        Arc::new(workspace.clone()),
        sink,
        tauri::async_runtime::handle().inner().clone(),
    )
    .map_err(|e| {
        tracing::error!(%e, "avvio dell'engine fallito");
        e.to_string()
    })?;
    // Errori rimasti aperti dalla sessione precedente.
    workspace.set_operations(engine.overlay());
    Ok(engine)
}

/// Thread che applica al workspace overlay e riletture git in ordine; tra più overlay in
/// coda vale solo l'ultimo. A riposo resta bloccato sul canale (nessun consumo di CPU).
fn spawn_workspace_worker(workspace: Workspace, rx: Receiver<WorkspaceTask>) {
    let spawned = std::thread::Builder::new()
        .name("archimede-ops".into())
        .spawn(move || {
            while let Ok(task) = rx.recv() {
                let mut overlay = None;
                let mut refresh = BTreeSet::new();
                for task in std::iter::once(task).chain(rx.try_iter()) {
                    match task {
                        WorkspaceTask::Overlay(ops) => overlay = Some(ops),
                        WorkspaceTask::RefreshGit(paths) => refresh.extend(paths),
                    }
                }
                if !refresh.is_empty() {
                    workspace.refresh_git(&refresh.into_iter().collect::<Vec<_>>());
                }
                if let Some(ops) = overlay {
                    workspace.set_operations(ops);
                }
            }
        });
    if let Err(err) = spawned {
        tracing::error!(%err, "thread delle operazioni non avviato");
    }
}

fn on_engine_event(app: &OnceLock<AppHandle>, tx: &Sender<WorkspaceTask>, event: EngineEvent) {
    match event {
        EngineEvent::Overlay(ops) => {
            let _ = tx.send(WorkspaceTask::Overlay(ops));
        }
        EngineEvent::JobUpdated(summary) => {
            if let Some(handle) = app.get()
                && let Err(err) = JobUpdated(summary).emit(handle)
            {
                tracing::warn!(%err, "job_updated non inviato");
            }
        }
        EngineEvent::AiSession(session) => {
            if let Some(handle) = app.get()
                && let Err(err) = AiSessionChanged(*session).emit(handle)
            {
                tracing::warn!(%err, "ai_session_changed non inviato");
            }
        }
        EngineEvent::JobFinished(summary) => {
            // Build e push non cambiano lo stato git: niente da rileggere. Le sessioni AI
            // sì (branch di fix, stash), quindi si rileggono anche quelle.
            let paths: BTreeSet<String> = summary
                .steps
                .iter()
                .filter(|s| matches!(s.resource, Resource::Git | Resource::Ai))
                .map(|s| s.service.path.clone())
                .collect();
            if !paths.is_empty() {
                let _ = tx.send(WorkspaceTask::RefreshGit(paths.into_iter().collect()));
            }
            let Some(handle) = app.get() else {
                return;
            };
            notify_if_unfocused(handle, &summary);
            if let Err(err) = JobFinished(summary).emit(handle) {
                tracing::warn!(%err, "job_finished non inviato");
            }
        }
    }
}

/// Notifica di sistema a fine job se la finestra non ha il focus (§6.5).
fn notify_if_unfocused(app: &AppHandle, job: &JobSummary) {
    let focused = app
        .get_webview_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false);
    if focused {
        return;
    }
    let services = |pred: &dyn Fn(StepStatus) -> bool| {
        let ids: BTreeSet<&str> = job
            .steps
            .iter()
            .filter(|s| pred(s.status))
            .map(|s| s.service.id.as_str())
            .collect();
        u32::try_from(ids.len()).unwrap_or(u32::MAX)
    };
    let total = services(&|_| true);
    let failed = services(&|s| s == StepStatus::Failed);
    let body = match job.status {
        JobStatus::Succeeded => format!("Completato su {total} {}", plural(total)),
        JobStatus::PartiallyFailed | JobStatus::Failed => {
            format!("{failed} di {total} {} con errori", plural(total))
        }
        JobStatus::Cancelled => "Annullato".to_owned(),
        JobStatus::Interrupted => "Interrotto".to_owned(),
        JobStatus::Running => return,
    };
    if let Err(err) = app
        .notification()
        .builder()
        .title(&job.title)
        .body(body)
        .show()
    {
        tracing::warn!(%err, "notifica di sistema non mostrata");
    }
}

fn plural(n: u32) -> &'static str {
    if n == 1 { "servizio" } else { "servizi" }
}
