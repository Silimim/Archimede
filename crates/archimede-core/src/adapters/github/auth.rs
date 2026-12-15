//! Autenticazione verso GitHub (§10): token di `gh auth token` se la GitHub CLI è
//! installata e autenticata, altrimenti il token inserito dall'utente nelle impostazioni e
//! salvato nel keyring di sistema. Il token non viene mai scritto nei log, nel database o
//! negli eventi verso la UI.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use specta::Type;
use tokio_util::sync::CancellationToken;

use super::api::GithubApi;
use super::model::RateLimitInfo;
use crate::adapters::docker::settings::SecretStore;
use crate::errors::OpError;
use crate::process::{NullSink, ProcessSpec};

/// Chiave del token nel keyring (servizio `Archimede`).
pub const KEYRING_KEY: &str = "github-token";
/// Tempo massimo per `gh auth token`.
const GH_TIMEOUT: Duration = Duration::from_secs(15);

/// Da dove viene il token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TokenSource {
    /// `gh auth token`.
    GhCli,
    /// Keyring di sistema (inserito nelle impostazioni).
    Keyring,
}

/// Un token risolto. `Debug` non mostra il valore.
#[derive(Clone)]
pub struct ResolvedToken {
    /// Valore (mai nei log).
    pub value: String,
    /// Origine.
    pub source: TokenSource,
}

impl std::fmt::Debug for ResolvedToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedToken")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Stato dell'autenticazione per la UI.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GithubAuthStatus {
    /// C'è un token utilizzabile.
    pub authenticated: bool,
    /// Origine del token in uso.
    pub source: Option<TokenSource>,
    /// Utente GitHub del token.
    pub login: Option<String>,
    /// La GitHub CLI è installata.
    pub gh_found: bool,
    /// C'è un token salvato nel keyring.
    pub keyring_token: bool,
    /// Problema (es. token rifiutato o keyring non disponibile).
    pub error: Option<OpError>,
    /// Limite di richieste dopo l'ultima risposta.
    pub rate: Option<RateLimitInfo>,
    /// Ultima verifica (ms dall'epoca).
    pub checked_at: Option<f64>,
}

/// Token di `gh auth token --hostname github.com`, se `gh` è autenticato.
///
/// # Errors
///
/// Messaggio leggibile se `gh` non parte o non risponde in tempo.
pub async fn token_from_gh(gh: &Path) -> Result<Option<String>, String> {
    let spec = ProcessSpec::new(gh.as_os_str())
        .args(["auth", "token", "--hostname", "github.com"])
        // Nessun prompt interattivo e nessun aggiornamento automatico.
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .timeout(GH_TIMEOUT)
        .capture_stdout();
    let out = crate::process::run(&spec, Arc::new(NullSink), &CancellationToken::new())
        .await
        .map_err(|e| format!("gh non avviabile: {e}"))?;
    if !out.success() {
        // `gh` non autenticato: esce con codice 1.
        return Ok(None);
    }
    Ok(out
        .stdout
        .iter()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .map(str::to_owned))
}

/// Token dal keyring.
///
/// # Errors
///
/// Il keyring non è disponibile.
pub fn token_from_keyring(store: &dyn SecretStore) -> Result<Option<String>, String> {
    Ok(store
        .get(KEYRING_KEY)?
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty()))
}

/// Risolve il token: prima `gh`, poi il keyring. Restituisce anche il problema incontrato
/// (es. keyring non disponibile), da mostrare se non c'è un token.
pub async fn resolve_token(
    gh: Option<&Path>,
    store: &dyn SecretStore,
) -> (Option<ResolvedToken>, Option<String>) {
    let mut problem = None;
    if let Some(gh) = gh {
        match token_from_gh(gh).await {
            Ok(Some(value)) => {
                return (
                    Some(ResolvedToken {
                        value,
                        source: TokenSource::GhCli,
                    }),
                    None,
                );
            }
            Ok(None) => {}
            Err(err) => problem = Some(err),
        }
    }
    match token_from_keyring(store) {
        Ok(Some(value)) => (
            Some(ResolvedToken {
                value,
                source: TokenSource::Keyring,
            }),
            None,
        ),
        Ok(None) => (None, problem),
        Err(err) => (None, Some(format!("keyring non disponibile: {err}"))),
    }
}

/// Valida un token inserito dall'utente prima di salvarlo (forma, non validità).
///
/// # Errors
///
/// Messaggio se il token è vuoto, troppo lungo o contiene spazi o caratteri di controllo.
pub fn validate_token(token: &str) -> Result<&str, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("il token è vuoto".into());
    }
    if token.len() > 512 {
        return Err("il token è troppo lungo".into());
    }
    if token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("il token contiene spazi o caratteri non validi".into());
    }
    Ok(token)
}

/// Utente del token (`GET /user`): verifica che il token funzioni.
///
/// # Errors
///
/// Come [`GithubApi::get_json`]: `GH_AUTH` per un token rifiutato.
pub async fn whoami(api: &GithubApi) -> Result<String, OpError> {
    #[derive(Deserialize)]
    struct User {
        login: String,
    }
    Ok(api.get_json::<User>("/user").await?.value.login)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::docker::settings::MemoryStore;

    #[test]
    fn tokens_are_validated() {
        assert_eq!(validate_token("  ghp_abc123  "), Ok("ghp_abc123"));
        assert!(validate_token("").is_err());
        assert!(validate_token("ghp abc").is_err());
        assert!(validate_token(&"x".repeat(600)).is_err());
    }

    #[test]
    fn debug_never_shows_the_token() {
        let token = ResolvedToken {
            value: ["ghp", "segretissimo"].join("_"),
            source: TokenSource::Keyring,
        };
        assert!(!format!("{token:?}").contains("segretissimo"));
    }

    #[tokio::test]
    async fn keyring_is_the_fallback_without_gh() {
        let store = MemoryStore::default();
        let (token, problem) = resolve_token(None, &store).await;
        assert!(token.is_none() && problem.is_none());
        store.set(KEYRING_KEY, " tok_123 ").unwrap();
        let (token, _) = resolve_token(None, &store).await;
        let token = token.unwrap();
        assert_eq!(token.value, "tok_123");
        assert_eq!(token.source, TokenSource::Keyring);
    }

    #[tokio::test]
    async fn missing_gh_falls_back_to_keyring() {
        let store = MemoryStore::default();
        store.set(KEYRING_KEY, "tok_456").unwrap();
        let (token, _) = resolve_token(Some(Path::new("/percorso/inesistente/gh")), &store).await;
        assert_eq!(token.unwrap().source, TokenSource::Keyring);
    }
}
