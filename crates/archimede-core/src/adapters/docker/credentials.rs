//! Presenza delle credenziali dei registry (§7.4, §13).
//!
//! Archimede non legge né salva le credenziali Docker: verifica solo che **esistano** per
//! il registry di destinazione, guardando le chiavi del docker config
//! (`$DOCKER_CONFIG/config.json` o `~/.docker/config.json`):
//!
//! - `credHelpers.<host>`: un credential helper dedicato al registry;
//! - `auths.<host>`: credenziali salvate da `docker login` (il valore non viene nemmeno
//!   deserializzato: si leggono solo le chiavi);
//! - `credsStore`: il credential store generale; si interroga con
//!   `docker-credential-<store> list`, che restituisce solo indirizzi e nomi utente
//!   (nessun segreto).
//!
//! I registry sulla macchina locale (`localhost`, `127.0.0.1`) non richiedono
//! credenziali.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde::de::IgnoredAny;

use super::reference::is_loopback_host;
use crate::process::{self, NullSink, ProcessSpec};

/// Esito del controllo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialStatus {
    /// Credenziali presenti (con la fonte, es. `credential store «desktop»`).
    Present(String),
    /// Non servono (registry locale senza credenziali).
    NotRequired,
    /// Nessuna credenziale per il registry.
    Missing,
    /// Non verificabile (motivo): non blocca, ma è segnalato.
    Unknown(String),
}

/// Le sole chiavi del docker config che servono (i valori di `auths` sono ignorati).
#[derive(Debug, Default, Deserialize)]
struct DockerConfigKeys {
    #[serde(default)]
    auths: BTreeMap<String, IgnoredAny>,
    #[serde(default, rename = "credsStore")]
    creds_store: Option<String>,
    #[serde(default, rename = "credHelpers")]
    cred_helpers: BTreeMap<String, String>,
}

/// Cartella del docker config dell'utente.
pub fn docker_config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("DOCKER_CONFIG").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    directories::BaseDirs::new().map(|b| b.home_dir().join(".docker"))
}

/// Chiave di `auths`/`credHelpers` normalizzata: host senza schema né percorso, con
/// Docker Hub ricondotto a `docker.io`.
fn normalize_key(key: &str) -> String {
    let key = key.trim().to_ascii_lowercase();
    let key = key
        .strip_prefix("https://")
        .or_else(|| key.strip_prefix("http://"))
        .unwrap_or(&key);
    let host = key.split('/').next().unwrap_or(key);
    match host {
        "index.docker.io" | "registry-1.docker.io" | "registry.hub.docker.com" => {
            "docker.io".to_owned()
        }
        other => other.to_owned(),
    }
}

/// Esito del solo docker config (senza interrogare il credential store).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ConfigLookup {
    Found(String),
    AskStore(String),
    NotFound,
}

fn lookup_config(text: &str, host: &str) -> Result<ConfigLookup, String> {
    let keys: DockerConfigKeys =
        serde_json::from_str(text).map_err(|e| format!("config.json non valido: {e}"))?;
    let host = normalize_key(host);
    if let Some((_, helper)) = keys
        .cred_helpers
        .iter()
        .find(|(k, _)| normalize_key(k) == host)
    {
        return Ok(ConfigLookup::Found(format!("credential helper «{helper}»")));
    }
    let in_auths = keys.auths.keys().any(|k| normalize_key(k) == host);
    match keys.creds_store.filter(|s| !s.trim().is_empty()) {
        // Con un credential store `auths` contiene solo dei segnaposto: la verifica vera
        // è nel credential store.
        Some(store) => Ok(ConfigLookup::AskStore(store)),
        None if in_auths => Ok(ConfigLookup::Found("docker config (auths)".to_owned())),
        None => Ok(ConfigLookup::NotFound),
    }
}

/// Registry presenti in un credential store, dall'output di `list` (JSON indirizzo →
/// utente: si tengono solo gli indirizzi).
fn store_hosts(output: &str) -> Result<Vec<String>, String> {
    let map: BTreeMap<String, IgnoredAny> = serde_json::from_str(output.trim())
        .map_err(|e| format!("risposta del credential store non valida: {e}"))?;
    Ok(map.keys().map(|k| normalize_key(k)).collect())
}

/// Verifica le credenziali per `host` (es. `ghcr.io`, `localhost:5000`).
pub async fn check(host: &str) -> CredentialStatus {
    let Some(dir) = docker_config_dir() else {
        return fallback(
            host,
            CredentialStatus::Unknown("cartella home non trovata".into()),
        );
    };
    check_in(host, &dir).await
}

/// Come [`check`], con il docker config in `dir`.
pub async fn check_in(host: &str, dir: &Path) -> CredentialStatus {
    let path = dir.join("config.json");
    let read_path = path.clone();
    let read = tokio::task::spawn_blocking(move || std::fs::read_to_string(read_path))
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
    let text = match read {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return fallback(host, CredentialStatus::Missing);
        }
        Err(err) => {
            return fallback(
                host,
                CredentialStatus::Unknown(format!("{} non leggibile: {err}", path.display())),
            );
        }
    };
    let lookup = lookup_config(&text, host);
    drop(text);
    match lookup {
        Ok(ConfigLookup::Found(source)) => CredentialStatus::Present(source),
        Ok(ConfigLookup::NotFound) => fallback(host, CredentialStatus::Missing),
        Ok(ConfigLookup::AskStore(store)) => {
            let status = ask_store(&store, host).await;
            fallback(host, status)
        }
        Err(message) => fallback(host, CredentialStatus::Unknown(message)),
    }
}

fn fallback(host: &str, status: CredentialStatus) -> CredentialStatus {
    match status {
        CredentialStatus::Missing | CredentialStatus::Unknown(_) if is_loopback_host(host) => {
            CredentialStatus::NotRequired
        }
        other => other,
    }
}

async fn ask_store(store: &str, host: &str) -> CredentialStatus {
    if !store
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return CredentialStatus::Unknown(format!("nome del credential store non valido: {store}"));
    }
    let program = format!("docker-credential-{store}");
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let pathext = std::env::var_os("PATHEXT");
    let Some(exe) = crate::tools::find_executable(&program, &path_var, pathext.as_deref()) else {
        return CredentialStatus::Unknown(format!("{program} non trovato nel PATH"));
    };
    let spec = ProcessSpec::new(exe)
        .arg("list")
        .timeout(Duration::from_secs(15))
        .capture_stdout();
    let cancel = tokio_util::sync::CancellationToken::new();
    match process::run(&spec, std::sync::Arc::new(NullSink), &cancel).await {
        Ok(out) if out.success() => match store_hosts(&out.stdout.join("\n")) {
            Ok(hosts) if hosts.contains(&normalize_key(host)) => {
                CredentialStatus::Present(format!("credential store «{store}»"))
            }
            Ok(_) => CredentialStatus::Missing,
            Err(message) => CredentialStatus::Unknown(message),
        },
        Ok(out) => CredentialStatus::Unknown(format!(
            "{program} list non riuscito (exit {:?})",
            out.exit_code()
        )),
        Err(err) => CredentialStatus::Unknown(format!("{program}: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_normalized() {
        assert_eq!(normalize_key("https://index.docker.io/v1/"), "docker.io");
        assert_eq!(normalize_key("GHCR.io"), "ghcr.io");
        assert_eq!(normalize_key("http://localhost:5000/v2/"), "localhost:5000");
    }

    #[test]
    fn config_lookup_reads_only_keys() {
        // Il valore di `auth` non viene mai deserializzato (IgnoredAny).
        let fake = format!("{}{}", "dXNlcjpw", "YXNz");
        let text = format!(
            r#"{{"auths":{{"ghcr.io":{{"auth":"{fake}"}}}},"credHelpers":{{"123.dkr.ecr.eu-west-1.amazonaws.com":"ecr-login"}}}}"#
        );
        assert_eq!(
            lookup_config(&text, "ghcr.io").unwrap(),
            ConfigLookup::Found("docker config (auths)".into())
        );
        assert_eq!(
            lookup_config(&text, "123.dkr.ecr.eu-west-1.amazonaws.com").unwrap(),
            ConfigLookup::Found("credential helper «ecr-login»".into())
        );
        assert_eq!(
            lookup_config(&text, "quay.io").unwrap(),
            ConfigLookup::NotFound
        );
        let with_store = r#"{"auths":{"https://index.docker.io/v1/":{}},"credsStore":"desktop"}"#;
        assert_eq!(
            lookup_config(with_store, "docker.io").unwrap(),
            ConfigLookup::AskStore("desktop".into())
        );
        assert!(lookup_config("{", "x").is_err());
    }

    #[test]
    fn store_list_output_keeps_only_hosts() {
        let hosts =
            store_hosts(r#"{"https://index.docker.io/v1/":"utente","ghcr.io":"altro"}"#).unwrap();
        assert_eq!(
            hosts,
            ["ghcr.io", "docker.io"],
            "ordine delle chiavi originali"
        );
    }

    #[tokio::test]
    async fn missing_config_and_local_registries() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            check_in("ghcr.io", tmp.path()).await,
            CredentialStatus::Missing
        );
        assert_eq!(
            check_in("localhost:5000", tmp.path()).await,
            CredentialStatus::NotRequired
        );
        std::fs::write(
            tmp.path().join("config.json"),
            r#"{"auths":{"ghcr.io":{}}}"#,
        )
        .unwrap();
        assert!(matches!(
            check_in("ghcr.io", tmp.path()).await,
            CredentialStatus::Present(_)
        ));
        std::fs::write(
            tmp.path().join("config.json"),
            r#"{"credsStore":"inesistente-xyz"}"#,
        )
        .unwrap();
        assert!(matches!(
            check_in("ghcr.io", tmp.path()).await,
            CredentialStatus::Unknown(_)
        ));
    }
}
