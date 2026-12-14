//! Esecuzione di processi esterni (§8.8).
//!
//! - sempre **programma + array di argomenti**, mai stringhe di shell;
//! - l'albero di processi vive in un **Job Object** (Windows, chiuso con l'app grazie a
//!   `KILL_ON_JOB_CLOSE`) o in un **process group** (Unix): annullamento e timeout
//!   terminano anche i processi figli;
//! - su Windows nessuna finestra di console (`CREATE_NO_WINDOW`);
//! - stdout e stderr letti **riga per riga** e passati a un [`LineSink`] (il log dello
//!   step, che li redige e li registra con timestamp e canale);
//! - stdin chiuso: un processo che chiede input fallisce subito invece di restare appeso.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use process_wrap::tokio::{CommandWrap, KillOnDrop};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio_util::sync::CancellationToken;

use crate::logs::Stream;

/// Righe finali tenute per la classificazione degli errori.
pub const TAIL_LINES: usize = 200;
/// Righe massime di stdout catturate (comandi che restituiscono dati, es. `git stash list`).
const MAX_CAPTURED: usize = 100_000;
/// Attesa massima della chiusura delle pipe dopo la fine del processo.
const PIPE_GRACE: Duration = Duration::from_secs(2);

/// Destinatario delle righe prodotte da un processo.
pub trait LineSink: Send + Sync {
    /// Una riga completa (senza terminatore).
    fn line(&self, stream: Stream, text: &str);
}

/// Sink che scarta tutto (comandi interni di servizio).
#[derive(Debug, Clone, Copy, Default)]
pub struct NullSink;

impl LineSink for NullSink {
    fn line(&self, _: Stream, _: &str) {}
}

impl<T: LineSink + ?Sized> LineSink for Arc<T> {
    fn line(&self, stream: Stream, text: &str) {
        (**self).line(stream, text);
    }
}

/// Comando da eseguire.
#[derive(Debug, Clone)]
pub struct ProcessSpec {
    /// Programma (percorso assoluto, preferibilmente).
    pub program: OsString,
    /// Argomenti, ciascuno passato così com'è al processo.
    pub args: Vec<OsString>,
    /// Cartella di lavoro.
    pub cwd: Option<PathBuf>,
    /// Variabili d'ambiente da impostare.
    pub env: Vec<(OsString, OsString)>,
    /// Variabili d'ambiente da rimuovere.
    pub env_remove: Vec<OsString>,
    /// Tempo massimo.
    pub timeout: Duration,
    /// Cattura le righe di stdout nel risultato.
    pub capture_stdout: bool,
}

impl ProcessSpec {
    /// Nuovo comando con timeout di 2 minuti.
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            env_remove: Vec::new(),
            timeout: Duration::from_secs(120),
            capture_stdout: false,
        }
    }

    /// Aggiunge un argomento.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Aggiunge più argomenti.
    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Cartella di lavoro.
    #[must_use]
    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Imposta una variabile d'ambiente.
    #[must_use]
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Rimuove una variabile d'ambiente.
    #[must_use]
    pub fn env_remove(mut self, key: impl Into<OsString>) -> Self {
        self.env_remove.push(key.into());
        self
    }

    /// Tempo massimo.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Cattura stdout nel risultato.
    #[must_use]
    pub fn capture_stdout(mut self) -> Self {
        self.capture_stdout = true;
        self
    }

    /// Il comando in forma leggibile, per log e report. **Solo da leggere**: non viene
    /// mai eseguito come stringa.
    pub fn display(&self) -> String {
        let program = std::path::Path::new(&self.program)
            .file_stem()
            .map_or_else(|| self.program.to_string_lossy(), OsStr::to_string_lossy)
            .into_owned();
        std::iter::once(program)
            .chain(self.args.iter().map(|a| quote(&a.to_string_lossy())))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_alphanumeric() || "-_./:=@%+,^~".contains(c))
    {
        arg.to_owned()
    } else {
        format!("\"{}\"", arg.replace('"', "\\\""))
    }
}

/// Come è terminato un processo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessEnd {
    /// Uscito con un exit code.
    Exited(i32),
    /// Terminato senza exit code (segnale, terminazione esterna).
    Killed,
    /// Superato il tempo massimo: l'albero è stato terminato.
    TimedOut,
    /// Annullato: l'albero è stato terminato.
    Cancelled,
}

/// Risultato di un processo.
#[derive(Debug, Clone)]
pub struct ProcessOutput {
    /// Come è terminato.
    pub end: ProcessEnd,
    /// Istante di avvio.
    pub started_at: SystemTime,
    /// Durata.
    pub duration: Duration,
    /// Righe di stdout (solo con [`ProcessSpec::capture_stdout`]).
    pub stdout: Vec<String>,
    /// Ultime righe di stdout e stderr, nell'ordine di arrivo.
    pub tail: Vec<String>,
    /// Comando in forma leggibile.
    pub command: String,
}

impl ProcessOutput {
    /// Uscito con exit code 0.
    pub fn success(&self) -> bool {
        self.end == ProcessEnd::Exited(0)
    }

    /// Exit code, se il processo è uscito da solo.
    pub fn exit_code(&self) -> Option<i32> {
        match self.end {
            ProcessEnd::Exited(code) => Some(code),
            _ => None,
        }
    }

    /// Il processo è stato interrotto da noi o dall'esterno (può aver lasciato lock).
    pub fn interrupted(&self) -> bool {
        !matches!(self.end, ProcessEnd::Exited(_))
    }
}

struct Tail {
    lines: Mutex<VecDeque<String>>,
}

impl Tail {
    fn push(&self, text: &str) {
        let mut lines = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        if lines.len() == TAIL_LINES {
            lines.pop_front();
        }
        lines.push_back(text.to_owned());
    }
}

/// L'avvio è fallito perché Windows rifiuta la cartella di lavoro oltre `MAX_PATH`
/// (`ERROR_DIRECTORY`, 267): i processi non possono lavorare lì senza i percorsi lunghi
/// abilitati nel sistema.
pub fn cwd_too_long(error: &std::io::Error, spec: &ProcessSpec) -> bool {
    /// `MAX_PATH` meno lo spazio per un nome di file 8.3, il limite delle cartelle.
    const MAX_DIR: usize = 248;
    cfg!(windows)
        && error.raw_os_error() == Some(267)
        && spec
            .cwd
            .as_ref()
            .is_some_and(|cwd| cwd.as_os_str().len() >= MAX_DIR)
}

/// Esegue un comando fino alla fine, al timeout o all'annullamento.
///
/// # Errors
///
/// Solo se il processo non può essere avviato (es. programma inesistente): ogni altro
/// esito è descritto da [`ProcessEnd`].
pub async fn run(
    spec: &ProcessSpec,
    sink: Arc<dyn LineSink>,
    cancel: &CancellationToken,
) -> std::io::Result<ProcessOutput> {
    let mut command = CommandWrap::with_new(&spec.program, |cmd| {
        cmd.args(&spec.args);
        if let Some(cwd) = &spec.cwd {
            cmd.current_dir(cwd);
        }
        for key in &spec.env_remove {
            cmd.env_remove(key);
        }
        for (key, value) in &spec.env {
            cmd.env(key, value);
        }
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
    });
    #[cfg(windows)]
    {
        /// `CREATE_NO_WINDOW`: nessuna console per i processi lanciati dalla GUI.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.wrap(process_wrap::tokio::CreationFlags(CREATE_NO_WINDOW));
        command.wrap(process_wrap::tokio::JobObject);
    }
    #[cfg(unix)]
    command.wrap(process_wrap::tokio::ProcessGroup::leader());
    command.wrap(KillOnDrop);

    let started_at = SystemTime::now();
    let started = Instant::now();
    let mut child = command.spawn()?;

    let tail = Arc::new(Tail {
        lines: Mutex::new(VecDeque::with_capacity(TAIL_LINES)),
    });
    let stdout = child.stdout().take().map(|out| {
        tokio::spawn(pump(
            out,
            Stream::Out,
            Arc::clone(&sink),
            Arc::clone(&tail),
            spec.capture_stdout,
        ))
    });
    let stderr = child.stderr().take().map(|err| {
        tokio::spawn(pump(
            err,
            Stream::Err,
            Arc::clone(&sink),
            Arc::clone(&tail),
            false,
        ))
    });

    enum Stop {
        Done(std::io::Result<std::process::ExitStatus>),
        TimedOut,
        Cancelled,
    }
    let stop = {
        let wait = child.wait();
        tokio::select! {
            status = wait => Stop::Done(status),
            () = tokio::time::sleep(spec.timeout) => Stop::TimedOut,
            () = cancel.cancelled() => Stop::Cancelled,
        }
    };
    let end = match stop {
        Stop::Done(Ok(status)) => status.code().map_or(ProcessEnd::Killed, ProcessEnd::Exited),
        Stop::Done(Err(err)) => {
            tracing::warn!(%err, "attesa del processo fallita");
            ProcessEnd::Killed
        }
        Stop::TimedOut | Stop::Cancelled => {
            if let Err(err) = child.start_kill() {
                tracing::warn!(%err, "terminazione dell'albero di processi fallita");
            }
            // Attesa breve: la terminazione è immediata, ma non si resta appesi.
            let _ = tokio::time::timeout(PIPE_GRACE, child.wait()).await;
            if matches!(stop, Stop::TimedOut) {
                ProcessEnd::TimedOut
            } else {
                ProcessEnd::Cancelled
            }
        }
    };

    let captured = match stdout {
        Some(handle) => join_pump(handle).await,
        None => Vec::new(),
    };
    if let Some(handle) = stderr {
        join_pump(handle).await;
    }
    let tail = tail
        .lines
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .cloned()
        .collect();

    Ok(ProcessOutput {
        end,
        started_at,
        duration: started.elapsed(),
        stdout: captured,
        tail,
        command: spec.display(),
    })
}

async fn join_pump(mut handle: tokio::task::JoinHandle<Vec<String>>) -> Vec<String> {
    match tokio::time::timeout(PIPE_GRACE, &mut handle).await {
        Ok(Ok(lines)) => lines,
        Ok(Err(err)) => {
            tracing::warn!(%err, "lettura dell'output interrotta");
            Vec::new()
        }
        Err(_) => {
            // Un nipote tiene aperta la pipe: si smette di leggere.
            handle.abort();
            Vec::new()
        }
    }
}

async fn pump(
    reader: impl AsyncRead + Unpin,
    stream: Stream,
    sink: Arc<dyn LineSink>,
    tail: Arc<Tail>,
    capture: bool,
) -> Vec<String> {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::with_capacity(256);
    let mut captured = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&buf);
                let text = text.trim_end_matches(['\n', '\r']);
                // Le barre di avanzamento riscrivono la riga con `\r`: conta l'ultima.
                let text = text.rsplit('\r').next().unwrap_or(text);
                sink.line(stream, text);
                tail.push(text);
                if capture && captured.len() < MAX_CAPTURED {
                    captured.push(text.to_owned());
                }
            }
            Err(err) => {
                tracing::debug!(%err, "pipe del processo chiusa con errore");
                break;
            }
        }
    }
    captured
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Collect(Mutex<Vec<(Stream, String)>>);

    impl LineSink for Collect {
        fn line(&self, stream: Stream, text: &str) {
            self.0.lock().unwrap().push((stream, text.to_owned()));
        }
    }

    fn git() -> ProcessSpec {
        ProcessSpec::new("git")
    }

    #[test]
    fn display_quotes_only_when_needed() {
        // Percorso completo nel formato della piattaforma: si mostra solo il nome.
        let program = if cfg!(windows) {
            "C:\\Program Files\\Git\\cmd\\git.exe"
        } else {
            "/usr/bin/git"
        };
        let spec = ProcessSpec::new(program).args(["switch", "feature/x", "con spazio", "a\"b"]);
        assert_eq!(
            spec.display(),
            "git switch feature/x \"con spazio\" \"a\\\"b\""
        );
    }

    #[tokio::test]
    async fn output_is_streamed_line_by_line() {
        let sink = Arc::new(Collect::default());
        let out = run(
            &git().arg("--version").capture_stdout(),
            sink.clone(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert!(out.success());
        assert!(out.stdout[0].starts_with("git version"));
        assert_eq!(sink.0.lock().unwrap()[0].0, Stream::Out);
        assert_eq!(out.command, "git --version");
    }

    #[tokio::test]
    async fn exit_codes_and_stderr_are_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let sink = Arc::new(Collect::default());
        let out = run(
            &git().arg("status").cwd(tmp.path()).env("LC_ALL", "C"),
            sink.clone(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(out.exit_code(), Some(128));
        assert!(out.tail.iter().any(|l| l.contains("not a git repository")));
        assert!(
            sink.0
                .lock()
                .unwrap()
                .iter()
                .any(|(s, l)| *s == Stream::Err && l.contains("not a git repository"))
        );
    }

    #[tokio::test]
    async fn missing_program_is_a_spawn_error() {
        let err = run(
            &ProcessSpec::new("programma-che-non-esiste-xyz"),
            Arc::new(NullSink),
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    }

    /// Un remote che accetta la connessione e non risponde mai: `git ls-remote` (e il
    /// suo processo figlio `git-remote-http`) resta appeso.
    fn hanging_remote() -> (std::net::TcpListener, String) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/repo.git", listener.local_addr().unwrap());
        (listener, url)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn timeout_kills_the_tree() {
        let (_listener, url) = hanging_remote();
        let started = Instant::now();
        let out = run(
            &git()
                .args(["ls-remote", &url])
                .env("GIT_TERMINAL_PROMPT", "0")
                .timeout(Duration::from_millis(600)),
            Arc::new(NullSink),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(out.end, ProcessEnd::TimedOut);
        assert!(out.interrupted());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancellation_kills_the_tree() {
        let (_listener, url) = hanging_remote();
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            trigger.cancel();
        });
        let started = Instant::now();
        let out = run(
            &git()
                .args(["ls-remote", &url])
                .env("GIT_TERMINAL_PROMPT", "0")
                .timeout(Duration::from_secs(60)),
            Arc::new(NullSink),
            &cancel,
        )
        .await
        .unwrap();
        assert_eq!(out.end, ProcessEnd::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
