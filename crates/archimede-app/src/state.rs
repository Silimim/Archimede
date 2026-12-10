//! Stato condiviso dell'app: inizializzazione del core all'avvio.

use std::sync::Mutex;

use archimede_core::logging::{self, LogGuard};
use archimede_core::{AppPaths, Database};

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
    pub db: Mutex<Database>,
}

impl CoreState {
    /// Risolve i percorsi, avvia il logging e apre il database.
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

        let state = match Database::open(&paths.database_file()) {
            Ok(db) => Self::Ready(Core {
                paths,
                db: Mutex::new(db),
            }),
            Err(err) => {
                tracing::error!(%err, "apertura del database fallita");
                Self::Failed(err.to_string())
            }
        };
        (state, guard)
    }
}
