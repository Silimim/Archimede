//! Log store delle operazioni (§8.5).
//!
//! - stdout e stderr di ogni step arrivano **riga per riga** con timestamp e canale;
//! - ogni riga è **redatta** ([`redact`]) prima di qualsiasi altra cosa;
//! - doppia destinazione: un **ring buffer** in memoria per step (per la UI) e il **file
//!   completo** su disco, uno per tentativo: `<data>/runs/<jobId>/<stepId>.a<n>.log`,
//!   compresso (`.log.gz`) a fine job;
//! - le righe sono pubblicate su un canale `broadcast` per job: la shell le inoltra alla
//!   UI **a lotti** ([`batch_lines`], ~50 ms) senza saturare l'IPC;
//! - **retention** configurabile (età massima e spazio massimo, §8.5).

pub mod redact;
mod store;

use serde::{Deserialize, Serialize};
use specta::Type;

pub use redact::Redactor;
pub use store::{JobLogs, LogPage, LogStore, RetentionOutcome, StepLog, batch_lines};

/// Canale di provenienza di una riga.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Stream {
    /// Standard output del processo.
    Out,
    /// Standard error del processo.
    Err,
    /// Messaggio di Archimede (inizio tentativo, retry, rimozione lock…).
    Sys,
}

impl Stream {
    /// Carattere usato nei file di log.
    pub const fn tag(self) -> char {
        match self {
            Self::Out => 'o',
            Self::Err => 'e',
            Self::Sys => 's',
        }
    }

    /// Dal carattere dei file di log.
    pub const fn from_tag(tag: char) -> Option<Self> {
        match tag {
            'o' => Some(Self::Out),
            'e' => Some(Self::Err),
            's' => Some(Self::Sys),
            _ => None,
        }
    }
}

/// Una riga di log di uno step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    /// Step di provenienza.
    pub step_id: String,
    /// Tentativo (da 1).
    pub attempt: u32,
    /// Numero progressivo nel job (ordina le righe di step diversi).
    pub seq: u32,
    /// Istante in millisecondi dall'epoca Unix.
    pub ts: f64,
    /// Canale.
    pub stream: Stream,
    /// Testo (già redatto).
    pub text: String,
}

/// Lotto di righe inviato alla UI.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LogBatch {
    /// Job a cui appartengono le righe.
    pub job_id: String,
    /// Righe in ordine di arrivo.
    pub lines: Vec<LogLine>,
    /// Righe perse perché la UI non teneva il passo (restano nel file completo).
    pub dropped: u32,
}

/// Istante corrente in millisecondi dall'epoca Unix.
pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}
