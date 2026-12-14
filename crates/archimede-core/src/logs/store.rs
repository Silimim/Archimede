//! Implementazione del log store: file per tentativo, ring buffer, broadcast, compressione
//! e retention.
//!
//! Formato dei file (una riga per riga di log, campi separati da tab):
//! `<seq>\t<ms dall'epoca>\t<o|e|s>\t<testo>`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::sync::broadcast;

use super::{LogBatch, LogLine, Redactor, Stream, now_ms};

/// Lunghezza massima di una riga (oltre viene troncata).
const MAX_LINE_BYTES: usize = 16 * 1024;
/// Capienza del canale verso i sottoscrittori (righe).
const BROADCAST_CAPACITY: usize = 8192;
/// Job conclusi tenuti in memoria (ring buffer) per riaprirne subito il log.
const RECENT_JOBS: usize = 8;
/// Righe massime per lotto verso la UI.
const MAX_BATCH_LINES: usize = 5000;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Pagina di log letta da disco.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LogPage {
    /// Righe (le ultime, se il file è più lungo del limite).
    pub lines: Vec<LogLine>,
    /// Righe totali nel file.
    pub total: u32,
    /// Sono state omesse le righe più vecchie.
    pub truncated: bool,
    /// Percorso del file letto.
    pub path: String,
}

/// Esito della retention.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RetentionOutcome {
    /// Job i cui log sono stati eliminati.
    pub purged: Vec<String>,
    /// Byte liberati.
    pub freed_bytes: u64,
}

struct JobShared {
    job_id: String,
    seq: AtomicU32,
    tx: broadcast::Sender<LogLine>,
}

/// Log di un job: cartella, numerazione delle righe e canale verso i sottoscrittori.
pub struct JobLogs {
    shared: Arc<JobShared>,
    dir: PathBuf,
    steps: Mutex<Vec<Arc<StepLog>>>,
    ring_capacity: usize,
}

impl std::fmt::Debug for JobLogs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobLogs")
            .field("job_id", &self.shared.job_id)
            .finish_non_exhaustive()
    }
}

impl JobLogs {
    /// Iscrizione alle righe nuove.
    pub fn subscribe(&self) -> broadcast::Receiver<LogLine> {
        self.shared.tx.subscribe()
    }

    /// Cartella del job.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Apre il log di un tentativo di uno step (crea il file).
    ///
    /// # Errors
    ///
    /// Se il file non può essere creato.
    pub fn step(
        &self,
        step_id: &str,
        attempt: u32,
        redactor: Redactor,
    ) -> io::Result<Arc<StepLog>> {
        let path = self.dir.join(format!("{step_id}.a{attempt}.log"));
        let writer = BufWriter::new(File::create(&path)?);
        let log = Arc::new(StepLog {
            step_id: step_id.to_owned(),
            attempt,
            path,
            job: Arc::clone(&self.shared),
            redactor,
            inner: Mutex::new(StepInner {
                writer: Some(writer),
                ring: VecDeque::with_capacity(self.ring_capacity.min(1024)),
                capacity: self.ring_capacity,
                write_failed: false,
            }),
        });
        lock(&self.steps).push(Arc::clone(&log));
        Ok(log)
    }

    /// Le righe in memoria di tutti gli step, in ordine.
    pub fn backlog(&self) -> Vec<LogLine> {
        let mut lines: Vec<LogLine> = lock(&self.steps).iter().flat_map(|s| s.lines()).collect();
        lines.sort_by_key(|l| l.seq);
        lines
    }

    fn close_all(&self) {
        for step in lock(&self.steps).iter() {
            step.close();
        }
    }
}

struct StepInner {
    writer: Option<BufWriter<File>>,
    ring: VecDeque<LogLine>,
    capacity: usize,
    write_failed: bool,
}

/// Log di un tentativo di uno step.
pub struct StepLog {
    step_id: String,
    attempt: u32,
    path: PathBuf,
    job: Arc<JobShared>,
    redactor: Redactor,
    inner: Mutex<StepInner>,
}

impl std::fmt::Debug for StepLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepLog")
            .field("step_id", &self.step_id)
            .field("attempt", &self.attempt)
            .finish_non_exhaustive()
    }
}

impl StepLog {
    /// Aggiunge una riga: redazione, file, ring buffer e sottoscrittori.
    pub fn push(&self, stream: Stream, text: &str) {
        let text = truncate(text);
        let text = self.redactor.redact(text).into_owned();
        let mut inner = lock(&self.inner);
        let line = LogLine {
            step_id: self.step_id.clone(),
            attempt: self.attempt,
            seq: self.job.seq.fetch_add(1, Ordering::Relaxed),
            ts: now_ms(),
            stream,
            text,
        };
        if let Some(writer) = inner.writer.as_mut() {
            let result = writeln!(
                writer,
                "{}\t{:.0}\t{}\t{}",
                line.seq,
                line.ts,
                stream.tag(),
                line.text
            );
            if let Err(err) = result
                && !inner.write_failed
            {
                inner.write_failed = true;
                tracing::warn!(%err, path = %self.path.display(), "scrittura del log fallita");
            }
        }
        if inner.ring.len() == inner.capacity {
            inner.ring.pop_front();
        }
        inner.ring.push_back(line.clone());
        drop(inner);
        // Nessun sottoscrittore: non è un errore.
        let _ = self.job.tx.send(line);
    }

    /// Messaggio di Archimede nel log dello step.
    pub fn system(&self, text: &str) {
        self.push(Stream::Sys, text);
    }

    /// Le righe nel ring buffer.
    pub fn lines(&self) -> Vec<LogLine> {
        lock(&self.inner).ring.iter().cloned().collect()
    }

    /// Testo delle ultime `n` righe (per la classificazione e l'estratto del report).
    pub fn tail_text(&self, n: usize) -> Vec<String> {
        let inner = lock(&self.inner);
        let skip = inner.ring.len().saturating_sub(n);
        inner
            .ring
            .iter()
            .skip(skip)
            .map(|l| l.text.clone())
            .collect()
    }

    /// Percorso del file (prima della compressione).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Tentativo.
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    /// Svuota il buffer e chiude il file (il ring buffer resta).
    pub fn close(&self) {
        let mut inner = lock(&self.inner);
        if let Some(mut writer) = inner.writer.take()
            && let Err(err) = writer.flush()
        {
            tracing::warn!(%err, path = %self.path.display(), "chiusura del log fallita");
        }
    }
}

fn truncate(text: &str) -> &str {
    if text.len() <= MAX_LINE_BYTES {
        return text;
    }
    let mut end = MAX_LINE_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Il log store dell'engine.
pub struct LogStore {
    runs_dir: PathBuf,
    redactor: Redactor,
    ring_capacity: usize,
    jobs: Mutex<HashMap<String, Arc<JobLogs>>>,
    finished: Mutex<VecDeque<String>>,
}

impl std::fmt::Debug for LogStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogStore")
            .field("runs_dir", &self.runs_dir)
            .finish_non_exhaustive()
    }
}

/// Un id di job o di step accettabile come nome di file (niente separatori o `..`).
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn invalid(id: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("id non valido: {id}"))
}

impl LogStore {
    /// Store con radice `runs_dir`, redazione e righe per step tenute in memoria.
    pub fn new(runs_dir: impl Into<PathBuf>, redactor: Redactor, ring_capacity: usize) -> Self {
        Self {
            runs_dir: runs_dir.into(),
            redactor,
            ring_capacity: ring_capacity.max(16),
            jobs: Mutex::new(HashMap::new()),
            finished: Mutex::new(VecDeque::new()),
        }
    }

    /// Regole di redazione comuni.
    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }

    /// Cartella dei log di un job.
    ///
    /// # Errors
    ///
    /// Se l'id non è un nome di cartella sicuro.
    pub fn job_dir(&self, job_id: &str) -> io::Result<PathBuf> {
        if !safe_id(job_id) {
            return Err(invalid(job_id));
        }
        Ok(self.runs_dir.join(job_id))
    }

    /// Prepara i log di un job (crea la cartella).
    ///
    /// # Errors
    ///
    /// Se la cartella non può essere creata.
    pub fn open_job(&self, job_id: &str) -> io::Result<Arc<JobLogs>> {
        let dir = self.job_dir(job_id)?;
        std::fs::create_dir_all(&dir)?;
        let mut jobs = lock(&self.jobs);
        if let Some(existing) = jobs.get(job_id) {
            return Ok(Arc::clone(existing));
        }
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        let logs = Arc::new(JobLogs {
            shared: Arc::new(JobShared {
                job_id: job_id.to_owned(),
                seq: AtomicU32::new(0),
                tx,
            }),
            dir,
            steps: Mutex::new(Vec::new()),
            ring_capacity: self.ring_capacity,
        });
        jobs.insert(job_id.to_owned(), Arc::clone(&logs));
        Ok(logs)
    }

    /// I log in memoria di un job, se ci sono.
    pub fn job(&self, job_id: &str) -> Option<Arc<JobLogs>> {
        lock(&self.jobs).get(job_id).cloned()
    }

    /// Chiude i file di un job concluso e li comprime. I ring buffer restano in memoria
    /// per gli ultimi job; i più vecchi vengono scaricati (il log resta su disco).
    pub fn finish_job(&self, job_id: &str) {
        if let Some(logs) = self.job(job_id) {
            logs.close_all();
        }
        if let Ok(dir) = self.job_dir(job_id)
            && let Err(err) = compress_dir(&dir)
        {
            tracing::warn!(%err, job_id, "compressione dei log fallita");
        }
        let mut finished = lock(&self.finished);
        finished.retain(|id| id != job_id);
        finished.push_back(job_id.to_owned());
        while finished.len() > RECENT_JOBS {
            if let Some(old) = finished.pop_front() {
                lock(&self.jobs).remove(&old);
            }
        }
    }

    /// Le righe già prodotte da un job: dalla memoria se c'è, altrimenti dai file
    /// (al massimo `per_step` righe per file).
    pub fn backlog(&self, job_id: &str, per_step: usize) -> Vec<LogLine> {
        if let Some(logs) = self.job(job_id) {
            return logs.backlog();
        }
        let Ok(dir) = self.job_dir(job_id) else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        for (step_id, attempt, path) in log_files(&dir) {
            if let Ok(page) = read_file(&path, &step_id, attempt, per_step) {
                lines.extend(page.lines);
            }
        }
        lines.sort_by_key(|l| l.seq);
        lines
    }

    /// Percorso del log di un tentativo (`.log` durante il job, `.log.gz` dopo).
    ///
    /// # Errors
    ///
    /// Se gli id non sono validi.
    pub fn step_log_path(&self, job_id: &str, step_id: &str, attempt: u32) -> io::Result<PathBuf> {
        if !safe_id(step_id) {
            return Err(invalid(step_id));
        }
        let plain = self
            .job_dir(job_id)?
            .join(format!("{step_id}.a{attempt}.log"));
        let gz = plain.with_extension("log.gz");
        Ok(if gz.exists() || !plain.exists() {
            gz
        } else {
            plain
        })
    }

    /// Legge il log completo di un tentativo (le ultime `max_lines` righe).
    ///
    /// # Errors
    ///
    /// Se il file non esiste (ad esempio eliminato dalla retention) o non è leggibile.
    pub fn read_step(
        &self,
        job_id: &str,
        step_id: &str,
        attempt: u32,
        max_lines: usize,
    ) -> io::Result<LogPage> {
        let path = self.step_log_path(job_id, step_id, attempt)?;
        read_file(&path, step_id, attempt, max_lines)
    }

    /// Percorso del report Markdown di uno step.
    ///
    /// # Errors
    ///
    /// Se gli id non sono validi.
    pub fn report_path(&self, job_id: &str, step_id: &str) -> io::Result<PathBuf> {
        if !safe_id(step_id) {
            return Err(invalid(step_id));
        }
        Ok(self.job_dir(job_id)?.join(format!("{step_id}.report.md")))
    }

    /// Scrive il report Markdown di uno step (già redatto dal chiamante).
    ///
    /// # Errors
    ///
    /// Errori di I/O.
    pub fn write_report(&self, job_id: &str, step_id: &str, markdown: &str) -> io::Result<PathBuf> {
        let path = self.report_path(job_id, step_id)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = self.redactor.redact(markdown);
        std::fs::write(&path, text.as_bytes())?;
        Ok(path)
    }

    /// Elimina i log dei job più vecchi di `max_age` e poi, dal più vecchio, finché lo
    /// spazio occupato non scende sotto `max_bytes`. I job in `keep` (attivi) non si
    /// toccano mai.
    pub fn apply_retention(
        &self,
        max_age: Duration,
        max_bytes: u64,
        keep: &HashSet<String>,
    ) -> RetentionOutcome {
        let mut outcome = RetentionOutcome::default();
        let Ok(entries) = std::fs::read_dir(&self.runs_dir) else {
            return outcome;
        };
        let now = SystemTime::now();
        let mut dirs: Vec<(String, PathBuf, SystemTime, u64)> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| {
                let id = e.file_name().to_string_lossy().into_owned();
                (safe_id(&id) && !keep.contains(&id)).then(|| {
                    let (modified, size) = dir_stats(&e.path());
                    (id, e.path(), modified, size)
                })
            })
            .collect();
        dirs.sort_by_key(|d| d.2);
        let mut total: u64 = dirs.iter().map(|d| d.3).sum();
        for (id, path, modified, size) in dirs {
            let too_old = now.duration_since(modified).is_ok_and(|age| age > max_age);
            if !too_old && total <= max_bytes {
                continue;
            }
            match std::fs::remove_dir_all(&path) {
                Ok(()) => {
                    total = total.saturating_sub(size);
                    outcome.freed_bytes += size;
                    lock(&self.jobs).remove(&id);
                    outcome.purged.push(id);
                }
                Err(err) => tracing::warn!(%err, path = %path.display(), "log non eliminato"),
            }
        }
        outcome
    }
}

/// File di log di una cartella: `(step, tentativo, percorso)`.
fn log_files(dir: &Path) -> Vec<(String, u32, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, u32, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = name
                .strip_suffix(".log.gz")
                .or_else(|| name.strip_suffix(".log"))?;
            let (step, attempt) = stem.rsplit_once(".a")?;
            Some((step.to_owned(), attempt.parse().ok()?, e.path()))
        })
        .collect();
    files.sort();
    files
}

fn dir_stats(dir: &Path) -> (SystemTime, u64) {
    let mut newest = std::fs::metadata(dir)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut size = 0;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.filter_map(Result::ok) {
            if let Ok(meta) = entry.metadata() {
                size += meta.len();
                if let Ok(modified) = meta.modified() {
                    newest = newest.max(modified);
                }
            }
        }
    }
    (newest, size)
}

fn read_file(path: &Path, step_id: &str, attempt: u32, max_lines: usize) -> io::Result<LogPage> {
    let file = File::open(path)?;
    let reader: Box<dyn BufRead> = if path.extension().is_some_and(|e| e == "gz") {
        Box::new(BufReader::new(GzDecoder::new(file)))
    } else {
        Box::new(BufReader::new(file))
    };
    let max_lines = max_lines.max(1);
    let mut lines: VecDeque<LogLine> = VecDeque::new();
    let mut total: u32 = 0;
    for raw in reader.split(b'\n') {
        let raw = raw?;
        let text = String::from_utf8_lossy(&raw);
        let mut parts = text.splitn(4, '\t');
        let (Some(seq), Some(ts), Some(tag), Some(body)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(seq), Ok(ts), Some(stream)) = (
            seq.parse::<u32>(),
            ts.parse::<f64>(),
            tag.chars().next().and_then(Stream::from_tag),
        ) else {
            continue;
        };
        total += 1;
        if lines.len() == max_lines {
            lines.pop_front();
        }
        lines.push_back(LogLine {
            step_id: step_id.to_owned(),
            attempt,
            seq,
            ts,
            stream,
            text: body.trim_end_matches('\r').to_owned(),
        });
    }
    Ok(LogPage {
        truncated: (total as usize) > lines.len(),
        lines: lines.into(),
        total,
        path: path.display().to_string(),
    })
}

/// Comprime ogni `*.log` della cartella in `*.log.gz` e rimuove l'originale.
fn compress_dir(dir: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)?.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "log") {
            continue;
        }
        let target = path.with_extension("log.gz");
        let tmp = path.with_extension("log.gz.tmp");
        {
            let mut input = BufReader::new(File::open(&path)?);
            let mut encoder =
                GzEncoder::new(BufWriter::new(File::create(&tmp)?), Compression::default());
            io::copy(&mut input, &mut encoder)?;
            encoder.finish()?.flush()?;
        }
        std::fs::rename(&tmp, &target)?;
        std::fs::remove_file(&path)?;
    }
    Ok(())
}

/// Inoltra le righe di `rx` a lotti: aspetta la prima riga (a riposo non consuma CPU),
/// raccoglie per `interval` e chiama `emit`. Termina quando il canale si chiude o quando
/// `emit` restituisce `false`.
pub async fn batch_lines(
    job_id: String,
    mut rx: broadcast::Receiver<LogLine>,
    interval: Duration,
    mut emit: impl FnMut(LogBatch) -> bool,
) {
    use broadcast::error::RecvError;
    loop {
        let mut batch = LogBatch {
            job_id: job_id.clone(),
            ..LogBatch::default()
        };
        match rx.recv().await {
            Ok(line) => batch.lines.push(line),
            Err(RecvError::Lagged(n)) => {
                batch.dropped = batch.dropped.saturating_add(clamp(n));
            }
            Err(RecvError::Closed) => return,
        }
        let deadline = tokio::time::Instant::now() + interval;
        let mut closed = false;
        while batch.lines.len() < MAX_BATCH_LINES {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Err(_) => break,
                Ok(Ok(line)) => batch.lines.push(line),
                Ok(Err(RecvError::Lagged(n))) => {
                    batch.dropped = batch.dropped.saturating_add(clamp(n));
                }
                Ok(Err(RecvError::Closed)) => {
                    closed = true;
                    break;
                }
            }
        }
        if !emit(batch) || closed {
            return;
        }
    }
}

fn clamp(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &Path) -> LogStore {
        LogStore::new(dir, Redactor::default(), 100)
    }

    #[test]
    fn lines_go_to_file_ring_and_subscribers() {
        let tmp = tempfile::tempdir().unwrap();
        let store = store(tmp.path());
        let job = store.open_job("j1").unwrap();
        let mut rx = job.subscribe();
        let step = job.step("s1", 1, store.redactor().clone()).unwrap();
        step.push(Stream::Out, "ciao");
        step.push(Stream::Err, "token=segreto123");
        step.system("fine");

        let received = rx.try_recv().unwrap();
        assert_eq!(received.text, "ciao");
        assert_eq!(
            rx.try_recv().unwrap().text,
            "token=***",
            "redatto prima dell'invio"
        );
        assert_eq!(step.tail_text(2), vec!["token=***", "fine"]);

        step.close();
        let page = store.read_step("j1", "s1", 1, 10).unwrap();
        assert_eq!(page.total, 3);
        assert!(!page.truncated);
        let texts: Vec<&str> = page.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["ciao", "token=***", "fine"]);
        assert_eq!(page.lines[1].stream, Stream::Err);
        let raw = std::fs::read_to_string(tmp.path().join("j1/s1.a1.log")).unwrap();
        assert!(
            !raw.contains("segreto123"),
            "il segreto non arriva su disco"
        );
    }

    #[test]
    fn ring_buffer_keeps_the_last_lines_and_backlog_is_ordered() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LogStore::new(tmp.path(), Redactor::default(), 16);
        let job = store.open_job("j2").unwrap();
        let a = job.step("s1", 1, Redactor::default()).unwrap();
        let b = job.step("s2", 1, Redactor::default()).unwrap();
        for i in 0..40 {
            if i % 2 == 0 {
                a.push(Stream::Out, &format!("a{i}"));
            } else {
                b.push(Stream::Out, &format!("b{i}"));
            }
        }
        assert_eq!(a.lines().len(), 16);
        let backlog = job.backlog();
        assert_eq!(backlog.len(), 32);
        assert!(backlog.windows(2).all(|w| w[0].seq < w[1].seq));
    }

    #[test]
    fn finished_jobs_are_compressed_and_still_readable() {
        let tmp = tempfile::tempdir().unwrap();
        let store = store(tmp.path());
        let job = store.open_job("j3").unwrap();
        let step = job.step("s1", 1, Redactor::default()).unwrap();
        for i in 0..500 {
            step.push(Stream::Out, &format!("riga {i}"));
        }
        let retry = job.step("s1", 2, Redactor::default()).unwrap();
        retry.push(Stream::Out, "secondo tentativo");
        store.finish_job("j3");

        assert!(tmp.path().join("j3/s1.a1.log.gz").is_file());
        assert!(!tmp.path().join("j3/s1.a1.log").exists());
        let page = store.read_step("j3", "s1", 1, 100).unwrap();
        assert_eq!(page.total, 500);
        assert!(page.truncated);
        assert_eq!(page.lines.len(), 100);
        assert_eq!(page.lines.last().unwrap().text, "riga 499");
        assert!(page.path.ends_with(".log.gz"));
        assert_eq!(
            store.read_step("j3", "s1", 2, 10).unwrap().lines[0].text,
            "secondo tentativo"
        );

        // Dopo lo scaricamento dalla memoria il backlog arriva dai file.
        lock(&store.jobs).remove("j3");
        let backlog = store.backlog("j3", 10);
        assert_eq!(backlog.len(), 11);
    }

    #[test]
    fn unsafe_ids_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let store = store(tmp.path());
        assert!(store.open_job("../fuori").is_err());
        assert!(store.read_step("j", "..\\x", 1, 1).is_err());
        assert!(store.report_path("j", "a/b").is_err());
    }

    #[test]
    fn reports_are_redacted() {
        let tmp = tempfile::tempdir().unwrap();
        let store = store(tmp.path());
        let path = store
            .write_report(
                "j4",
                "s1",
                &["remote https://", "u", ":", "p", "@host/x"].concat(),
            )
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "remote https://***@host/x"
        );
    }

    #[test]
    fn retention_removes_old_then_largest_history() {
        let tmp = tempfile::tempdir().unwrap();
        let store = store(tmp.path());
        for (id, size) in [("old", 10), ("mid", 3000), ("new", 3000), ("active", 9000)] {
            let dir = tmp.path().join(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("s1.a1.log.gz"), vec![b'x'; size]).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        let keep: HashSet<String> = ["active".to_owned()].into();

        // Nulla di troppo vecchio e spazio sufficiente: niente da fare.
        let none = store.apply_retention(Duration::from_secs(3600), 1 << 20, &keep);
        assert!(none.purged.is_empty());

        // Limite di spazio: si eliminano i più vecchi finché si rientra.
        let out = store.apply_retention(Duration::from_secs(3600), 3500, &keep);
        assert_eq!(out.purged, vec!["old", "mid"]);
        assert_eq!(out.freed_bytes, 3010);
        assert!(tmp.path().join("new").is_dir());
        assert!(tmp.path().join("active").is_dir(), "i job attivi restano");

        // Età massima zero: via tutto tranne gli attivi.
        let out = store.apply_retention(Duration::ZERO, u64::MAX, &keep);
        assert_eq!(out.purged, vec!["new"]);
    }

    #[tokio::test]
    async fn lines_are_batched() {
        let (tx, rx) = broadcast::channel(64);
        let line = |seq| LogLine {
            step_id: "s1".into(),
            attempt: 1,
            seq,
            ts: 0.0,
            stream: Stream::Out,
            text: format!("{seq}"),
        };
        for i in 0..10 {
            tx.send(line(i)).unwrap();
        }
        let sender = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            tx.send(line(10)).unwrap();
        });
        let mut batches = Vec::new();
        batch_lines("j".into(), rx, Duration::from_millis(40), |b| {
            batches.push(b);
            true
        })
        .await;
        sender.await.unwrap();
        assert_eq!(batches.len(), 2, "un lotto subito, uno per la riga tardiva");
        assert_eq!(batches[0].lines.len(), 10);
        assert_eq!(batches[1].lines.len(), 1);
        assert_eq!(batches[0].job_id, "j");
    }
}
