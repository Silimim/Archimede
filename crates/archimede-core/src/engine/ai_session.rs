//! Sessioni AI (§4 `AiSession`, §9.2): cosa è stato chiesto all'agente, con quale esito,
//! e lo stato del branch di fix. Una sessione è eseguita da un job dell'Operation Engine
//! (stesso id): log, annullamento, semaforo AI e journal sono quelli di ogni altro job.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::model::{DirtyPolicy, ServiceRef};
use crate::adapters::ai::{AiDiagnosis, AiMode, AiOptions, AiUsage};
use crate::errors::OpError;
use crate::{Error, Result};

/// Un errore analizzato: lo step fallito di un job, con il suo report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiSource {
    /// Job fallito.
    pub job_id: String,
    /// Step fallito.
    pub step_id: String,
    /// Tentativo da analizzare (l'ultimo).
    pub attempt: u32,
    /// Servizio.
    pub service: ServiceRef,
    /// Codice dell'errore.
    pub code: String,
    /// Messaggio dell'errore.
    pub message: String,
    /// Titolo del job (es. "Build · shop").
    pub job_title: String,
}

/// Cosa chiedere all'agente (salvato nell'operazione del job: "riprova" lo ripete).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiJobSpec {
    /// Analisi o fix.
    pub mode: AiMode,
    /// Errori.
    pub sources: Vec<AiSource>,
    /// Nome del progetto (per il prompt).
    pub project: String,
    /// Opzioni dell'utente.
    pub options: AiOptions,
    /// Sessione da cui nasce (analisi → fix, fix → iterazione).
    pub parent_id: Option<String>,
    /// Iterazione: indicazioni dell'utente.
    pub feedback: Option<String>,
    /// Iterazione: conversazione da proseguire.
    pub conversation: Option<String>,
    /// Diagnosi dell'analisi da cui parte il fix (nel prompt).
    pub diagnosis: Option<AiDiagnosis>,
    /// Iterazione: il fix su cui si continua a lavorare.
    pub continue_fix: Option<AiFix>,
    /// Fix: modifiche non committate (blocca o stash confermato).
    pub dirty: DirtyPolicy,
}

/// Stato di una sessione.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum AiSessionStatus {
    /// In coda o in esecuzione.
    Running,
    /// Completata.
    Succeeded,
    /// Fallita (errore classificato nella sessione).
    Failed,
    /// Annullata.
    Cancelled,
    /// Interrotta dalla chiusura dell'app.
    Interrupted,
}

/// Stato del branch di fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum FixState {
    /// Il fix è sul branch e aspetta una decisione.
    Proposed,
    /// L'agente non ha modificato nulla: branch già eliminato, nessun residuo.
    Empty,
    /// Accettato: resta sul branch di fix (merge manuale).
    Accepted,
    /// Scartato: branch eliminato, ritorno al branch di partenza.
    Discarded,
    /// Sostituito da un'iterazione successiva sullo stesso branch.
    Superseded,
}

/// Un file cambiato dal fix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    /// Percorso relativo al repository.
    pub path: String,
    /// Righe aggiunte (assente per i file binari).
    pub additions: Option<u32>,
    /// Righe rimosse (assente per i file binari).
    pub deletions: Option<u32>,
}

/// Il branch di fix di una sessione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiFix {
    /// Repository.
    pub service: ServiceRef,
    /// `archimede/fix-<jobId>`.
    pub branch: String,
    /// Branch di partenza (assente: HEAD staccato).
    pub base_branch: Option<String>,
    /// Commit di partenza.
    pub base_head: String,
    /// Stash automatico delle modifiche dell'utente (da ripristinare scartando).
    pub stash: Option<String>,
    /// Job che ha creato lo stash (lo marca come ripristinato).
    pub stash_job: Option<String>,
    /// Commit del fix sul branch.
    pub commit: Option<String>,
    /// File cambiati rispetto al commit di partenza.
    pub files: Vec<FileChange>,
    /// Stato.
    pub state: FixState,
}

/// Una sessione AI come la vede la UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiSession {
    /// Id (uguale a quello del job).
    pub id: String,
    /// Analisi o fix.
    pub mode: AiMode,
    /// Stato.
    pub status: AiSessionStatus,
    /// Provider (es. "Antigravity").
    pub provider: String,
    /// Titolo.
    pub title: String,
    /// Progetto.
    pub project: String,
    /// Nodo da cui è partita.
    pub node_id: Option<String>,
    /// Servizi coinvolti.
    pub services: Vec<ServiceRef>,
    /// Errori analizzati.
    pub sources: Vec<AiSource>,
    /// Opzioni usate.
    pub options: AiOptions,
    /// Sessione da cui nasce.
    pub parent_id: Option<String>,
    /// Indicazioni dell'utente (iterazioni).
    pub feedback: Option<String>,
    /// Conversazione dell'agente (per iterare).
    pub conversation_id: Option<String>,
    /// Modello usato.
    pub model: Option<String>,
    /// Risultato strutturato.
    pub diagnosis: Option<AiDiagnosis>,
    /// Risposta testuale (quando manca il risultato strutturato, o per completezza).
    pub response: Option<String>,
    /// Token usati.
    pub usage: Option<AiUsage>,
    /// Errore, se fallita.
    pub error: Option<OpError>,
    /// Avvisi (permessi negati, file modificati durante un'analisi…).
    pub warnings: Vec<String>,
    /// Branch di fix.
    pub fix: Option<AiFix>,
    /// Creazione (ms dall'epoca).
    pub created_at: f64,
    /// Fine (ms dall'epoca).
    pub finished_at: Option<f64>,
}

impl AiSession {
    /// Il fix aspetta una decisione (accetta, scarta, itera).
    pub fn fix_pending(&self) -> bool {
        self.fix
            .as_ref()
            .is_some_and(|f| f.state == FixState::Proposed)
    }
}

fn enum_str<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => s,
        Ok(other) => other.to_string(),
        Err(_) => String::new(),
    }
}

#[allow(clippy::cast_possible_truncation)]
fn ms(v: f64) -> i64 {
    v as i64
}

/// Inserisce o aggiorna una sessione.
///
/// # Errors
///
/// Errori del database o di serializzazione.
pub fn save(conn: &Connection, session: &AiSession, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO ai_sessions (id, mode, status, parent_id, created_at, updated_at, data)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (id) DO UPDATE SET status = ?3, updated_at = ?6, data = ?7",
        params![
            session.id,
            enum_str(&session.mode),
            enum_str(&session.status),
            session.parent_id,
            ms(session.created_at),
            now,
            serde_json::to_string(session)?,
        ],
    )?;
    Ok(())
}

fn decode(data: &str) -> rusqlite::Result<AiSession> {
    serde_json::from_str(data).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into())
    })
}

/// Una sessione.
///
/// # Errors
///
/// `AI_SESSION_NOT_FOUND`; errori del database.
pub fn load(conn: &Connection, id: &str) -> Result<AiSession> {
    conn.query_row("SELECT data FROM ai_sessions WHERE id = ?1", [id], |r| {
        decode(&r.get::<_, String>(0)?)
    })
    .optional()?
    .ok_or_else(|| Error::not_found("AI_SESSION_NOT_FOUND", format!("sessione {id} non trovata")))
}

/// Le ultime sessioni, dalla più recente.
///
/// # Errors
///
/// Errori del database.
pub fn list(conn: &Connection, limit: u32) -> Result<Vec<AiSession>> {
    let mut stmt =
        conn.prepare("SELECT data FROM ai_sessions ORDER BY created_at DESC, id DESC LIMIT ?1")?;
    let rows = stmt.query_map([limit], |r| decode(&r.get::<_, String>(0)?))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Al riavvio: le sessioni rimaste in corso diventano interrotte.
///
/// # Errors
///
/// Errori del database.
pub fn mark_interrupted(conn: &Connection, now: i64) -> Result<usize> {
    let running = enum_str(&AiSessionStatus::Running);
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM ai_sessions WHERE status = ?1")?
        .query_map([&running], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in &ids {
        let mut session = load(conn, id)?;
        session.status = AiSessionStatus::Interrupted;
        #[allow(clippy::cast_precision_loss)]
        {
            session.finished_at = Some(now as f64);
        }
        save(conn, &session, now)?;
    }
    Ok(ids.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn session(id: &str, created: f64) -> AiSession {
        AiSession {
            id: id.into(),
            mode: AiMode::Analyze,
            status: AiSessionStatus::Running,
            provider: "Antigravity".into(),
            title: "Analisi".into(),
            project: "shop".into(),
            node_id: None,
            services: Vec::new(),
            sources: Vec::new(),
            options: AiOptions::default(),
            parent_id: None,
            feedback: None,
            conversation_id: None,
            model: None,
            diagnosis: None,
            response: None,
            usage: None,
            error: None,
            warnings: Vec::new(),
            fix: None,
            created_at: created,
            finished_at: None,
        }
    }

    #[test]
    fn sessions_are_saved_listed_and_interrupted() {
        let db = Database::open_in_memory().unwrap();
        let conn = db.connection();
        save(conn, &session("a", 1.0), 1).unwrap();
        save(conn, &session("b", 2.0), 2).unwrap();
        let mut done = session("a", 1.0);
        done.status = AiSessionStatus::Succeeded;
        save(conn, &done, 3).unwrap();
        let all = list(conn, 10).unwrap();
        assert_eq!(
            all.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        assert_eq!(load(conn, "a").unwrap().status, AiSessionStatus::Succeeded);
        assert_eq!(mark_interrupted(conn, 9).unwrap(), 1);
        assert_eq!(
            load(conn, "b").unwrap().status,
            AiSessionStatus::Interrupted
        );
        assert_eq!(load(conn, "x").unwrap_err().code(), "AI_SESSION_NOT_FOUND");
    }
}
