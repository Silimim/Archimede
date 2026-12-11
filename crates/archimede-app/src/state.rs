//! Stato condiviso dell'app: inizializzazione del core all'avvio.

use std::sync::{Arc, Mutex, OnceLock};

use archimede_core::discovery::Workspace;
use archimede_core::logging::{self, LogGuard};
use archimede_core::model::WorkspaceEvent;
use archimede_core::{AppPaths, Database};
use tauri::AppHandle;
use tauri_specta::Event;

use crate::events::{NodeHealthChanged, TreeChanged};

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
    /// Handle dell'app, disponibile dopo il `setup` di Tauri: serve per emettere gli
    /// eventi del workspace verso la UI.
    pub app: Arc<OnceLock<AppHandle>>,
}

impl CoreState {
    /// Risolve i percorsi, avvia il logging, apre il database e il workspace (dalla
    /// cache dell'ultima scansione).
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
        let sink_app = Arc::clone(&app);
        let sink = Arc::new(move |event: WorkspaceEvent| {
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

        let state = match Workspace::open(Arc::clone(&db), sink) {
            Ok(workspace) => Self::Ready(Core {
                paths,
                db,
                workspace,
                app,
            }),
            Err(err) => {
                tracing::error!(%err, "apertura del workspace fallita");
                Self::Failed(err.to_string())
            }
        };
        (state, guard)
    }
}
