//! Watcher del filesystem con debounce (§5.1 punto 5).
//!
//! Osserva le radici del workspace (ricorsivamente) e le cartelle git esterne alle radici
//! (worktree collegati). Gli eventi, raggruppati dal debouncer, arrivano come insieme di
//! percorsi a un thread dedicato che li passa al gestore: chi riceve i percorsi può
//! quindi lavorare a lungo senza bloccare il debouncer, e fermare il watcher non attende
//! mai il gestore.
//!
//! Costi (§12.2, CPU a riposo ~0%):
//! - Il debouncer usa [`NoCache`]: la cache degli ID dei file (`FileIdMap`, quella
//!   raccomandata su Windows e macOS) visita **tutto** l'albero osservato all'avvio e a
//!   ogni evento di "rescan", seguendo i link e leggendo l'ID di ogni file. Con una
//!   radice ampia (`node_modules`, `target`, volumi Docker) significava minuti di avvio,
//!   centinaia di MB e un ciclo continuo: la visita tiene occupato il thread di notify,
//!   il buffer del sistema operativo trabocca, arriva un nuovo rescan e la visita
//!   riparte. La cache serve solo ad abbinare le rinomine, che qui non servono: conta
//!   l'insieme dei percorsi toccati.
//! - I percorsi dentro cartelle pesanti ([`is_noise`]: `node_modules`, `target`, …,
//!   `.git/objects`) vengono scartati prima di svegliare il gestore.
//! - Se il sistema operativo perde eventi (buffer pieno) il lotto è marcato
//!   [`WatchBatch::rescan`]: chi lo riceve deve rileggere tutto.
//!
//! - Dove il sistema operativo non osserva le sottocartelle da sé (Linux con inotify, BSD
//!   con kqueue) la ricorsione è emulata: ogni cartella va registrata. Invece di lasciarlo
//!   fare a notify (che registrerebbe anche `node_modules`, `target`, …) le cartelle si
//!   registrano qui una per una, senza quelle rumorose, e quelle create dopo si aggiungono
//!   quando compaiono negli eventi. Su Windows e macOS la ricorsione è nativa (un solo
//!   handle per radice).

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use notify::RecursiveMode;
use notify_debouncer_full::{DebounceEventResult, Debouncer, NoCache, new_debouncer_opt};

use super::pathkey::{self, is_within, path_key};
use super::scan;
use crate::{Error, Result};

/// Attesa di quiete prima di consegnare un lotto di eventi.
pub const DEBOUNCE: Duration = Duration::from_millis(400);

/// Il backend del sistema operativo osserva da sé le sottocartelle.
pub const NATIVE_RECURSION: bool = cfg!(any(target_os = "windows", target_os = "macos"));

/// Sottocartelle di `.git` che cambiano senza effetti sullo stato mostrato.
pub const GIT_NOISE_DIRS: &[&str] = &["objects", "logs", "hooks", "info", "lfs", "modules"];

/// Cosa osservare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchTarget {
    /// Cartella.
    pub path: PathBuf,
    /// Anche le sottocartelle.
    pub recursive: bool,
}

/// Un lotto di modifiche consegnato al gestore.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchBatch {
    /// Percorsi modificati (già senza rumore).
    pub paths: BTreeSet<PathBuf>,
    /// Il sistema operativo ha perso eventi: i percorsi non bastano, va riletto tutto.
    pub rescan: bool,
}

impl WatchBatch {
    fn is_empty(&self) -> bool {
        self.paths.is_empty() && !self.rescan
    }

    fn merge(&mut self, other: Self) {
        self.paths.extend(other.paths);
        self.rescan |= other.rescan;
    }
}

type Backend = Debouncer<notify::RecommendedWatcher, NoCache>;

/// Watcher attivo: si ferma quando viene rilasciato.
pub struct FsWatcher {
    debouncer: Arc<Mutex<Option<Backend>>>,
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

/// Il percorso relativo `rel` (separatore `/`) passa per una cartella il cui contenuto
/// non interessa mai: esclusioni predefinite della scansione (`node_modules`, `target`,
/// …) e le parti rumorose di `.git` ([`GIT_NOISE_DIRS`]).
pub fn is_noise(rel: &str) -> bool {
    let components: Vec<&str> = rel.split('/').filter(|c| !c.is_empty()).collect();
    components.iter().enumerate().any(|(i, c)| {
        if pathkey::names_equal(c, ".git") {
            components
                .get(i + 1)
                .is_some_and(|next| GIT_NOISE_DIRS.iter().any(|d| pathkey::names_equal(next, d)))
        } else {
            scan::is_default_excluded(c)
        }
    })
}

/// Cartelle da registrare una per una sotto `root` (ricorsione emulata): `root` e tutte le
/// sottocartelle, senza quelle rumorose ([`is_noise`]) e senza seguire i link.
pub fn emulated_dirs(root: &Path) -> Vec<PathBuf> {
    let root_key = path_key(root);
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        out.push(dir);
        for entry in entries.flatten() {
            // `file_type` non segue i link: un link a una cartella non viene visitato.
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let path = entry.path();
            let key = path_key(&path);
            if key.len() > root_key.len() && is_noise(&key[root_key.len()..]) {
                continue;
            }
            stack.push(path);
        }
    }
    out
}

/// Scarta i percorsi rumorosi rispetto al target (il più interno) che li contiene.
fn without_noise(
    target_keys: &[String],
    paths: impl IntoIterator<Item = PathBuf>,
) -> BTreeSet<PathBuf> {
    paths
        .into_iter()
        .filter(|path| {
            let key = path_key(path);
            let base = target_keys
                .iter()
                .filter(|t| is_within(&key, t))
                .max_by_key(|t| t.len());
            base.is_none_or(|base| !is_noise(&key[base.len()..]))
        })
        .collect()
}

impl FsWatcher {
    /// Avvia il watcher su `targets`; `handler` riceve ogni lotto di modifiche.
    /// I target che non si possono osservare (es. cartella sparita) sono saltati con un
    /// avviso nei log.
    ///
    /// # Errors
    ///
    /// [`Error::Watcher`] se il backend del sistema operativo non è disponibile.
    pub fn start<F>(targets: &[WatchTarget], handler: F) -> Result<Self>
    where
        F: FnMut(WatchBatch) + Send + 'static,
    {
        Self::start_with(targets, handler, !NATIVE_RECURSION)
    }

    /// Come [`FsWatcher::start`]; con `emulate` le cartelle dei target ricorsivi si
    /// registrano una per una (vedi [`emulated_dirs`]). Pubblico per i test su ogni OS.
    ///
    /// # Errors
    ///
    /// [`Error::Watcher`] se il backend del sistema operativo non è disponibile.
    pub fn start_with<F>(targets: &[WatchTarget], mut handler: F, emulate: bool) -> Result<Self>
    where
        F: FnMut(WatchBatch) + Send + 'static,
    {
        let started = std::time::Instant::now();
        let target_keys: Vec<String> = targets.iter().map(|t| path_key(&t.path)).collect();
        let (tx, rx) = mpsc::channel::<WatchBatch>();
        let config = notify_debouncer_full::Config::default().with_timeout(DEBOUNCE);
        let mut debouncer: Backend = new_debouncer_opt(
            config,
            move |result: DebounceEventResult| match result {
                Ok(events) => {
                    let rescan = events.iter().any(|e| e.event.need_rescan());
                    let raw = events.into_iter().flat_map(|e| e.event.paths);
                    let batch = WatchBatch {
                        paths: without_noise(&target_keys, raw),
                        rescan,
                    };
                    if rescan {
                        tracing::warn!(
                            "il sistema ha perso eventi del filesystem: si rilegge tutto"
                        );
                    }
                    if !batch.is_empty() {
                        let _ = tx.send(batch);
                    }
                }
                Err(errors) => {
                    for error in errors {
                        tracing::warn!(%error, "errore del watcher");
                    }
                }
            },
            NoCache,
        )
        .map_err(|e| Error::Watcher(e.to_string()))?;

        let mut watched = Vec::new();
        // Ricorsione emulata: cartelle registrate (per non ripetere) e radici ricorsive.
        let mut emulated: HashSet<PathBuf> = HashSet::new();
        let mut recursive_roots: Vec<String> = Vec::new();
        for target in targets {
            let ok = if emulate && target.recursive {
                let dirs = emulated_dirs(&target.path);
                let ok = !dirs.is_empty()
                    && add_watches(&mut debouncer, dirs.iter().cloned(), &mut emulated) > 0;
                if ok {
                    recursive_roots.push(path_key(&target.path));
                }
                ok
            } else {
                let mode = if target.recursive {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                };
                match debouncer.watch(&target.path, mode) {
                    Ok(()) => true,
                    Err(error) => {
                        tracing::warn!(path = %target.path.display(), %error, "cartella non osservabile");
                        false
                    }
                }
            };
            if ok {
                watched.push(target.clone());
            }
        }
        let registered = emulated.len();
        let debouncer = Arc::new(Mutex::new(Some(debouncer)));

        let worker_debouncer = Arc::clone(&debouncer);
        let worker = std::thread::Builder::new()
            .name("archimede-watcher".into())
            .spawn(move || {
                // Il canale si chiude quando il debouncer (che possiede il mittente) viene
                // fermato: il thread termina da solo.
                while let Ok(mut batch) = rx.recv() {
                    // Accorpa i lotti arrivati mentre il precedente era in lavorazione.
                    while let Ok(more) = rx.try_recv() {
                        batch.merge(more);
                    }
                    if !recursive_roots.is_empty() {
                        watch_new_dirs(&worker_debouncer, &batch, &recursive_roots, &mut emulated);
                    }
                    handler(batch);
                }
            })
            .map_err(|e| Error::Watcher(e.to_string()))?;

        tracing::info!(
            targets = watched.len(),
            emulated_dirs = registered,
            ms = started.elapsed().as_millis() as u64,
            "watcher avviato"
        );
        Ok(Self {
            debouncer,
            worker: Some(worker),
            watched,
        })
    }

    /// Cartelle effettivamente osservate.
    pub fn watched(&self) -> &[WatchTarget] {
        &self.watched
    }
}

/// Registra le cartelle non ancora osservate (non ricorsive); restituisce quante.
fn add_watches(
    debouncer: &mut Backend,
    dirs: impl IntoIterator<Item = PathBuf>,
    registered: &mut HashSet<PathBuf>,
) -> usize {
    let mut added = 0;
    for dir in dirs {
        if registered.contains(&dir) {
            continue;
        }
        match debouncer.watch(&dir, RecursiveMode::NonRecursive) {
            Ok(()) => {
                registered.insert(dir);
                added += 1;
            }
            // Cartella già sparita o limite di inotify: si prosegue con le altre.
            Err(error) => {
                tracing::debug!(path = %dir.display(), %error, "cartella non osservabile")
            }
        }
    }
    added
}

/// Ricorsione emulata: le cartelle nuove (non rumorose, dentro una radice ricorsiva)
/// comparse nel lotto vengono registrate con le loro sottocartelle.
fn watch_new_dirs(
    debouncer: &Mutex<Option<Backend>>,
    batch: &WatchBatch,
    roots: &[String],
    registered: &mut HashSet<PathBuf>,
) {
    let fresh: Vec<&PathBuf> = batch
        .paths
        .iter()
        .filter(|p| !registered.contains(*p))
        .filter(|p| roots.iter().any(|r| is_within(&path_key(p), r)))
        .filter(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()))
        .collect();
    if fresh.is_empty() {
        return;
    }
    let mut guard = debouncer.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(backend) = guard.as_mut() else {
        return;
    };
    for dir in fresh {
        // I percorsi del lotto sono già senza rumore; le sottocartelle si filtrano qui.
        let mut dirs = emulated_dirs(dir);
        if dirs.is_empty() {
            dirs.push(dir.clone());
        }
        add_watches(backend, dirs, registered);
    }
}

impl Drop for FsWatcher {
    fn drop(&mut self) {
        let taken = self
            .debouncer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(debouncer) = taken {
            debouncer.stop_nonblocking();
        }
        // Il thread di lavoro termina da solo alla chiusura del canale; non lo si attende
        // per non bloccare chi ferma il watcher (potrebbe essere il thread stesso).
        drop(self.worker.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_recognized() {
        assert!(is_noise("/shop/api/node_modules/x/index.js"));
        assert!(is_noise("/shop/api/target/debug/a"));
        assert!(is_noise("/shop/api/.git/objects/ab/cdef"));
        assert!(is_noise("/shop/api/.git/logs/HEAD"));
        assert!(is_noise("/node_modules"));
        assert!(!is_noise("/shop/api/.git/HEAD"));
        assert!(!is_noise("/shop/api/.git/refs/heads/main"));
        assert!(!is_noise("/shop/api/.git"));
        assert!(!is_noise("/shop/api/src/main.rs"));
        assert!(!is_noise("/shop/api/objects/x"));
        assert!(!is_noise(""));
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn heavy_directories_never_reach_the_handler() {
        let tmp = tempfile::tempdir().unwrap();
        let mut base = tmp.path().to_path_buf();
        if cfg!(target_os = "macos") {
            // FSEvents riporta i percorsi reali (/private/var/...).
            base = base.canonicalize().unwrap();
        }
        let modules = base.join("api/node_modules/pkg");
        let objects = base.join("api/.git/objects/ab");
        for dir in [&modules, &objects, &base.join("api/src")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let (tx, rx) = mpsc::channel();
        let target = WatchTarget {
            path: base.clone(),
            recursive: true,
        };
        let watcher = FsWatcher::start(&[target], move |batch| {
            let _ = tx.send(batch);
        })
        .unwrap();
        std::thread::sleep(Duration::from_millis(300));

        for i in 0..200 {
            std::fs::write(modules.join(format!("f{i}.js")), "x").unwrap();
            std::fs::write(objects.join(format!("{i:038}")), "x").unwrap();
        }
        let noisy = rx.recv_timeout(Duration::from_secs(2));
        assert!(noisy.is_err(), "lotto inatteso: {noisy:?}");

        std::fs::write(base.join("api/src/main.rs"), "fn main() {}").unwrap();
        let batch = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(!batch.rescan);
        assert!(
            batch.paths.iter().any(|p| p.ends_with("main.rs")),
            "{batch:?}"
        );
        drop(watcher);
    }

    #[test]
    fn emulated_recursion_skips_heavy_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        for dir in [
            "api/src/bin",
            "api/node_modules/pkg/lib",
            "api/target/debug/deps",
            "api/.git/objects/ab",
            "api/.git/refs/heads",
        ] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        let keys: BTreeSet<String> = emulated_dirs(base)
            .iter()
            .map(|d| path_key(d)[path_key(base).len()..].to_owned())
            .collect();
        for wanted in [
            "",
            "/api",
            "/api/src",
            "/api/src/bin",
            "/api/.git",
            "/api/.git/refs/heads",
        ] {
            assert!(keys.contains(wanted), "manca {wanted:?} in {keys:?}");
        }
        assert!(
            keys.iter().all(|k| !k.contains("node_modules")
                && !k.contains("target")
                && !k.contains("objects")),
            "{keys:?}"
        );
    }

    #[test]
    fn emulated_recursion_follows_new_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let mut base = tmp.path().to_path_buf();
        if cfg!(target_os = "macos") {
            base = base.canonicalize().unwrap();
        }
        std::fs::create_dir_all(base.join("api/node_modules/pkg")).unwrap();
        let (tx, rx) = mpsc::channel();
        let target = WatchTarget {
            path: base.clone(),
            recursive: true,
        };
        let watcher = FsWatcher::start_with(
            &[target],
            move |batch| {
                let _ = tx.send(batch);
            },
            true,
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(300));

        // Rumore: nessuna registrazione dentro node_modules, nessun lotto.
        std::fs::write(base.join("api/node_modules/pkg/a.js"), "x").unwrap();
        let noisy = rx.recv_timeout(Duration::from_secs(2));
        assert!(noisy.is_err(), "lotto inatteso: {noisy:?}");

        // Una cartella creata dopo l'avvio entra nella sorveglianza.
        std::fs::create_dir_all(base.join("web/src")).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while rx.recv_timeout(Duration::from_millis(1500)).is_ok() {
            assert!(std::time::Instant::now() < deadline, "lotti senza fine");
        }
        std::fs::write(base.join("web/src/main.ts"), "x").unwrap();
        let mut seen = false;
        while let Ok(batch) = rx.recv_timeout(Duration::from_secs(5)) {
            if batch.paths.iter().any(|p| p.ends_with("main.ts")) {
                seen = true;
                break;
            }
        }
        assert!(seen, "modifica nella cartella nuova non vista");
        drop(watcher);
    }

    #[test]
    fn noise_is_relative_to_the_target() {
        // Una radice che si trova dentro una cartella "build" non è rumore.
        let base = std::env::temp_dir().join("build").join("radice");
        let keys = vec![path_key(&base)];
        let kept = without_noise(
            &keys,
            [
                base.join("api/src/main.rs"),
                base.join("api/node_modules/x.js"),
                std::env::temp_dir().join("altrove/node_modules/y.js"),
            ],
        );
        assert_eq!(
            kept,
            BTreeSet::from([
                base.join("api/src/main.rs"),
                // Fuori dai target: deciso da chi riceve il lotto.
                std::env::temp_dir().join("altrove/node_modules/y.js"),
            ])
        );
    }
}
