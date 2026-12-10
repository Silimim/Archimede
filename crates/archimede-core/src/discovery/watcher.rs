//! Watcher del filesystem con debounce (§5.1 punto 5).
//!
//! Osserva le radici del workspace (ricorsivamente) e le cartelle git esterne alle radici
//! (worktree collegati). Gli eventi, raggruppati dal debouncer, arrivano come insieme di
//! percorsi a un thread dedicato che li passa al gestore: chi riceve i percorsi può
//! quindi lavorare a lungo senza bloccare il debouncer, e fermare il watcher non attende
//! mai il gestore.
//!
//! Nota (Linux): con inotify la sorveglianza ricorsiva registra ogni sottocartella; su
//! alberi enormi può servire alzare `fs.inotify.max_user_watches`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use notify::RecursiveMode;
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};

use crate::{Error, Result};

/// Attesa di quiete prima di consegnare un lotto di eventi.
pub const DEBOUNCE: Duration = Duration::from_millis(400);

/// Cosa osservare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchTarget {
    /// Cartella.
    pub path: PathBuf,
    /// Anche le sottocartelle.
    pub recursive: bool,
}

/// Watcher attivo: si ferma quando viene rilasciato.
pub struct FsWatcher {
    debouncer: Option<Debouncer<notify::RecommendedWatcher, RecommendedCache>>,
    worker: Option<JoinHandle<()>>,
    watched: Vec<WatchTarget>,
}

impl std::fmt::Debug for FsWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FsWatcher")
            .field("watched", &self.watched)
            .finish_non_exhaustive()
    }
}

impl FsWatcher {
    /// Avvia il watcher su `targets`; `handler` riceve ogni lotto di percorsi modificati.
    /// I target che non si possono osservare (es. cartella sparita) sono saltati con un
    /// avviso nei log.
    ///
    /// # Errors
    ///
    /// [`Error::Watcher`] se il backend del sistema operativo non è disponibile.
    pub fn start<F>(targets: &[WatchTarget], mut handler: F) -> Result<Self>
    where
        F: FnMut(BTreeSet<PathBuf>) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<BTreeSet<PathBuf>>();
        let mut debouncer =
            new_debouncer(
                DEBOUNCE,
                None,
                move |result: DebounceEventResult| match result {
                    Ok(events) => {
                        let paths: BTreeSet<PathBuf> = events
                            .into_iter()
                            .flat_map(|e| e.event.paths.clone())
                            .collect();
                        if !paths.is_empty() {
                            let _ = tx.send(paths);
                        }
                    }
                    Err(errors) => {
                        for error in errors {
                            tracing::warn!(%error, "errore del watcher");
                        }
                    }
                },
            )
            .map_err(|e| Error::Watcher(e.to_string()))?;

        let mut watched = Vec::new();
        for target in targets {
            let mode = if target.recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            match debouncer.watch(&target.path, mode) {
                Ok(()) => watched.push(target.clone()),
                Err(error) => {
                    tracing::warn!(path = %target.path.display(), %error, "cartella non osservabile");
                }
            }
        }

        let worker = std::thread::Builder::new()
            .name("archimede-watcher".into())
            .spawn(move || {
                // Il canale si chiude quando il debouncer (che possiede il mittente) viene
                // fermato: il thread termina da solo.
                while let Ok(mut paths) = rx.recv() {
                    // Accorpa i lotti arrivati mentre il precedente era in lavorazione.
                    while let Ok(more) = rx.try_recv() {
                        paths.extend(more);
                    }
                    handler(paths);
                }
            })
            .map_err(|e| Error::Watcher(e.to_string()))?;

        tracing::info!(targets = watched.len(), "watcher avviato");
        Ok(Self {
            debouncer: Some(debouncer),
            worker: Some(worker),
            watched,
        })
    }

    /// Cartelle effettivamente osservate.
    pub fn watched(&self) -> &[WatchTarget] {
        &self.watched
    }
}

impl Drop for FsWatcher {
    fn drop(&mut self) {
        if let Some(debouncer) = self.debouncer.take() {
            debouncer.stop_nonblocking();
        }
        // Il thread di lavoro termina da solo alla chiusura del canale; non lo si attende
        // per non bloccare chi ferma il watcher (potrebbe essere il thread stesso).
        drop(self.worker.take());
    }
}
