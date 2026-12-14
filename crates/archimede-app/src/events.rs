//! Eventi verso la UI (§11.3): la UI non fa polling, reagisce ai cambiamenti.

use archimede_core::adapters::github::auth::GithubAuthStatus;
use archimede_core::adapters::github::model::GithubServiceStatus;
use archimede_core::engine::ai_session::AiSession;
use archimede_core::engine::model::JobSummary;
use archimede_core::model::{HealthChange, TreeChange};
use serde::{Deserialize, Serialize};
use specta::Type;

/// La struttura dell'albero del workspace è cambiata: la UI rilegge l'albero.
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "tree_changed")]
pub struct TreeChanged(pub TreeChange);

/// È cambiato solo lo stato di alcuni nodi: la UI li aggiorna sul posto.
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "node_health_changed")]
pub struct NodeHealthChanged(pub HealthChange);

/// Un job è cambiato (aggiornamenti raccolti a lotti di ~60 ms dall'engine).
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "job_updated")]
pub struct JobUpdated(pub JobSummary);

/// Un job è terminato (report scritti, log compressi).
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "job_finished")]
pub struct JobFinished(pub JobSummary);

/// Una sessione AI è cambiata (avvio, diagnosi pronta, fix proposto, accettato o scartato).
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "ai_session_changed")]
pub struct AiSessionChanged(pub AiSession);

/// Nuovo stato GitHub di un servizio (CI del branch, PR aperte, errore di lettura).
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "github_status_changed")]
pub struct GithubStatusChanged(pub GithubServiceStatus);

/// È cambiato lo stato dell'autenticazione GitHub (avvio, token salvato o rimosso).
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "github_auth_changed")]
pub struct GithubAuthChanged(pub GithubAuthStatus);
