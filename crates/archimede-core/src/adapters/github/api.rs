//! Client dell'API REST di GitHub (§10) costruito su `octocrab`, solo in lettura.
//!
//! - **Richieste condizionali**: ogni risposta con `ETag` viene messa in cache; la richiesta
//!   successiva manda `If-None-Match` e un `304 Not Modified` riusa il corpo salvato. Con un
//!   token, i `304` non consumano il limite primario di richieste di GitHub.
//! - **Rate limit**: le intestazioni `x-ratelimit-*` vengono lette a ogni risposta; un limite
//!   esaurito (primario o secondario) diventa `GH_RATE_LIMIT` con l'attesa suggerita.
//! - Il token viene allegato da octocrab **solo** verso l'host dell'API: il download dei log
//!   segue a mano il redirect verso lo storage firmato, senza credenziali.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::StatusCode;
use http::header::{ACCEPT, ETAG, HeaderMap, HeaderValue, IF_NONE_MATCH, LOCATION, RETRY_AFTER};
use http_body_util::BodyExt;
use octocrab::Octocrab;
use serde::de::DeserializeOwned;

use super::model::RateLimitInfo;
use crate::errors::{OpError, codes};

/// API pubblica di GitHub.
pub const GITHUB_API: &str = "https://api.github.com";
/// Versione dell'API REST richiesta.
const API_VERSION: &str = "2022-11-28";
/// Voci massime nella cache delle risposte (le più vecchie vengono scartate).
const MAX_CACHE_ENTRIES: usize = 2048;
/// Attesa usata quando GitHub segnala un limite secondario senza dire quanto attendere.
const SECONDARY_LIMIT_WAIT: Duration = Duration::from_secs(60);

/// Risposta letta dall'API.
#[derive(Debug, Clone)]
pub struct Fetched<T> {
    /// Valore.
    pub value: T,
    /// `false` se GitHub ha risposto `304` e il valore viene dalla cache.
    pub modified: bool,
}

#[derive(Debug, Clone)]
struct Cached {
    etag: HeaderValue,
    body: Arc<[u8]>,
    used: u64,
}

/// Contatori delle richieste (diagnostica e test).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ApiStats {
    /// Richieste inviate.
    pub requests: u64,
    /// Risposte `304` (servite dalla cache).
    pub not_modified: u64,
}

/// Richieste massime per una lettura (la prima più al massimo 3 redirect dell'API).
const MAX_API_REDIRECTS: usize = 4;

/// Client GitHub autenticato.
pub struct GithubApi {
    crab: Octocrab,
    /// Host dell'API: i redirect si seguono solo verso questo host.
    authority: Option<http::uri::Authority>,
    /// Redirect permanenti già visti (repository rinominati): richiesta → destinazione.
    moved: Mutex<HashMap<String, String>>,
    cache: Mutex<HashMap<String, Cached>>,
    rate: Mutex<Option<RateLimitInfo>>,
    tick: AtomicU64,
    requests: AtomicU64,
    not_modified: AtomicU64,
}

impl std::fmt::Debug for GithubApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Mai il token.
        f.debug_struct("GithubApi").finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

impl GithubApi {
    /// Client verso `base_uri` (default: l'API pubblica) con il token indicato.
    ///
    /// # Errors
    ///
    /// `GH_UNKNOWN` se il client HTTP non può essere costruito (URI non valido).
    pub fn new(token: &str, base_uri: Option<&str>) -> Result<Self, OpError> {
        let user_agent = format!("Archimede/{}", env!("CARGO_PKG_VERSION"));
        let builder = Octocrab::builder()
            .personal_token(token.to_owned())
            .add_header(http::header::USER_AGENT, user_agent)
            .add_header(
                http::header::HeaderName::from_static("x-github-api-version"),
                API_VERSION.to_owned(),
            )
            .set_connect_timeout(Some(Duration::from_secs(10)))
            .set_read_timeout(Some(Duration::from_secs(30)))
            .base_uri(base_uri.unwrap_or(GITHUB_API))
            .map_err(|e| OpError::new(codes::GH_UNKNOWN).with_detail(e.to_string()))?;
        let crab = builder
            .build()
            .map_err(|e| OpError::new(codes::GH_UNKNOWN).with_detail(e.to_string()))?;
        let authority = base_uri
            .unwrap_or(GITHUB_API)
            .parse::<http::Uri>()
            .ok()
            .and_then(|u| u.authority().cloned());
        Ok(Self {
            crab,
            authority,
            moved: Mutex::default(),
            cache: Mutex::default(),
            rate: Mutex::default(),
            tick: AtomicU64::new(0),
            requests: AtomicU64::new(0),
            not_modified: AtomicU64::new(0),
        })
    }

    /// Ultimo stato del limite di richieste letto dalle risposte.
    pub fn rate(&self) -> Option<RateLimitInfo> {
        lock(&self.rate).clone()
    }

    /// Contatori delle richieste.
    pub fn stats(&self) -> ApiStats {
        ApiStats {
            requests: self.requests.load(Ordering::Relaxed),
            not_modified: self.not_modified.load(Ordering::Relaxed),
        }
    }

    /// `GET` di una risorsa JSON (`route` relativo, es. `/repos/o/r/pulls?state=open`), con
    /// richiesta condizionale se la risorsa è già in cache.
    ///
    /// # Errors
    ///
    /// `GH_AUTH`, `GH_NOT_FOUND`, `GH_RATE_LIMIT` (con `retry_after_ms`), `GH_NETWORK`,
    /// `GH_UNKNOWN` (risposta non valida).
    pub async fn get_json<T: DeserializeOwned>(&self, route: &str) -> Result<Fetched<T>, OpError> {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/vnd.github+json"),
        );
        let cached = lock(&self.cache).get(route).cloned();
        if let Some(cached) = &cached {
            headers.insert(IF_NONE_MATCH, cached.etag.clone());
        }
        let (status, response_headers, body) = self.send_api(route, headers).await?;
        let (bytes, modified): (Arc<[u8]>, bool) = if status == StatusCode::NOT_MODIFIED {
            self.not_modified.fetch_add(1, Ordering::Relaxed);
            match cached {
                Some(cached) => {
                    self.touch_cache(route);
                    (cached.body, false)
                }
                None => {
                    return Err(OpError::new(codes::GH_UNKNOWN)
                        .with_detail("304 senza una risposta in cache"));
                }
            }
        } else if status.is_success() {
            let body: Arc<[u8]> = Arc::from(body);
            if let Some(etag) = response_headers.get(ETAG) {
                self.store_cache(route, etag.clone(), Arc::clone(&body));
            }
            (body, true)
        } else {
            return Err(self.failure(status, &response_headers, &body));
        };
        let value = serde_json::from_slice(&bytes).map_err(|e| {
            OpError::new(codes::GH_UNKNOWN).with_detail(format!("risposta non valida: {e}"))
        })?;
        Ok(Fetched { value, modified })
    }

    /// Log completo di un job di GitHub Actions (testo). Se supera `max_bytes` si tiene la
    /// parte finale, dove di solito c'è l'errore.
    ///
    /// # Errors
    ///
    /// Come [`GithubApi::get_json`]; `GH_NOT_FOUND` se i log sono scaduti o eliminati.
    pub async fn job_log(
        &self,
        owner: &str,
        repo: &str,
        job_id: u64,
        max_bytes: usize,
    ) -> Result<String, OpError> {
        let route = format!("/repos/{owner}/{repo}/actions/jobs/{job_id}/logs");
        let (status, headers, body) = self.send_api(&route, HeaderMap::new()).await?;
        let body = if status.is_redirection() {
            let location = headers
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    OpError::new(codes::GH_UNKNOWN).with_detail("redirect dei log senza Location")
                })?
                .to_owned();
            // L'URL firmato punta a uno storage esterno: octocrab non vi allega il token.
            let (status, headers, body) = self.send(&location, HeaderMap::new()).await?;
            if !status.is_success() {
                return Err(self.failure(status, &headers, &body));
            }
            body
        } else if status.is_success() {
            body
        } else {
            return Err(self.failure(status, &headers, &body));
        };
        let start = body.len().saturating_sub(max_bytes);
        let mut text = String::from_utf8_lossy(&body[start..]).into_owned();
        if start > 0 {
            // Si riparte da una riga intera.
            if let Some(newline) = text.find('\n') {
                text.drain(..=newline);
            }
            text.insert_str(
                0,
                &format!("[… log troncato: mostrati gli ultimi {max_bytes} byte]\n"),
            );
        }
        Ok(text)
    }

    /// Come [`Self::send`], ma segue i redirect dell'API verso lo stesso host (repository
    /// rinominati o trasferiti: `301` verso `/repositories/{id}/…`), al massimo 3, con gli
    /// stessi header (anche `If-None-Match`). Un redirect verso un altro host (es. lo storage
    /// dei log) viene restituito al chiamante.
    async fn send_api(
        &self,
        route: &str,
        headers: HeaderMap,
    ) -> Result<(StatusCode, HeaderMap, Vec<u8>), OpError> {
        let known = lock(&self.moved).get(route).cloned();
        let mut uri = known.clone().unwrap_or_else(|| route.to_owned());
        let mut permanent = true;
        for _ in 0..MAX_API_REDIRECTS {
            let response = self.send(&uri, headers.clone()).await?;
            let (status, response_headers, _) = &response;
            let is_permanent = matches!(
                *status,
                StatusCode::MOVED_PERMANENTLY | StatusCode::PERMANENT_REDIRECT
            );
            if !is_permanent
                && !matches!(*status, StatusCode::FOUND | StatusCode::TEMPORARY_REDIRECT)
            {
                if status.is_success() || *status == StatusCode::NOT_MODIFIED {
                    if permanent && uri != route && known.as_deref() != Some(uri.as_str()) {
                        // Le prossime richieste vanno direttamente alla destinazione.
                        let mut moved = lock(&self.moved);
                        if moved.len() >= MAX_CACHE_ENTRIES {
                            moved.clear();
                        }
                        moved.insert(route.to_owned(), uri.clone());
                    }
                } else if known.is_some() {
                    lock(&self.moved).remove(route);
                }
                return Ok(response);
            }
            permanent &= is_permanent;
            match response_headers
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|location| self.same_api(location))
            {
                Some(next) => uri = next,
                None => return Ok(response),
            }
        }
        Err(OpError::new(codes::GH_UNKNOWN).with_detail("troppi redirect dall'API di GitHub"))
    }

    /// `Location` relativo o verso l'host dell'API, altrimenti `None`.
    fn same_api(&self, location: &str) -> Option<String> {
        if location.starts_with('/') {
            return Some(location.to_owned());
        }
        let uri = location.parse::<http::Uri>().ok()?;
        (uri.scheme_str() == Some("https") || uri.scheme_str() == Some("http")).then_some(())?;
        (uri.authority()? == self.authority.as_ref()?).then(|| location.to_owned())
    }

    async fn send(
        &self,
        uri: &str,
        headers: HeaderMap,
    ) -> Result<(StatusCode, HeaderMap, Vec<u8>), OpError> {
        self.requests.fetch_add(1, Ordering::Relaxed);
        let response = self
            .crab
            ._get_with_headers(uri, Some(headers))
            .await
            .map_err(|e| network_error(&e))?;
        let status = response.status();
        // Solo il percorso: la query degli URL firmati (log) non va nei log.
        tracing::debug!(
            path = uri.split('?').next().unwrap_or_default(),
            status = status.as_u16(),
            "richiesta GitHub"
        );
        let headers = response.headers().clone();
        self.read_rate(&headers);
        let body = response
            .into_body()
            .collect()
            .await
            .map_err(|e| network_error(&e))?
            .to_bytes()
            .to_vec();
        Ok((status, headers, body))
    }

    fn read_rate(&self, headers: &HeaderMap) {
        let number = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
        };
        let resource = headers
            .get("x-ratelimit-resource")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("core");
        if resource != "core" {
            return;
        }
        if let (Some(limit), Some(remaining), Some(reset)) = (
            number("x-ratelimit-limit"),
            number("x-ratelimit-remaining"),
            number("x-ratelimit-reset"),
        ) {
            let info = RateLimitInfo {
                limit: u32::try_from(limit).unwrap_or(u32::MAX),
                remaining: u32::try_from(remaining).unwrap_or(u32::MAX),
                used: number("x-ratelimit-used")
                    .map_or(0, |u| u32::try_from(u).unwrap_or(u32::MAX)),
                #[allow(clippy::cast_precision_loss)]
                reset_at: reset as f64 * 1000.0,
            };
            *lock(&self.rate) = Some(info);
        }
    }

    fn failure(&self, status: StatusCode, headers: &HeaderMap, body: &[u8]) -> OpError {
        let message = serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_owned))
            .unwrap_or_default();
        let detail = if message.is_empty() {
            format!("HTTP {}", status.as_u16())
        } else {
            format!("HTTP {}: {message}", status.as_u16())
        };
        match status {
            StatusCode::UNAUTHORIZED => OpError::new(codes::GH_AUTH).with_detail(detail),
            StatusCode::NOT_FOUND | StatusCode::GONE => {
                OpError::new(codes::GH_NOT_FOUND).with_detail(detail)
            }
            StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
                match self.rate_limit_wait(status, headers, &message) {
                    Some(wait) => {
                        let mut err = OpError::new(codes::GH_RATE_LIMIT).with_detail(detail);
                        err.retry_after_ms =
                            Some(u32::try_from(wait.as_millis()).unwrap_or(u32::MAX));
                        err
                    }
                    None => OpError::new(codes::GH_AUTH).with_detail(detail),
                }
            }
            s if s.is_server_error() => OpError::new(codes::GH_NETWORK).with_detail(detail),
            _ => OpError::new(codes::GH_UNKNOWN).with_detail(detail),
        }
    }

    /// Attesa per un limite esaurito, se la risposta è un rate limit.
    fn rate_limit_wait(
        &self,
        status: StatusCode,
        headers: &HeaderMap,
        message: &str,
    ) -> Option<Duration> {
        if let Some(seconds) = headers
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
        {
            return Some(Duration::from_secs(seconds.max(1)));
        }
        let exhausted = headers
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim() == "0");
        if exhausted {
            let reset = headers
                .get("x-ratelimit-reset")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<f64>().ok())
                .map_or(0.0, |s| s * 1000.0);
            let wait_ms = (reset - now_ms()).max(1000.0);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            return Some(Duration::from_millis(wait_ms as u64));
        }
        let lower = message.to_ascii_lowercase();
        if status == StatusCode::TOO_MANY_REQUESTS || lower.contains("rate limit") {
            return Some(SECONDARY_LIMIT_WAIT);
        }
        None
    }

    fn store_cache(&self, route: &str, etag: HeaderValue, body: Arc<[u8]>) {
        let used = self.tick.fetch_add(1, Ordering::Relaxed);
        let mut cache = lock(&self.cache);
        if cache.len() >= MAX_CACHE_ENTRIES && !cache.contains_key(route) {
            // Si scarta la voce usata meno di recente.
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, c)| c.used)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest);
            }
        }
        cache.insert(route.to_owned(), Cached { etag, body, used });
    }

    fn touch_cache(&self, route: &str) {
        let used = self.tick.fetch_add(1, Ordering::Relaxed);
        if let Some(entry) = lock(&self.cache).get_mut(route) {
            entry.used = used;
        }
    }
}

fn network_error(err: &dyn std::fmt::Display) -> OpError {
    OpError::new(codes::GH_NETWORK).with_detail(err.to_string())
}

/// Codifica un componente di un URL (nomi di branch nelle query).
pub fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_are_encoded() {
        assert_eq!(encode_component("feature/cart #2"), "feature%2Fcart%20%232");
        assert_eq!(encode_component("main"), "main");
        assert_eq!(encode_component("è"), "%C3%A8");
    }
}
