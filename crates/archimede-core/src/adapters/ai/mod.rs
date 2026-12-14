//! Adapter AI (§9): il trait [`AiProvider`] e la sua prima implementazione,
//! [`AntigravityProvider`], basata su `agy -p` in modalità headless.
//!
//! Tutto ciò che dipende dalla CLI (nomi dei flag, formato dello stream, messaggi di
//! errore) resta dentro [`antigravity`]: l'Operation Engine vede solo richieste, esiti e
//! errori classificati. Un provider diverso (es. Claude Code CLI, `claude -p`) si aggiunge
//! implementando il trait, senza toccare il resto dell'app.
//!
//! - [`stream`]: parser dello stream NDJSON (`--output-format stream-json`) in eventi
//!   tipizzati, verificato su output reali di `agy`;
//! - [`prompt`]: template del prompt (§9.3) e schema dell'output strutturato.

pub mod antigravity;
pub mod prompt;
pub mod stream;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use specta::Type;
use tokio_util::sync::CancellationToken;

pub use antigravity::AntigravityProvider;

use crate::errors::OpError;
use crate::process::LineSink;

/// Future restituita dai metodi del provider (il trait resta usabile come `dyn`).
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Modalità di una sessione AI (§9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum AiMode {
    /// Sola lettura: diagnosi, nessuna modifica ai file.
    Analyze,
    /// Modifica dei file su un branch dedicato.
    Fix,
}

/// Opzioni scelte dall'utente nelle impostazioni (salvate con il job: "riprova" le
/// riusa).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiOptions {
    /// Modello (id della CLI, es. `gemini-4-hydrogen-high`); assente: quello predefinito
    /// della CLI.
    #[serde(default)]
    pub model: Option<String>,
    /// Tempo massimo in secondi (assente: `[engine.timeouts] ai_secs`, 10 minuti).
    #[serde(default)]
    pub timeout_secs: Option<u32>,
    /// Opzione avanzata: approva da sola ogni richiesta di permesso dei tool (comandi,
    /// scritture). Le regole di divieto di Archimede (niente git, niente `.git/`)
    /// restano valide.
    #[serde(default)]
    pub skip_permissions: bool,
}

/// Una richiesta al provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiRequest {
    /// Modalità.
    pub mode: AiMode,
    /// Cartella di lavoro (il repository del servizio, o la cartella del progetto).
    pub cwd: PathBuf,
    /// Repository su cui l'agente lavora (protetti: niente scritture in `.git/`).
    pub repos: Vec<PathBuf>,
    /// Cartelle aggiuntive leggibili (report e log copiati per la sessione).
    pub read_dirs: Vec<PathBuf>,
    /// Prompt.
    pub prompt: String,
    /// Modello (assente: predefinito della CLI).
    pub model: Option<String>,
    /// Tempo massimo.
    pub timeout: Duration,
    /// Conversazione da proseguire (iterazione di un fix).
    pub conversation: Option<String>,
    /// Chiede l'output strutturato (`rootCause`, `files`, `proposedFix`, `confidence`).
    pub structured: bool,
    /// Auto-approvazione dei tool (opzione avanzata).
    pub skip_permissions: bool,
    /// File in cui salvare lo stream grezzo del provider (diagnosi di casi inattesi).
    pub raw_log: Option<PathBuf>,
}

/// Confidenza della diagnosi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// Bassa.
    #[serde(alias = "low")]
    Bassa,
    /// Media.
    #[serde(alias = "medium")]
    Media,
    /// Alta.
    #[serde(alias = "high")]
    Alta,
}

/// Risultato strutturato (§9.2): la card del pannello AI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiDiagnosis {
    /// Causa radice.
    pub root_cause: String,
    /// File coinvolti (relativi al repository, eventualmente con la riga).
    #[serde(default)]
    pub files: Vec<String>,
    /// Correzione proposta (in modalità fix: cosa è stato cambiato).
    pub proposed_fix: String,
    /// Confidenza.
    pub confidence: Confidence,
}

/// Token usati.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsage {
    /// Token in ingresso.
    pub input_tokens: u32,
    /// Token in uscita.
    pub output_tokens: u32,
    /// Totale.
    pub total_tokens: u32,
}

/// Esito di un'esecuzione riuscita.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiOutcome {
    /// Id della conversazione (per proseguirla).
    pub conversation_id: Option<String>,
    /// Modello usato, se la CLI lo dichiara.
    pub model: Option<String>,
    /// Risposta testuale completa.
    pub response: String,
    /// Risultato strutturato, se richiesto e valido.
    pub diagnosis: Option<AiDiagnosis>,
    /// Token usati.
    pub usage: Option<AiUsage>,
    /// Durata dichiarata dalla CLI, in secondi.
    pub duration_secs: Option<f64>,
    /// Azioni dell'agente negate (permessi in headless, regole di divieto).
    pub denied: Vec<String>,
}

/// Un modello disponibile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiModel {
    /// Id da passare alla CLI.
    pub id: String,
    /// Nome mostrato.
    pub name: String,
    /// È un modello Claude.
    pub claude: bool,
}

/// Stato del provider (§8.2: installato? autenticato? versione?).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProviderHealth {
    /// Nome del provider.
    pub provider: String,
    /// La CLI è installata.
    pub installed: bool,
    /// Percorso dell'eseguibile.
    pub path: Option<String>,
    /// Versione.
    pub version: Option<String>,
    /// Autenticata (assente: non verificabile con questa versione della CLI).
    pub authenticated: Option<bool>,
    /// Modelli disponibili sul piano dell'utente (letti solo se richiesti).
    pub models: Option<Vec<AiModel>>,
    /// Problema bloccante (`AI_CLI_MISSING`, `AI_NOT_AUTHENTICATED`…).
    pub error: Option<OpError>,
}

impl ProviderHealth {
    /// Il provider può eseguire una sessione.
    pub fn ready(&self) -> bool {
        self.installed && self.authenticated != Some(false)
    }
}

/// Dove scrive il provider durante un'esecuzione.
#[derive(Clone)]
pub struct AiRun {
    /// Log dello step: eventi dello stream resi leggibili, stderr della CLI.
    pub log: Arc<dyn LineSink>,
    /// Annullamento (termina l'albero dei processi).
    pub cancel: CancellationToken,
}

impl std::fmt::Debug for AiRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiRun").finish_non_exhaustive()
    }
}

/// Un provider AI (§9.5).
pub trait AiProvider: Send + Sync {
    /// Nome mostrato (es. "Antigravity").
    fn name(&self) -> &'static str;

    /// Comando mostrato nei log e nei report (es. `agy`).
    fn program_name(&self) -> String;

    /// Stato: installato, versione, autenticato. Con `models` legge anche i modelli
    /// disponibili (più lento: interroga il servizio).
    fn health(&self, models: bool) -> BoxFuture<'_, ProviderHealth>;

    /// Analisi in sola lettura.
    ///
    /// # Errors
    ///
    /// Errore classificato (`AI_*`, `CANCELLED`, `PROCESS_*`).
    fn analyze(&self, req: AiRequest, run: AiRun) -> BoxFuture<'_, Result<AiOutcome, OpError>>;

    /// Correzione: l'agente può modificare i file della cartella di lavoro.
    ///
    /// # Errors
    ///
    /// Errore classificato (`AI_*`, `CANCELLED`, `PROCESS_*`).
    fn fix(&self, req: AiRequest, run: AiRun) -> BoxFuture<'_, Result<AiOutcome, OpError>>;
}
