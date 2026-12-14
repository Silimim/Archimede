//! Adapter Docker (§7.3–§7.4). Principio "API per leggere lo stato, CLI per agire":
//!
//! - **bollard** solo in lettura: ping e versione del daemon, cartella dei dati,
//!   presenza di un'immagine locale (nessun processo, nessuna modifica);
//! - **CLI** per le azioni: `docker buildx build --progress=plain …` e `docker push …`,
//!   sempre programma + array di argomenti (vedi [`DockerCli`]), lanciati dall'engine con
//!   il runner dei processi;
//! - credenziali dei registry: solo presenza, mai il valore ([`credentials`]).
//!
//! Moduli: [`reference`] (nomi delle immagini e strategia di tag), [`settings`]
//! (precedenza delle impostazioni e segreti), [`dag`] (ordine delle build).

pub mod credentials;
pub mod dag;
pub mod reference;
pub mod settings;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bollard::Docker;
use serde::Serialize;
use specta::Type;
use tokio_util::sync::CancellationToken;

use crate::process::{self, NullSink, ProcessSpec};

/// Tempo massimo delle letture dal daemon.
const DAEMON_TIMEOUT: Duration = Duration::from_secs(5);

/// CLI `docker` trovata nel `PATH`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerCli {
    /// Percorso dell'eseguibile.
    pub program: PathBuf,
}

impl DockerCli {
    /// Cerca `docker` nel `PATH`.
    pub fn detect() -> Option<Self> {
        let path_var = std::env::var_os("PATH").unwrap_or_default();
        let pathext = std::env::var_os("PATHEXT");
        crate::tools::find_executable("docker", &path_var, pathext.as_deref())
            .map(|program| Self { program })
    }

    /// Comando `docker` con l'ambiente non interattivo: niente suggerimenti della CLI,
    /// output di BuildKit in chiaro, niente colori.
    pub fn command<I, S>(&self, args: I, timeout: Duration) -> ProcessSpec
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        ProcessSpec::new(self.program.clone())
            .args(args)
            .env("DOCKER_CLI_HINTS", "false")
            .env("BUILDKIT_PROGRESS", "plain")
            .env("NO_COLOR", "1")
            .env_remove("BUILDX_NO_DEFAULT_ATTESTATIONS_WARN")
            .timeout(timeout)
    }

    /// Versione di buildx (`v0.38.1`), oppure il motivo per cui non è disponibile.
    ///
    /// # Errors
    ///
    /// buildx assente o non avviabile.
    pub async fn buildx_version(&self) -> Result<String, String> {
        let spec = self
            .command(["buildx", "version"], Duration::from_secs(20))
            .capture_stdout();
        let out = process::run(&spec, Arc::new(NullSink), &CancellationToken::new())
            .await
            .map_err(|e| format!("docker non avviabile: {e}"))?;
        if out.success() {
            let line = out.stdout.first().cloned().unwrap_or_default();
            Ok(line
                .split_whitespace()
                .nth(1)
                .map_or_else(|| line.trim().to_owned(), ToOwned::to_owned))
        } else {
            Err(out
                .tail
                .iter()
                .find(|l| !l.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| "docker buildx non disponibile".to_owned()))
        }
    }
}

/// Stato del daemon letto con bollard.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DaemonProbe {
    /// Il daemon risponde.
    pub reachable: bool,
    /// Versione del server (`29.1.2`).
    pub version: Option<String>,
    /// Versione dell'API.
    pub api_version: Option<String>,
    /// Sistema e architettura del daemon (`linux/amd64`).
    pub platform: Option<String>,
    /// Cartella dei dati del daemon (`/var/lib/docker`).
    pub root_dir: Option<String>,
    /// Motivo, se non risponde.
    pub error: Option<String>,
}

fn connect() -> Result<Docker, String> {
    Docker::connect_with_defaults()
        .map(|d| d.with_timeout(DAEMON_TIMEOUT))
        .map_err(|e| e.to_string())
}

/// Ping, versione e cartella dei dati del daemon (secondo `DOCKER_HOST` o il contesto
/// docker corrente).
pub async fn probe_daemon() -> DaemonProbe {
    let docker = match connect() {
        Ok(d) => d,
        Err(error) => {
            return DaemonProbe {
                error: Some(error),
                ..DaemonProbe::default()
            };
        }
    };
    if let Err(err) = docker.ping().await {
        return DaemonProbe {
            error: Some(err.to_string()),
            ..DaemonProbe::default()
        };
    }
    let mut probe = DaemonProbe {
        reachable: true,
        ..DaemonProbe::default()
    };
    if let Ok(version) = docker.version().await {
        probe.version = version.version;
        probe.api_version = version.api_version;
        probe.platform = match (version.os, version.arch) {
            (Some(os), Some(arch)) => Some(format!("{os}/{arch}")),
            _ => None,
        };
    }
    if let Ok(info) = docker.info().await {
        probe.root_dir = info.docker_root_dir;
    }
    probe
}

/// L'immagine esiste nel daemon locale.
///
/// # Errors
///
/// Il daemon non risponde o restituisce un errore diverso da "non trovata".
pub async fn image_exists(reference: &str) -> Result<bool, String> {
    let docker = connect()?;
    match docker
        .inspect_image(
            reference,
            None::<bollard::query_parameters::InspectImageOptions>,
        )
        .await
    {
        Ok(_) => Ok(true),
        Err(bollard::errors::Error::DockerResponseServerError {
            status_code: 404, ..
        }) => Ok(false),
        Err(err) => Err(err.to_string()),
    }
}

/// Spazio libero (byte) sul volume che ospita i dati di Docker: la cartella del daemon
/// se è locale (Linux), altrimenti quella dei dati di Docker Desktop (Windows), altrimenti
/// il volume di `fallback`.
pub fn docker_free_space(root_dir: Option<&str>, fallback: &Path) -> Option<(PathBuf, u64)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(root) = root_dir {
        candidates.push(PathBuf::from(root));
    }
    if cfg!(windows)
        && let Some(local) = std::env::var_os("LOCALAPPDATA")
    {
        candidates.push(PathBuf::from(local).join("Docker"));
        candidates.push(PathBuf::from(
            std::env::var_os("LOCALAPPDATA").unwrap_or_default(),
        ));
    }
    candidates.push(fallback.to_path_buf());
    candidates
        .into_iter()
        .filter(|p| p.exists())
        .find_map(|p| fs4::available_space(&p).ok().map(|free| (p, free)))
}

/// Stato di Docker per la barra superiore (§6.1, §6.4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DockerStatus {
    /// Percorso della CLI, se trovata.
    pub cli: Option<String>,
    /// Stato del daemon.
    pub daemon: DaemonProbe,
    /// Versione di buildx, se disponibile.
    pub buildx: Option<String>,
    /// Motivo per cui buildx non è disponibile.
    pub buildx_error: Option<String>,
}

/// Stato completo di Docker: CLI, daemon (bollard) e buildx.
pub async fn status() -> DockerStatus {
    let cli = DockerCli::detect();
    let daemon = probe_daemon().await;
    let (buildx, buildx_error) = match &cli {
        Some(cli) => match cli.buildx_version().await {
            Ok(v) => (Some(v), None),
            Err(e) => (None, Some(e)),
        },
        None => (None, Some("CLI docker non trovata".to_owned())),
    };
    DockerStatus {
        cli: cli.map(|c| c.program.display().to_string()),
        daemon,
        buildx,
        buildx_error,
    }
}
