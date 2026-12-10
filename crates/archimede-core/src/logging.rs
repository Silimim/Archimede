//! Logging interno strutturato con `tracing`.
//!
//! Due destinazioni:
//! - **stderr**, leggibile durante lo sviluppo;
//! - **file giornalieri** in `<data>/logs/archimede.YYYY-MM-DD.log`, scritti in modo non
//!   bloccante e conservati per [`MAX_LOG_FILES`] giorni.
//!
//! Il livello si regola con la variabile d'ambiente [`FILTER_ENV_VAR`] (sintassi di
//! `tracing_subscriber::EnvFilter`, es. `ARCHIMEDE_LOG=debug`).
//!
//! Questi sono i log *di Archimede*; i log delle operazioni sui progetti (build, push…)
//! sono gestiti dal log store della Fase 3 (§8.5).

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::prelude::*;

use crate::{Error, Result};

/// Variabile d'ambiente con il filtro dei log.
pub const FILTER_ENV_VAR: &str = "ARCHIMEDE_LOG";

/// Filtro usato se [`FILTER_ENV_VAR`] non è impostata.
pub const DEFAULT_FILTER: &str = "info";

/// Numero massimo di file di log giornalieri conservati.
pub const MAX_LOG_FILES: usize = 14;

/// Mantiene attivo lo scrittore asincrono dei file di log: va tenuto in vita fino alla
/// chiusura dell'app, altrimenti le ultime righe potrebbero andare perse.
#[must_use = "se la guardia viene rilasciata i log su file si interrompono"]
#[derive(Debug)]
pub struct LogGuard {
    _file: WorkerGuard,
}

/// Inizializza il subscriber globale di `tracing`.
///
/// # Errors
///
/// [`Error::Io`] se la cartella dei log non è creabile, [`Error::Logging`] se il file
/// non è apribile o se un subscriber globale è già stato installato.
pub fn init(logs_dir: &Path) -> Result<LogGuard> {
    std::fs::create_dir_all(logs_dir).map_err(|e| Error::io(logs_dir, e))?;

    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("archimede")
        .filename_suffix("log")
        .max_log_files(MAX_LOG_FILES)
        .build(logs_dir)
        .map_err(|e| Error::Logging(e.to_string()))?;
    let (file_writer, guard) = tracing_appender::non_blocking(appender);

    let filter =
        EnvFilter::try_from_env(FILTER_ENV_VAR).unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));

    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(std::io::stderr))
        .with(
            fmt::layer()
                .with_ansi(false)
                .with_target(true)
                .with_writer(file_writer),
        )
        .try_init()
        .map_err(|e| Error::Logging(e.to_string()))?;

    Ok(LogGuard { _file: guard })
}
