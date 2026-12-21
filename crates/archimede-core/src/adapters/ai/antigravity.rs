//! `AntigravityProvider`: Antigravity CLI (`agy`) in modalità headless.
//!
//! Flag verificati sulla reference ufficiale e su agy 1.5.28–1.5.30 (§9.1):
//!
//! - `-p <prompt>` (print mode), `--output-format stream-json`, `--json-schema <schema>`
//!   (risultato in `structured_output`), `--print-timeout <durata Go, es. 600s>`,
//!   `--model <id>` (gli id li dà `agy models`), `--conversation <id>` (riprende una
//!   conversazione precisa: più sicuro di `--continue`, che prende l'ultima in assoluto);
//! - `--mode plan` per l'analisi (solo lettura e ricerca) e `--mode accept-edits` per il
//!   fix (modifiche ai file nella cartella di lavoro approvate, comandi no). Senza `--mode`
//!   agy usa `auto`, che esegue anche comandi: va sempre indicato;
//! - `--settings <json>`: regole `permissions.allow/deny` solo per questa sessione. Le
//!   regole di divieto valgono in ogni modalità, anche con `--dangerously-skip-permissions`;
//! - in headless una richiesta di permesso non approvata viene negata (exit 0, avviso su
//!   stderr): nessuna attesa;
//! - senza credenziali agy **non** fallisce subito: stampa l'URL di accesso su stderr e
//!   aspetta un codice (60 s). Archimede lo riconosce e termina il processo
//!   (`AI_NOT_AUTHENTICATED`); `agy login --status` (≥ 1.5.28) lo verifica in anticipo.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::prompt::{COMMIT_SCHEMA, DIAGNOSIS_SCHEMA};
use super::stream::{RawResult, StreamCollector, is_permission_text};
use super::{
    AiMode, AiModel, AiOutcome, AiOutput, AiProvider, AiRequest, AiRun, AiUsage, BoxFuture,
    ProviderHealth,
};
use crate::errors::{OpError, codes};
use crate::logs::Stream;
use crate::process::{self, LineSink, NullSink, ProcessEnd, ProcessSpec};

/// Margine oltre `--print-timeout` prima di terminare il processo: agy ha il tempo di
/// chiudere la sessione e scrivere il risultato.
const KILL_GRACE: Duration = Duration::from_secs(20);
/// Tempo massimo dei comandi di servizio (`--version`, `login --status`).
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
/// Tempo massimo di `agy models` (interroga il servizio).
const MODELS_TIMEOUT: Duration = Duration::from_secs(45);
/// Azioni di rete e MCP: mai necessarie per analizzare o correggere un errore.
const NETWORK_DENY: [&str; 4] = ["read_url(*)", "execute_url(*)", "download_url(*)", "mcp(*)"];
/// Messaggio di agy quando un permesso negato in headless lascia la sessione senza risposta.
const NO_OUTPUT: &str = "no output produced";
/// Richiesta di risposta dopo una sessione rimasta senza output.
const FOLLOW_UP_PROMPT: &str = "Alcune azioni non sono consentite in questa sessione (Archimede \
    concede solo la lettura dei repository e della cartella con report e log). Non tentare \
    altre azioni non consentite: rispondi ora con quanto hai già raccolto, nel formato richiesto.";
/// Righe di stderr tenute per la classificazione.
const STDERR_TAIL: usize = 40;

/// Provider basato su `agy`.
#[derive(Debug, Clone, Default)]
pub struct AntigravityProvider {
    /// Programma esplicito (test: un `agy` finto); assente: `agy` nel `PATH`.
    program: Option<PathBuf>,
    /// Argomenti prima di quelli di agy (test: lo script dell'agy finto).
    prefix_args: Vec<OsString>,
    /// Variabili d'ambiente aggiuntive.
    env: Vec<(OsString, OsString)>,
    /// Margine prima di terminare il processo (test); assente: [`KILL_GRACE`].
    kill_grace: Option<Duration>,
}

impl AntigravityProvider {
    /// Usa `agy` dal `PATH` (o dalla cartella d'installazione predefinita).
    pub fn new() -> Self {
        Self::default()
    }

    /// Usa un programma preciso.
    pub fn with_program(program: impl Into<PathBuf>) -> Self {
        Self {
            program: Some(program.into()),
            ..Self::default()
        }
    }

    /// Argomenti da mettere prima di quelli di agy (es. lo script di un agy finto
    /// eseguito con `node`).
    #[must_use]
    pub fn prefix_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.prefix_args = args.into_iter().map(Into::into).collect();
        self
    }

    /// Variabile d'ambiente aggiuntiva per i processi di agy.
    #[must_use]
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Margine oltre `--print-timeout` prima di terminare il processo (test).
    #[must_use]
    pub fn kill_grace(mut self, grace: Duration) -> Self {
        self.kill_grace = Some(grace);
        self
    }

    /// Il programma da eseguire, se c'è.
    pub fn program(&self) -> Option<PathBuf> {
        if let Some(program) = &self.program {
            return Some(program.clone());
        }
        let path_var = std::env::var_os("PATH").unwrap_or_default();
        let pathext = std::env::var_os("PATHEXT");
        crate::tools::find_executable("agy", &path_var, pathext.as_deref()).or_else(default_install)
    }

    fn spec(&self, program: &Path) -> ProcessSpec {
        let mut spec = ProcessSpec::new(program)
            .args(self.prefix_args.iter().cloned())
            .env("NO_COLOR", "1");
        for (key, value) in &self.env {
            spec = spec.env(key.clone(), value.clone());
        }
        spec
    }

    async fn probe(
        &self,
        program: &Path,
        args: &[&str],
        timeout: Duration,
    ) -> Option<(i32, Vec<String>)> {
        let spec = self
            .spec(program)
            .args(args.iter().copied())
            .timeout(timeout)
            .capture_stdout();
        let out = process::run(&spec, Arc::new(NullSink), &CancellationToken::new())
            .await
            .ok()?;
        let code = out.exit_code()?;
        Some((code, out.stdout))
    }

    async fn check(&self, models: bool) -> ProviderHealth {
        let mut health = ProviderHealth {
            provider: "Antigravity".into(),
            ..ProviderHealth::default()
        };
        let Some(program) = self.program() else {
            health.error = Some(OpError::new(codes::AI_CLI_MISSING));
            return health;
        };
        health.path = Some(program.display().to_string());
        let Some((code, lines)) = self.probe(&program, &["--version"], PROBE_TIMEOUT).await else {
            health.error = Some(
                OpError::new(codes::AI_CLI_MISSING)
                    .with_detail(format!("{} non risponde", program.display())),
            );
            return health;
        };
        health.installed = true;
        if code == 0 {
            health.version = lines.iter().find_map(|l| parse_version(l));
        }
        // `login --status` esiste da agy 1.5.28: con versioni precedenti l'esito resta
        // sconosciuto (exit 2, flag non riconosciuto) e lo dirà la prima sessione.
        health.authenticated = match self
            .probe(&program, &["login", "--status"], PROBE_TIMEOUT)
            .await
        {
            Some((0, _)) => Some(true),
            Some((1, _)) => Some(false),
            _ => None,
        };
        if health.authenticated == Some(false) {
            health.error = Some(OpError::new(codes::AI_NOT_AUTHENTICATED));
            return health;
        }
        if models {
            match self.probe(&program, &["models"], MODELS_TIMEOUT).await {
                Some((0, lines)) => health.models = Some(parse_models(&lines)),
                Some((1, _)) if health.authenticated.is_none() => {
                    health.authenticated = Some(false);
                    health.error = Some(OpError::new(codes::AI_NOT_AUTHENTICATED));
                }
                _ => {}
            }
        }
        health
    }

    /// Esegue la sessione; se agy si ferma senza risposta perché un permesso è stato negato
    /// in headless, chiede una volta la risposta nella stessa conversazione.
    async fn execute(&self, req: AiRequest, run: AiRun) -> Result<AiOutcome, OpError> {
        let (first, stalled) = self.execute_once(&req, &run, false).await?;
        let Some(conversation) = first.conversation_id.clone().filter(|_| {
            stalled
                && first.response.trim().is_empty()
                && first.diagnosis.is_none()
                && first.commit_message.is_none()
        }) else {
            return Ok(first);
        };
        run.log.line(
            Stream::Sys,
            "agy si è fermato senza risposta su un permesso non concesso: chiedo la risposta con quanto raccolto",
        );
        let follow = AiRequest {
            prompt: FOLLOW_UP_PROMPT.into(),
            conversation: Some(conversation),
            ..req
        };
        let (second, _) = self.execute_once(&follow, &run, true).await?;
        Ok(merge_outcomes(first, second))
    }

    async fn execute_once(
        &self,
        req: &AiRequest,
        run: &AiRun,
        append_raw: bool,
    ) -> Result<(AiOutcome, bool), OpError> {
        let program = self
            .program()
            .ok_or_else(|| OpError::new(codes::AI_CLI_MISSING))?;
        let spec = self
            .spec(&program)
            .args(build_args(req))
            .cwd(&req.cwd)
            .timeout(req.timeout + self.kill_grace.unwrap_or(KILL_GRACE));
        // Il prompt è lungo: nel log basta il comando senza il suo testo.
        run.log
            .line(Stream::Sys, &format!("$ {}", display_without_prompt(&spec)));
        let stop = run.cancel.child_token();
        let sink = Arc::new(AgySink {
            log: Arc::clone(&run.log),
            cwd: req.cwd.clone(),
            collector: Mutex::new(StreamCollector::default()),
            stderr: Mutex::new(Vec::new()),
            auth_required: AtomicBool::new(false),
            stop: stop.clone(),
            raw: Mutex::new(
                req.raw_log
                    .as_ref()
                    .and_then(|p| {
                        std::fs::OpenOptions::new()
                            .create(true)
                            .append(append_raw)
                            .write(true)
                            .truncate(!append_raw)
                            .open(p)
                            .ok()
                    })
                    .map(std::io::BufWriter::new),
            ),
        });
        let out = process::run(&spec, Arc::clone(&sink) as Arc<dyn LineSink>, &stop)
            .await
            .map_err(|e| {
                let code = if e.kind() == std::io::ErrorKind::NotFound {
                    codes::AI_CLI_MISSING
                } else {
                    codes::PROCESS_SPAWN_FAILED
                };
                OpError::new(code).with_detail(format!("{}: {e}", program.display()))
            })?;
        if let Some(mut raw) = lock(&sink.raw).take() {
            use std::io::Write as _;
            let _ = raw.flush();
        }
        let command = Some(format!("agy -p … ({})", request_label(req)));
        let stderr = std::mem::take(&mut *lock(&sink.stderr));
        let collector = std::mem::take(&mut *lock(&sink.collector));
        let with_command = |mut err: OpError| {
            err.command.clone_from(&command);
            err.exit_code = out.exit_code();
            err
        };
        if sink.auth_required.load(Ordering::SeqCst) {
            return Err(with_command(
                OpError::new(codes::AI_NOT_AUTHENTICATED)
                    .with_detail("agy ha chiesto l'accesso: esegui `agy login` in un terminale"),
            ));
        }
        match out.end {
            ProcessEnd::Cancelled => return Err(with_command(OpError::new(codes::CANCELLED))),
            ProcessEnd::TimedOut => {
                return Err(with_command(
                    OpError::new(codes::AI_TIMEOUT)
                        .with_detail(format!("oltre {} s", req.timeout.as_secs())),
                ));
            }
            ProcessEnd::Killed => return Err(with_command(OpError::new(codes::PROCESS_KILLED))),
            ProcessEnd::Exited(_) => {}
        }
        let mut denied = collector.denied;
        denied.extend(
            stderr
                .iter()
                .filter(|l| is_permission_text(l))
                .map(|l| l.trim().to_owned()),
        );
        let stalled = stderr.iter().any(|l| l.contains(NO_OUTPUT));
        match collector.result {
            Some(result) if result.succeeded() && out.success() => Ok((
                AiOutcome {
                    conversation_id: collector.conversation_id,
                    model: collector.model.or_else(|| req.model.clone()),
                    diagnosis: (req.output == AiOutput::Diagnosis)
                        .then(|| result.diagnosis())
                        .flatten(),
                    commit_message: (req.output == AiOutput::CommitMessage)
                        .then(|| result.commit_message())
                        .flatten(),
                    usage: result.usage(),
                    duration_secs: result.duration_seconds,
                    response: result.response,
                    denied,
                },
                stalled,
            )),
            result => Err(with_command(classify(
                result.as_ref(),
                &stderr,
                req.timeout,
            ))),
        }
    }
}

/// Unisce la sessione interrotta e la sua ripresa: risposta della seconda, consumi sommati.
fn merge_outcomes(first: AiOutcome, second: AiOutcome) -> AiOutcome {
    let usage = match (first.usage, second.usage) {
        (Some(a), Some(b)) => Some(AiUsage {
            input_tokens: a.input_tokens + b.input_tokens,
            output_tokens: a.output_tokens + b.output_tokens,
            total_tokens: a.total_tokens + b.total_tokens,
        }),
        (a, b) => a.or(b),
    };
    let mut denied = first.denied;
    denied.extend(second.denied);
    AiOutcome {
        conversation_id: second.conversation_id.or(first.conversation_id),
        model: second.model.or(first.model),
        response: second.response,
        diagnosis: second.diagnosis,
        commit_message: second.commit_message,
        usage,
        duration_secs: match (first.duration_secs, second.duration_secs) {
            (Some(a), Some(b)) => Some(a + b),
            (a, b) => a.or(b),
        },
        denied,
    }
}

/// Cartella d'installazione predefinita di agy (un'app avviata prima di aggiornare il
/// `PATH` non la vede).
fn default_install() -> Option<PathBuf> {
    let candidate = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("agy\\bin\\agy.exe"))
    } else {
        std::env::var_os("HOME").map(|d| PathBuf::from(d).join(".local/bin/agy"))
    };
    candidate.filter(|p| p.is_file())
}

fn request_label(req: &AiRequest) -> &'static str {
    match (req.mode, req.output) {
        (_, AiOutput::CommitMessage) => "messaggio di commit",
        (AiMode::Analyze, _) => "analisi",
        (AiMode::Fix, _) => "fix",
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Il comando per il log, con il prompt e lo schema abbreviati.
fn display_without_prompt(spec: &ProcessSpec) -> String {
    let mut shown = spec.clone();
    let mut previous: Option<String> = None;
    for arg in &mut shown.args {
        if matches!(previous.as_deref(), Some("-p" | "--json-schema")) {
            *arg = OsString::from("...");
        }
        previous = Some(arg.to_string_lossy().into_owned());
    }
    shown.display()
}

/// Argomenti di `agy` per una richiesta (programma + array, mai una stringa di shell).
pub fn build_args(req: &AiRequest) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "-p".into(),
        req.prompt.clone().into(),
        "--output-format".into(),
        "stream-json".into(),
        "--mode".into(),
        match req.mode {
            AiMode::Analyze => "plan",
            AiMode::Fix => "accept-edits",
        }
        .into(),
        "--settings".into(),
        settings_json(req).into(),
        "--print-timeout".into(),
        format!("{}s", req.timeout.as_secs().max(1)).into(),
    ];
    match req.output {
        AiOutput::Text => {}
        AiOutput::Diagnosis => {
            args.push("--json-schema".into());
            args.push(DIAGNOSIS_SCHEMA.into());
        }
        AiOutput::CommitMessage => {
            args.push("--json-schema".into());
            args.push(COMMIT_SCHEMA.into());
        }
    }
    if let Some(model) = req.model.as_deref().filter(|m| !m.trim().is_empty()) {
        args.push("--model".into());
        args.push(model.trim().into());
    }
    if let Some(conversation) = &req.conversation {
        args.push("--conversation".into());
        args.push(conversation.into());
    }
    for dir in req
        .read_dirs
        .iter()
        .chain(req.repos.iter().filter(|r| **r != req.cwd))
    {
        args.push("--add-dir".into());
        args.push(dir.as_os_str().to_owned());
    }
    if req.skip_permissions {
        args.push("--dangerously-skip-permissions".into());
    }
    args
}

/// Regole dei permessi della sessione (`--settings`): non vengono salvate.
///
/// - analisi: nessuna scrittura e nessun comando, lettura delle cartelle della sessione;
/// - fix: nessun comando git (niente commit, push, cambi di branch o di configurazione)
///   e nessuna scrittura nelle cartelle `.git/`.
pub fn settings_json(req: &AiRequest) -> String {
    // In headless agy non può chiedere un permesso: una richiesta "ask" viene negata e la
    // sessione termina senza risposta. Per questo ogni azione prevedibile ha una regola
    // esplicita: letture (e, nel fix, scritture) consentite nei repository e nella
    // cartella della sessione, tutto il resto vietato.
    let path = |action: &str, dir: &Path| format!("{action}({})", dir.display());
    let mut allow: Vec<String> = req
        .read_dirs
        .iter()
        .chain(req.repos.iter())
        .map(|d| path("read_file", d))
        .collect();
    let mut deny: Vec<String> = Vec::new();
    for repo in &req.repos {
        deny.push(path("read_file", &repo.join(".git")));
        deny.push(path("write_file", &repo.join(".git")));
    }
    if req.read_dirs.is_empty() && req.repos.is_empty() {
        // Nessuna cartella da leggere (messaggio di commit: il diff è nel prompt). Senza
        // una regola la lettura sarebbe una richiesta "ask" e la sessione resterebbe
        // senza risposta.
        deny.push("read_file(*)".into());
    }
    match req.mode {
        AiMode::Analyze => {
            deny.push("write_file(*)".into());
            deny.push("command(*)".into());
        }
        AiMode::Fix => {
            allow.extend(req.repos.iter().map(|r| path("write_file", r)));
            // Con l'opzione avanzata l'agente può eseguire comandi, mai git.
            deny.push(if req.skip_permissions {
                "command(regex:git( .*)?)".into()
            } else {
                "command(*)".into()
            });
        }
    }
    deny.extend(NETWORK_DENY.iter().map(|r| (*r).to_owned()));
    serde_json::json!({ "permissions": { "allow": allow, "deny": deny } }).to_string()
}

/// Classifica un'esecuzione fallita dal risultato e da stderr.
pub fn classify(result: Option<&RawResult>, stderr: &[String], timeout: Duration) -> OpError {
    let error_text = result.and_then(|r| r.error.clone()).unwrap_or_default();
    let all = format!("{error_text}\n{}", stderr.join("\n"));
    let lower = all.to_ascii_lowercase();
    let first_line = error_text
        .lines()
        .chain(stderr.iter().map(String::as_str))
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .to_owned();
    let code = if lower.contains("authentication required")
        || lower.contains("not signed in")
        || lower.contains("please sign in")
        || lower.contains("unauthenticated")
    {
        codes::AI_NOT_AUTHENTICATED
    } else if lower.contains("invalid model selection")
        || lower.contains("not recognized as a known model")
        || (lower.contains("model")
            && (lower.contains("not available")
                || lower.contains("unavailable")
                || lower.contains("not supported")))
    {
        codes::AI_MODEL_UNAVAILABLE
    } else if lower.contains("quota")
        || lower.contains("resource_exhausted")
        || lower.contains("rate limit")
    {
        codes::AI_QUOTA_EXCEEDED
    } else if result.is_some_and(|r| {
        matches!(r.status.as_str(), "CANCELED" | "CANCELLED" | "INTERRUPTED")
            && r.duration_seconds
                .is_some_and(|d| d + 2.0 >= timeout.as_secs_f64())
    }) || lower.contains("print timeout")
        || lower.contains("deadline exceeded")
    {
        codes::AI_TIMEOUT
    } else {
        codes::AI_UNKNOWN
    };
    let mut err = OpError::new(code).with_detail(first_line);
    if code == codes::AI_UNKNOWN
        && let Some(result) = result
    {
        err.message = format!("Antigravity ha terminato con esito {}", result.status);
    } else if code == codes::AI_UNKNOWN {
        err.message = "Antigravity non ha prodotto un risultato".into();
    }
    err
}

/// La versione da `agy --version` (`1.5.30`).
pub fn parse_version(line: &str) -> Option<String> {
    line.split_whitespace()
        .map(|w| w.trim_start_matches('v'))
        .find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()) && w.contains('.'))
        .map(str::to_owned)
}

/// I modelli da `agy models` (`<id>\t<nome>` per riga).
pub fn parse_models(lines: &[String]) -> Vec<AiModel> {
    lines
        .iter()
        .filter_map(|line| {
            let (id, name) = line.split_once('\t')?;
            let (id, name) = (id.trim(), name.trim());
            (!id.is_empty() && !id.contains(' ')).then(|| AiModel {
                id: id.to_owned(),
                name: if name.is_empty() { id } else { name }.to_owned(),
                claude: id.to_ascii_lowercase().contains("claude")
                    || name.to_ascii_lowercase().contains("claude"),
            })
        })
        .collect()
}

/// Riceve stdout (stream JSON) e stderr di agy.
struct AgySink {
    log: Arc<dyn LineSink>,
    cwd: PathBuf,
    collector: Mutex<StreamCollector>,
    stderr: Mutex<Vec<String>>,
    auth_required: AtomicBool,
    stop: CancellationToken,
    /// Copia grezza dello stdout di agy (se richiesta).
    raw: Mutex<Option<std::io::BufWriter<std::fs::File>>>,
}

impl LineSink for AgySink {
    fn line(&self, stream: Stream, text: &str) {
        match stream {
            Stream::Out => {
                if let Some(raw) = lock(&self.raw).as_mut() {
                    use std::io::Write as _;
                    let _ = writeln!(raw, "{text}");
                }
                let lines = lock(&self.collector).feed(text, &self.cwd);
                for (stream, line) in lines {
                    self.log.line(stream, &line);
                }
            }
            _ => {
                self.log.line(Stream::Err, text);
                let lower = text.to_ascii_lowercase();
                if lower.contains("authentication required")
                    || lower.contains("paste the authorization code")
                {
                    // agy aspetterebbe un codice d'accesso: inutile in headless.
                    self.auth_required.store(true, Ordering::SeqCst);
                    self.stop.cancel();
                }
                let mut tail = lock(&self.stderr);
                if tail.len() == STDERR_TAIL {
                    tail.remove(0);
                }
                tail.push(text.to_owned());
            }
        }
    }
}

impl AiProvider for AntigravityProvider {
    fn name(&self) -> &'static str {
        "Antigravity"
    }

    fn program_name(&self) -> String {
        "agy".into()
    }

    fn health(&self, models: bool) -> BoxFuture<'_, ProviderHealth> {
        Box::pin(self.check(models))
    }

    fn analyze(&self, req: AiRequest, run: AiRun) -> BoxFuture<'_, Result<AiOutcome, OpError>> {
        Box::pin(self.execute(
            AiRequest {
                mode: AiMode::Analyze,
                ..req
            },
            run,
        ))
    }

    fn fix(&self, req: AiRequest, run: AiRun) -> BoxFuture<'_, Result<AiOutcome, OpError>> {
        Box::pin(self.execute(
            AiRequest {
                mode: AiMode::Fix,
                ..req
            },
            run,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(mode: AiMode) -> AiRequest {
        AiRequest {
            mode,
            cwd: PathBuf::from("/ws/shop/api"),
            repos: vec![PathBuf::from("/ws/shop/api")],
            read_dirs: vec![PathBuf::from("/dati/runs/j9/ai")],
            prompt: "Analizza".into(),
            model: None,
            timeout: Duration::from_secs(600),
            conversation: None,
            output: AiOutput::Diagnosis,
            skip_permissions: false,
            raw_log: None,
        }
    }

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn value_of<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    }

    #[test]
    fn analysis_args_are_read_only() {
        let args = strings(&build_args(&request(AiMode::Analyze)));
        assert_eq!(&args[..2], ["-p", "Analizza"]);
        assert_eq!(value_of(&args, "--output-format"), Some("stream-json"));
        assert_eq!(value_of(&args, "--mode"), Some("plan"));
        assert_eq!(value_of(&args, "--print-timeout"), Some("600s"));
        assert_eq!(value_of(&args, "--json-schema"), Some(DIAGNOSIS_SCHEMA));
        assert_eq!(value_of(&args, "--add-dir"), Some("/dati/runs/j9/ai"));
        assert!(!args.iter().any(|a| a == "--dangerously-skip-permissions"));
        assert!(!args.iter().any(|a| a == "--model" || a == "--conversation"));
        let settings: serde_json::Value =
            serde_json::from_str(value_of(&args, "--settings").unwrap()).unwrap();
        let deny = settings["permissions"]["deny"].as_array().unwrap();
        for rule in ["write_file(*)", "command(*)", "read_url(*)", "mcp(*)"] {
            assert!(deny.iter().any(|r| r == rule), "{rule}");
        }
        // La cartella .git è vietata esplicitamente (senza regola agy chiederebbe il
        // permesso e, in headless, la sessione resterebbe senza risposta).
        let git_dir = Path::new("/ws/shop/api").join(".git");
        assert!(
            deny.iter()
                .any(|r| *r == format!("read_file({})", git_dir.display()))
        );
        let allow = settings["permissions"]["allow"].as_array().unwrap();
        assert_eq!(
            allow[0],
            format!("read_file({})", Path::new("/dati/runs/j9/ai").display())
        );
        assert_eq!(
            allow[1],
            format!("read_file({})", Path::new("/ws/shop/api").display())
        );
        assert!(
            !args.iter().any(|a| a == "--disable-slash-commands"),
            "spegne --mode plan"
        );
    }

    #[test]
    fn fix_args_allow_edits_but_not_git() {
        let mut req = request(AiMode::Fix);
        req.model = Some("claude-opus-5-5".into());
        req.conversation = Some("conv-1".into());
        req.output = AiOutput::Text;
        req.skip_permissions = true;
        req.repos.push(PathBuf::from("/ws/shop/web"));
        let args = strings(&build_args(&req));
        assert_eq!(value_of(&args, "--mode"), Some("accept-edits"));
        assert_eq!(value_of(&args, "--model"), Some("claude-opus-5-5"));
        assert_eq!(value_of(&args, "--conversation"), Some("conv-1"));
        assert!(args.iter().any(|a| a == "--dangerously-skip-permissions"));
        assert!(!args.iter().any(|a| a == "--json-schema"));
        // Il secondo repository è leggibile/modificabile come cartella aggiuntiva.
        assert_eq!(
            args.iter().filter(|a| *a == "--add-dir").count(),
            2,
            "cartella della sessione + secondo repository"
        );
        let settings: serde_json::Value =
            serde_json::from_str(value_of(&args, "--settings").unwrap()).unwrap();
        let rules = |kind: &str| -> Vec<String> {
            settings["permissions"][kind]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect()
        };
        let deny = rules("deny");
        // Con l'opzione avanzata i comandi sono consentiti, git mai; .git/ protetta in
        // entrambi i repository; rete e MCP vietati.
        assert!(deny.contains(&"command(regex:git( .*)?)".to_owned()));
        assert!(!deny.contains(&"command(*)".to_owned()));
        assert_eq!(deny.iter().filter(|r| r.contains(".git")).count(), 4);
        assert!(deny.contains(&"read_url(*)".to_owned()));
        let allow = rules("allow");
        assert!(
            allow
                .iter()
                .any(|r| r.starts_with("write_file(") && r.contains("web"))
        );
        // Senza l'opzione avanzata nessun comando: una richiesta di permesso in headless
        // lascerebbe la sessione senza risposta.
        req.skip_permissions = false;
        let args = strings(&build_args(&req));
        assert!(
            value_of(&args, "--settings")
                .unwrap()
                .contains("command(*)")
        );
    }

    #[test]
    fn commit_message_args_forbid_every_action() {
        let mut req = request(AiMode::Analyze);
        req.output = AiOutput::CommitMessage;
        req.repos.clear();
        req.read_dirs.clear();
        let args = strings(&build_args(&req));
        assert_eq!(value_of(&args, "--mode"), Some("plan"));
        assert_eq!(value_of(&args, "--json-schema"), Some(COMMIT_SCHEMA));
        assert!(!args.iter().any(|a| a == "--add-dir"));
        let settings: serde_json::Value =
            serde_json::from_str(value_of(&args, "--settings").unwrap()).unwrap();
        let deny = settings["permissions"]["deny"].as_array().unwrap();
        for rule in ["read_file(*)", "write_file(*)", "command(*)", "mcp(*)"] {
            assert!(deny.iter().any(|r| r == rule), "{rule}");
        }
        assert!(
            settings["permissions"]["allow"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn blank_model_is_ignored() {
        let mut req = request(AiMode::Analyze);
        req.model = Some("  ".into());
        assert!(!strings(&build_args(&req)).iter().any(|a| a == "--model"));
    }

    #[test]
    fn display_hides_prompt_and_schema() {
        let spec = ProcessSpec::new("agy").args(build_args(&request(AiMode::Analyze)));
        let shown = display_without_prompt(&spec);
        assert!(shown.starts_with("agy -p ... --output-format stream-json --mode plan"));
        assert!(!shown.contains("rootCause"));
    }

    #[test]
    fn failures_are_classified() {
        let model: RawResult = serde_json::from_str(
            r#"{"status":"ERROR","error":"invalid model selection (--model \"x\" --effort \"\"): model x is not recognized as a known model or custom model in settings"}"#,
        )
        .unwrap();
        let t = Duration::from_secs(600);
        assert_eq!(
            classify(Some(&model), &[], t).code,
            codes::AI_MODEL_UNAVAILABLE
        );

        let stderr: Vec<String> =
            include_str!("../../../tests/fixtures/ai/non-autenticato.stderr.txt")
                .lines()
                .map(str::to_owned)
                .collect();
        assert_eq!(classify(None, &stderr, t).code, codes::AI_NOT_AUTHENTICATED);
        assert_eq!(
            classify(
                None,
                &["Error: not signed in; run 'agy.exe login' to sign in".into()],
                t
            )
            .code,
            codes::AI_NOT_AUTHENTICATED
        );

        let quota: RawResult = serde_json::from_str(
            r#"{"status":"ERROR","error":"NON_RETRYABLE_QUOTA_EXCEEDED: weekly limit reached"}"#,
        )
        .unwrap();
        assert_eq!(
            classify(Some(&quota), &[], t).code,
            codes::AI_QUOTA_EXCEEDED
        );

        let slow: RawResult =
            serde_json::from_str(r#"{"status":"CANCELED","duration_seconds":599.5}"#).unwrap();
        assert_eq!(classify(Some(&slow), &[], t).code, codes::AI_TIMEOUT);

        let other: RawResult =
            serde_json::from_str(r#"{"status":"ERROR","error":"boom"}"#).unwrap();
        let err = classify(Some(&other), &[], t);
        assert_eq!(err.code, codes::AI_UNKNOWN);
        assert_eq!(err.detail.as_deref(), Some("boom"));
        assert!(err.message.contains("ERROR"));
    }

    #[test]
    fn version_and_models_are_parsed() {
        assert_eq!(parse_version("1.5.30").as_deref(), Some("1.5.30"));
        assert_eq!(
            parse_version("agy version v1.5.28").as_deref(),
            Some("1.5.28")
        );
        let lines: Vec<String> = [
            "Fetching available models...",
            "gemini-4-hydrogen-high\tGemini 4 Hydrogen (High)",
            "claude-opus-5-5\tClaude Opus 5.5",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let models = parse_models(&lines);
        assert_eq!(models.len(), 2);
        assert!(!models[0].claude);
        assert!(models[1].claude);
        assert_eq!(models[1].name, "Claude Opus 5.5");
    }
}
