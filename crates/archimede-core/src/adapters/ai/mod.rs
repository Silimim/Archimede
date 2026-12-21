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
//! - [`prompt`]: template del prompt (§9.3), del messaggio di commit e schemi dell'output
//!   strutturato.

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

/// Output strutturato richiesto alla CLI (`--json-schema`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AiOutput {
    /// Solo testo.
    #[default]
    Text,
    /// Diagnosi (`rootCause`, `files`, `proposedFix`, `confidence`).
    Diagnosis,
    /// Messaggio di commit (`subject`, `body`).
    CommitMessage,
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
    /// Output strutturato richiesto.
    pub output: AiOutput,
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

/// Messaggio di commit proposto dall'AI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitMessage {
    /// Oggetto (una riga).
    pub subject: String,
    /// Corpo (può essere vuoto).
    #[serde(default)]
    pub body: String,
}

impl CommitMessage {
    /// Messaggio completo per `git commit -m`: oggetto, riga vuota, corpo.
    pub fn text(&self) -> String {
        let subject = self.subject.trim();
        let body = self.body.trim();
        if body.is_empty() {
            subject.to_owned()
        } else {
            format!("{subject}\n\n{body}")
        }
    }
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
    /// Messaggio di commit, se richiesto e valido.
    #[serde(default)]
    pub commit_message: Option<CommitMessage>,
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

/// Il modello a minor consumo tra quelli disponibili, per i compiti brevi come il
/// messaggio di commit: un Claude Haiku se il piano lo offre, poi i modelli «leggeri»
/// (flash, lite, mini, nano), poi la variante a ragionamento basso (`-low`). A parità
/// vince il primo elencato dalla CLI. `None`: nessun candidato, si usa il predefinito.
pub fn light_model(models: &[AiModel]) -> Option<&AiModel> {
    let rank = |m: &AiModel| {
        // Parole intere: «gemini» contiene «mini» ma non è un modello mini.
        let text = format!("{} {}", m.id, m.name).to_ascii_lowercase();
        let words: Vec<&str> = text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let has = |k: &str| words.contains(&k);
        if has("haiku") {
            Some(0)
        } else if has("lite") || has("nano") || has("mini") {
            Some(1)
        } else if has("flash") {
            Some(2)
        } else if has("low") {
            Some(3)
        } else {
            None
        }
    };
    models
        .iter()
        .filter_map(|m| rank(m).map(|r| (r, m)))
        .min_by_key(|(r, _)| *r)
        .map(|(_, m)| m)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn models(ids: &[&str]) -> Vec<AiModel> {
        ids.iter()
            .map(|id| AiModel {
                id: (*id).to_owned(),
                name: (*id).to_owned(),
                claude: id.contains("claude"),
            })
            .collect()
    }

    #[test]
    fn the_lightest_model_is_preferred() {
        let pick = |ids: &[&str]| light_model(&models(ids)).map(|m| m.id.clone());
        // I modelli reali del piano usato per la verifica (§9.1): la prima variante -low.
        assert_eq!(
            pick(&[
                "gemini-helium-high",
                "gemini-helium-low",
                "gemini-4-hydrogen-high",
                "gemini-4-hydrogen-low",
            ])
            .as_deref(),
            Some("gemini-helium-low")
        );
        assert_eq!(
            pick(&[
                "gemini-4-hydrogen-low",
                "claude-opus-5-5",
                "claude-haiku-5-5"
            ])
            .as_deref(),
            Some("claude-haiku-5-5")
        );
        assert_eq!(
            pick(&["gemini-pro", "gemini-flash", "gemini-flash-lite"]).as_deref(),
            Some("gemini-flash-lite")
        );
        // «gemini» non è «mini»: nessun candidato, decide la CLI.
        assert_eq!(pick(&["gemini-4-hydrogen-high", "claude-opus-5-5"]), None);
    }

    #[test]
    fn commit_message_text_joins_subject_and_body() {
        let m = CommitMessage {
            subject: " Aggiorna il README ".into(),
            body: "\nPerché sì.\n".into(),
        };
        assert_eq!(m.text(), "Aggiorna il README\n\nPerché sì.");
        let m = CommitMessage {
            subject: "Solo oggetto".into(),
            body: "  ".into(),
        };
        assert_eq!(m.text(), "Solo oggetto");
    }
}
