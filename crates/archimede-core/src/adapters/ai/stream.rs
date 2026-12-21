//! Parser dello stream di `agy -p --output-format stream-json` (verificato con agy
//! 1.5.28–1.5.30, fixture reali in `tests/fixtures/ai/`).
//!
//! Ogni riga di stdout è un oggetto JSON con la chiave `event`:
//!
//! - `init` (una volta): `conversation_id` e `init { cwd, tools[], permission_mode, model?,
//!   json_schema? }`;
//! - `step_update` (a ogni passo): `step_update { step_index, state (ACTIVE|DONE|ERROR),
//!   step_type (user_input|agent_response|tool|checkpoint|finish), text_delta?, tool_name?,
//!   tool_info { name, parameters, output?, error { type, message }? } }`;
//! - `result` (una volta, alla fine): come l'output `json`: `status` (SUCCESS, ERROR,
//!   CANCELED…), `response`, `error?`, `structured_output?` (con `--json-schema`), `usage`.
//!
//! Le righe che non sono JSON (o eventi sconosciuti di versioni future) non sono errori:
//! finiscono nel log così come sono.

use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::{AiDiagnosis, AiUsage, CommitMessage};
use crate::logs::Stream;

/// Parametri dei tool che indicano su cosa lavorano, in ordine di preferenza.
const TARGET_KEYS: &[&str] = &[
    "Path",
    "AbsolutePath",
    "TargetFile",
    "File",
    "FilePath",
    "CommandLine",
    "Command",
    "DirectoryPath",
    "SearchPath",
    "Query",
    "Pattern",
    "Url",
];
/// Lunghezza massima di un dettaglio mostrato in una riga di log.
const MAX_DETAIL: usize = 160;

#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum RawEvent {
    Init {
        #[serde(default)]
        conversation_id: Option<String>,
        #[serde(default)]
        init: RawInit,
    },
    StepUpdate {
        step_update: RawStep,
    },
    Result {
        result: RawResult,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Deserialize)]
struct RawInit {
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    permission_mode: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawStep {
    #[serde(default)]
    step_index: u32,
    #[serde(default)]
    state: String,
    #[serde(default)]
    step_type: String,
    #[serde(default)]
    text_delta: Option<String>,
    #[serde(default)]
    tool_name: Option<String>,
    #[serde(default)]
    tool_info: Option<RawToolInfo>,
}

#[derive(Debug, Deserialize)]
struct RawToolInfo {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    parameters: Option<Value>,
    #[serde(default)]
    output: Option<Value>,
    #[serde(default)]
    error: Option<RawToolError>,
}

#[derive(Debug, Deserialize)]
struct RawToolError {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
struct RawUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    total_tokens: u64,
}

/// L'evento finale `result` (uguale all'output `--output-format json`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct RawResult {
    /// Id della conversazione.
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// `SUCCESS`, `ERROR`, `CANCELED`, `INTERRUPTED`, `INVALID`…
    #[serde(default)]
    pub status: String,
    /// Risposta completa.
    #[serde(default)]
    pub response: String,
    /// Motivo dell'errore.
    #[serde(default)]
    pub error: Option<String>,
    /// Durata in secondi.
    #[serde(default)]
    pub duration_seconds: Option<f64>,
    /// Output strutturato (con `--json-schema`).
    #[serde(default)]
    pub structured_output: Option<Value>,
    #[serde(default)]
    usage: Option<RawUsage>,
}

impl RawResult {
    /// Riuscito.
    pub fn succeeded(&self) -> bool {
        self.status.eq_ignore_ascii_case("SUCCESS")
    }

    /// Token usati.
    pub fn usage(&self) -> Option<AiUsage> {
        self.usage.as_ref().map(|u| AiUsage {
            input_tokens: clamp(u.input_tokens),
            output_tokens: clamp(u.output_tokens),
            total_tokens: clamp(u.total_tokens),
        })
    }

    /// Risultato strutturato valido: prima `structured_output`, poi la risposta (che
    /// con `--json-schema` contiene lo stesso oggetto serializzato).
    pub fn diagnosis(&self) -> Option<AiDiagnosis> {
        self.structured_output
            .clone()
            .and_then(|v| serde_json::from_value::<AiDiagnosis>(v).ok())
            .or_else(|| parse_diagnosis(&self.response))
    }

    /// Messaggio di commit: `structured_output`, poi un oggetto JSON nella risposta,
    /// infine la risposta come testo (prima riga oggetto, il resto corpo).
    pub fn commit_message(&self) -> Option<CommitMessage> {
        self.structured_output
            .clone()
            .and_then(|v| serde_json::from_value::<CommitMessage>(v).ok())
            .or_else(|| parse_commit_message(&self.response))
            .filter(|m| !m.subject.trim().is_empty())
    }
}

/// Un messaggio di commit dentro un testo: oggetto JSON (anche in un blocco di codice)
/// oppure testo semplice.
pub fn parse_commit_message(text: &str) -> Option<CommitMessage> {
    if let (Some(start), Some(end)) = (text.find('{'), text.rfind('}'))
        && end > start
        && let Ok(message) = serde_json::from_str::<CommitMessage>(&text[start..=end])
    {
        return Some(message);
    }
    let cleaned: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("```"))
        .collect();
    let mut lines = cleaned
        .iter()
        .map(|l| l.trim_end())
        .skip_while(|l| l.trim().is_empty());
    let subject = lines.next()?.trim().trim_matches('`').to_owned();
    let body = lines.collect::<Vec<_>>().join("\n").trim().to_owned();
    Some(CommitMessage { subject, body })
}

fn clamp(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// Un oggetto diagnosi dentro un testo (anche racchiuso in un blocco di codice).
pub fn parse_diagnosis(text: &str) -> Option<AiDiagnosis> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (end > start)
        .then(|| serde_json::from_str::<AiDiagnosis>(&text[start..=end]).ok())
        .flatten()
}

/// Un evento dello stream, tipizzato.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    /// Inizio della sessione.
    Init {
        /// Conversazione.
        conversation_id: Option<String>,
        /// Modello, se dichiarato.
        model: Option<String>,
        /// Modalità dei permessi (`request-review`, `always-proceed`).
        permission_mode: Option<String>,
        /// Numero di tool disponibili.
        tools: usize,
    },
    /// Testo della risposta (parziale se `done` è falso).
    Text {
        /// Passo.
        step: u32,
        /// Testo.
        delta: String,
        /// Il passo è concluso.
        done: bool,
    },
    /// Un tool è partito.
    ToolStarted {
        /// Passo.
        step: u32,
        /// Nome del tool.
        name: String,
        /// Su cosa lavora (file, comando…).
        target: Option<String>,
    },
    /// Un tool è terminato.
    ToolFinished {
        /// Passo.
        step: u32,
        /// Nome del tool.
        name: String,
        /// Riassunto dell'output.
        output: Option<String>,
    },
    /// Un tool è fallito (anche per un permesso negato).
    ToolFailed {
        /// Passo.
        step: u32,
        /// Nome del tool.
        name: String,
        /// Su cosa lavorava.
        target: Option<String>,
        /// Tipo di errore (`TOOL_ERROR`…).
        kind: Option<String>,
        /// Messaggio.
        message: String,
    },
    /// Fine della sessione.
    Result(RawResult),
    /// Evento sconosciuto (versione futura della CLI): ignorato.
    Unknown,
}

impl StreamEvent {
    /// Il tool è fallito perché un permesso è stato negato.
    pub fn is_permission_denied(&self) -> bool {
        match self {
            Self::ToolFailed { message, .. } => is_permission_text(message),
            _ => false,
        }
    }
}

/// Il testo descrive un permesso negato (regola di divieto o richiesta respinta in
/// headless).
pub fn is_permission_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("permission denied")
        || lower.contains("permission check failed")
        || lower.contains("deny rule")
        || lower.contains("soft-denied")
        || lower.contains("requires approval")
}

/// Interpreta una riga di stdout. `None` se non è JSON (va nel log così com'è).
pub fn parse_line(line: &str, cwd: &Path) -> Option<StreamEvent> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let raw: RawEvent = serde_json::from_str(trimmed).ok()?;
    Some(match raw {
        RawEvent::Init {
            conversation_id,
            init,
        } => StreamEvent::Init {
            conversation_id: conversation_id.filter(|c| !c.is_empty()),
            model: init.model.filter(|m| !m.is_empty()),
            permission_mode: init.permission_mode,
            tools: init.tools.len(),
        },
        RawEvent::StepUpdate { step_update: s } => step_event(s, cwd),
        RawEvent::Result { result } => StreamEvent::Result(result),
        RawEvent::Unknown => StreamEvent::Unknown,
    })
}

fn step_event(s: RawStep, cwd: &Path) -> StreamEvent {
    let step = s.step_index;
    match s.step_type.as_str() {
        "agent_response" => match s.text_delta {
            Some(delta) => StreamEvent::Text {
                step,
                delta,
                done: s.state != "ACTIVE",
            },
            None => StreamEvent::Unknown,
        },
        "tool" => {
            let info = s.tool_info;
            let name = s
                .tool_name
                .or_else(|| info.as_ref().and_then(|i| i.name.clone()))
                .unwrap_or_else(|| "tool".to_owned());
            let target = info
                .as_ref()
                .and_then(|i| i.parameters.as_ref())
                .and_then(|p| tool_target(p, cwd));
            match s.state.as_str() {
                "ACTIVE" => StreamEvent::ToolStarted { step, name, target },
                "ERROR" => {
                    let error = info.and_then(|i| i.error);
                    StreamEvent::ToolFailed {
                        step,
                        name,
                        target,
                        kind: error.as_ref().and_then(|e| e.kind.clone()),
                        message: error
                            .and_then(|e| e.message)
                            .unwrap_or_else(|| "errore del tool".to_owned()),
                    }
                }
                _ => StreamEvent::ToolFinished {
                    step,
                    name,
                    output: info
                        .and_then(|i| i.output)
                        .map(|o| match o {
                            Value::String(s) => s,
                            other => other.to_string(),
                        })
                        .map(|o| shorten(&o)),
                },
            }
        }
        _ => StreamEvent::Unknown,
    }
}

/// Su cosa lavora un tool, con i percorsi resi relativi alla cartella di lavoro.
fn tool_target(params: &Value, cwd: &Path) -> Option<String> {
    let map = params.as_object()?;
    let value = TARGET_KEYS
        .iter()
        .find_map(|k| map.get(*k).and_then(Value::as_str))
        .or_else(|| map.values().find_map(Value::as_str))?;
    let shown = strip_dir_prefix(value, &cwd.to_string_lossy())
        .map_or_else(|| value.to_owned(), str::to_owned);
    Some(shorten(&shown))
}

/// `value` relativo a `dir`, se ne fa parte. Confronto testuale e indipendente dall'OS:
/// `\` e `/` si equivalgono e i percorsi in stile Windows (`C:\…`) si confrontano senza
/// distinguere le maiuscole, così lo stream di un `agy` su Windows si legge anche altrove.
fn strip_dir_prefix<'a>(value: &'a str, dir: &str) -> Option<&'a str> {
    let dir = dir.trim_end_matches(['/', '\\']);
    if dir.is_empty() || value.len() <= dir.len() || !value.is_char_boundary(dir.len()) {
        return None;
    }
    let (head, rest) = value.split_at(dir.len());
    let windows = dir.as_bytes().get(1) == Some(&b':');
    let same = head.chars().zip(dir.chars()).all(|(a, b)| {
        let (a, b) = if a == '\\' { ('/', b) } else { (a, b) };
        let b = if b == '\\' { '/' } else { b };
        if windows {
            a.eq_ignore_ascii_case(&b)
        } else {
            a == b
        }
    });
    let rest = rest.strip_prefix(['/', '\\'])?;
    (same && !rest.is_empty()).then_some(rest)
}

fn shorten(text: &str) -> String {
    let one_line = text.replace(['\r', '\n'], " ");
    if one_line.chars().count() <= MAX_DETAIL {
        one_line
    } else {
        let cut: String = one_line.chars().take(MAX_DETAIL).collect();
        format!("{cut}…")
    }
}

/// Raccoglie gli eventi di un'esecuzione e li rende come righe di log leggibili.
#[derive(Debug, Default)]
pub struct StreamCollector {
    /// Conversazione.
    pub conversation_id: Option<String>,
    /// Modello.
    pub model: Option<String>,
    /// Evento finale.
    pub result: Option<RawResult>,
    /// Azioni negate (tool e motivo).
    pub denied: Vec<String>,
    /// Testo ricevuto e non ancora andato a capo.
    pending: String,
}

impl StreamCollector {
    /// Una riga di stdout: le righe di log da scrivere.
    pub fn feed(&mut self, line: &str, cwd: &Path) -> Vec<(Stream, String)> {
        let Some(event) = parse_line(line, cwd) else {
            return if line.trim().is_empty() {
                Vec::new()
            } else {
                vec![(Stream::Out, line.to_owned())]
            };
        };
        self.apply(event)
    }

    /// Applica un evento.
    pub fn apply(&mut self, event: StreamEvent) -> Vec<(Stream, String)> {
        let mut out = Vec::new();
        if !matches!(event, StreamEvent::Text { .. }) {
            self.flush_text(&mut out);
        }
        if event.is_permission_denied()
            && let StreamEvent::ToolFailed {
                name,
                target,
                message,
                ..
            } = &event
        {
            let what = target
                .as_ref()
                .map_or_else(|| name.clone(), |t| format!("{name} {t}"));
            self.denied.push(format!("{what}: {}", shorten(message)));
        }
        match event {
            StreamEvent::Init {
                conversation_id,
                model,
                permission_mode,
                tools,
            } => {
                self.conversation_id.clone_from(&conversation_id);
                self.model.clone_from(&model);
                let mut text = String::from("Sessione avviata");
                if let Some(id) = conversation_id {
                    text.push_str(&format!(" · conversazione {id}"));
                }
                if let Some(model) = model {
                    text.push_str(&format!(" · modello {model}"));
                }
                if let Some(mode) = permission_mode {
                    text.push_str(&format!(" · permessi {mode}"));
                }
                text.push_str(&format!(" · {tools} tool"));
                out.push((Stream::Sys, text));
            }
            StreamEvent::Text { delta, done, .. } => {
                self.pending.push_str(&delta);
                while let Some(pos) = self.pending.find('\n') {
                    let line: String = self.pending.drain(..=pos).collect();
                    out.push((Stream::Out, line.trim_end_matches(['\n', '\r']).to_owned()));
                }
                if done {
                    self.flush_text(&mut out);
                }
            }
            StreamEvent::ToolStarted { name, target, .. } => {
                let text = match target {
                    Some(t) => format!("→ {name} {t}"),
                    None => format!("→ {name}"),
                };
                out.push((Stream::Sys, text));
            }
            StreamEvent::ToolFinished { name, output, .. } => {
                let text = match output.filter(|o| !o.is_empty()) {
                    Some(o) => format!("  ✓ {name} · {o}"),
                    None => format!("  ✓ {name}"),
                };
                out.push((Stream::Sys, text));
            }
            StreamEvent::ToolFailed { name, message, .. } => {
                out.push((Stream::Err, format!("  ✗ {name}: {}", shorten(&message))));
            }
            StreamEvent::Result(result) => {
                if self.conversation_id.is_none() {
                    self.conversation_id = result.conversation_id.clone().filter(|c| !c.is_empty());
                }
                let mut text = format!("Esito {}", result.status);
                if let Some(secs) = result.duration_seconds {
                    text.push_str(&format!(" · {secs:.0} s"));
                }
                if let Some(usage) = result.usage() {
                    text.push_str(&format!(" · {} token", usage.total_tokens));
                }
                out.push((Stream::Sys, text));
                if let Some(error) = result.error.as_ref().filter(|e| !e.is_empty()) {
                    for line in error.lines() {
                        out.push((Stream::Err, line.to_owned()));
                    }
                }
                self.result = Some(result);
            }
            StreamEvent::Unknown => {}
        }
        out
    }

    fn flush_text(&mut self, out: &mut Vec<(Stream, String)>) {
        let rest = std::mem::take(&mut self.pending);
        let rest = rest.trim_end_matches(['\n', '\r']);
        if !rest.is_empty() {
            out.push((Stream::Out, rest.to_owned()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_messages_are_parsed_from_json_or_text() {
        let m = parse_commit_message(
            "```json\n{\"subject\": \"Aggiunge il login\", \"body\": \"\"}\n```",
        )
        .unwrap();
        assert_eq!(m.subject, "Aggiunge il login");
        assert_eq!(m.body, "");
        let m =
            parse_commit_message("\n`Corregge il parser`\n\nGestisce le righe vuote.\n").unwrap();
        assert_eq!(m.subject, "Corregge il parser");
        assert_eq!(m.body, "Gestisce le righe vuote.");
        assert!(parse_commit_message("   \n").is_none());
        let raw: RawResult = serde_json::from_str(
            r#"{"status":"SUCCESS","response":"x","structured_output":{"subject":"Oggetto","body":"Corpo"}}"#,
        )
        .unwrap();
        assert_eq!(raw.commit_message().unwrap().body, "Corpo");
    }

    const PLAN: &str = include_str!("../../../tests/fixtures/ai/analisi-plan.ndjson");
    const BAD_MODEL: &str = include_str!("../../../tests/fixtures/ai/modello-inesistente.ndjson");
    const DOCKER: &str = include_str!("../../../tests/fixtures/ai/analisi-build-docker.ndjson");

    fn cwd() -> &'static Path {
        Path::new("C:\\Users\\utente\\AppData\\Local\\Temp\\agyprobe\\ws")
    }

    #[test]
    fn real_docker_build_analysis_is_parsed() {
        let mut collector = StreamCollector::default();
        let cwd = Path::new("C:\\Users\\utente\\AppData\\Local\\Temp");
        let lines: Vec<String> = DOCKER
            .lines()
            .flat_map(|l| collector.feed(l, cwd))
            .map(|(_, text)| text)
            .collect();
        // I due comandi tentati dall'agente sono negati dalla regola command(*).
        assert_eq!(collector.denied.len(), 2, "{:?}", collector.denied);
        assert!(
            collector
                .denied
                .iter()
                .all(|d| d.starts_with("run_command"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("read_file") && l.contains("build.sh"))
        );
        let result = collector.result.expect("risultato");
        assert!(result.succeeded());
        let diagnosis = result.diagnosis().expect("output strutturato");
        assert_eq!(diagnosis.confidence, super::super::Confidence::Alta);
        assert!(diagnosis.root_cause.contains("config/version.txt"));
        assert!(diagnosis.files.iter().any(|f| f.starts_with("build.sh")));
    }

    #[test]
    fn paths_are_relative_to_the_working_dir_on_every_os() {
        assert_eq!(
            strip_dir_prefix(r"C:\Ws\src\a.rs", r"c:\ws"),
            Some(r"src\a.rs")
        );
        assert_eq!(
            strip_dir_prefix("/home/u/ws/src/a.rs", "/home/u/ws/"),
            Some("src/a.rs")
        );
        assert_eq!(strip_dir_prefix("/home/u/wsx/a.rs", "/home/u/ws"), None);
        assert_eq!(strip_dir_prefix("/home/U/ws/a.rs", "/home/u/ws"), None);
        assert_eq!(strip_dir_prefix("/home/u/ws", "/home/u/ws"), None);
    }

    #[test]
    fn real_analysis_stream_is_parsed() {
        let events: Vec<StreamEvent> = PLAN.lines().filter_map(|l| parse_line(l, cwd())).collect();
        assert!(matches!(
            &events[0],
            StreamEvent::Init { conversation_id: Some(id), permission_mode: Some(mode), tools, .. }
                if id == "ab38ec46-846f-4be9-a31f-84ca168495ed" && mode == "request-review" && *tools > 10
        ));
        // La lettura del file, con il percorso relativo alla cartella di lavoro.
        assert!(events.iter().any(|e| matches!(e,
            StreamEvent::ToolStarted { name, target: Some(t), .. } if name == "read_file" && t == "nota.txt")));
        // La scrittura negata dalla regola di divieto.
        let denied: Vec<&StreamEvent> =
            events.iter().filter(|e| e.is_permission_denied()).collect();
        assert_eq!(denied.len(), 1);
        let StreamEvent::Result(result) = events.last().unwrap() else {
            panic!("manca il risultato");
        };
        assert!(result.succeeded());
        let diagnosis = result.diagnosis().expect("output strutturato");
        assert_eq!(diagnosis.confidence, super::super::Confidence::Alta);
        assert!(diagnosis.root_cause.contains("42"));
        assert_eq!(result.usage().unwrap().total_tokens, 26229);
    }

    #[test]
    fn collector_renders_readable_lines() {
        let mut collector = StreamCollector::default();
        let lines: Vec<(Stream, String)> = PLAN
            .lines()
            .flat_map(|l| collector.feed(l, cwd()))
            .collect();
        assert!(
            lines[0]
                .1
                .starts_with("Sessione avviata · conversazione ab38ec46")
        );
        assert!(lines.iter().any(|(_, t)| t == "→ read_file nota.txt"));
        assert!(
            lines
                .iter()
                .any(|(s, t)| *s == Stream::Err && t.starts_with("  ✗ write_file"))
        );
        assert!(
            lines
                .iter()
                .any(|(_, t)| t.starts_with("Esito SUCCESS · 46 s · 26229 token"))
        );
        assert_eq!(collector.denied.len(), 1);
        assert_eq!(
            collector.conversation_id.as_deref(),
            Some("ab38ec46-846f-4be9-a31f-84ca168495ed")
        );
        assert!(collector.result.unwrap().diagnosis().is_some());
    }

    #[test]
    fn model_error_is_reported() {
        let mut collector = StreamCollector::default();
        let lines: Vec<(Stream, String)> = BAD_MODEL
            .lines()
            .flat_map(|l| collector.feed(l, cwd()))
            .collect();
        let result = collector.result.unwrap();
        assert!(!result.succeeded());
        assert!(
            result
                .error
                .unwrap()
                .contains("is not recognized as a known model")
        );
        assert!(
            lines
                .iter()
                .any(|(s, t)| *s == Stream::Err && t.contains("Gemini 4 Hydrogen"))
        );
    }

    #[test]
    fn text_deltas_are_joined_into_lines() {
        let mut c = StreamCollector::default();
        let step = |delta: &str, state: &str| {
            format!(
                r#"{{"event":"step_update","step_update":{{"step_index":3,"state":"{state}","step_type":"agent_response","text_delta":{}}}}}"#,
                serde_json::to_string(delta).unwrap()
            )
        };
        assert!(c.feed(&step("La causa ", "ACTIVE"), cwd()).is_empty());
        let out = c.feed(&step("è il Dockerfile.\nRiga 2", "ACTIVE"), cwd());
        assert_eq!(
            out,
            vec![(Stream::Out, "La causa è il Dockerfile.".to_owned())]
        );
        let out = c.feed(&step(" finita", "DONE"), cwd());
        assert_eq!(out, vec![(Stream::Out, "Riga 2 finita".to_owned())]);
    }

    #[test]
    fn non_json_and_unknown_events_are_tolerated() {
        let mut c = StreamCollector::default();
        assert_eq!(
            c.feed("Warning: qualcosa", cwd()),
            vec![(Stream::Out, "Warning: qualcosa".to_owned())]
        );
        assert!(
            c.feed(r#"{"event":"nuovo_evento","x":1}"#, cwd())
                .is_empty()
        );
        assert!(c.feed("{non json", cwd()).is_empty() || c.result.is_none());
    }

    #[test]
    fn diagnosis_is_found_inside_text() {
        let text = "Ecco:\n```json\n{\"rootCause\":\"x\",\"files\":[\"a\"],\"proposedFix\":\"y\",\"confidence\":\"media\"}\n```";
        let d = parse_diagnosis(text).unwrap();
        assert_eq!(d.files, vec!["a"]);
        assert!(parse_diagnosis("niente").is_none());
    }
}
