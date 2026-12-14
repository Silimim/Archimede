//! # archimede-core
//!
//! Il cuore di Archimede: dominio, persistenza, motore delle operazioni e adapter verso
//! git, Docker, GitHub e Antigravity. Questo crate **non dipende da Tauri** (vedi
//! `docs/ARCHIMEDE.md` §11): è testabile con `cargo test` e riutilizzabile da altre shell
//! (una futura CLI, un runtime diverso).
//!
//! Stato attuale (Fase 3): percorsi, logging, SQLite con migrazioni, discovery e
//! workspace, adapter in lettura (gix, GitHub), Operation Engine con journal, tassonomia
//! degli errori, log dei job e runner dei processi. Docker e AI arrivano nelle Fasi 4–5.

// `errors::OpError` porta con sé la diagnosi completa (comando, exit code, file, dettagli)
// e viaggia solo sui percorsi d'errore: inscatolarlo ovunque non porterebbe vantaggi.
#![allow(clippy::result_large_err)]

pub mod adapters;
pub mod discovery;
pub mod engine;
pub mod errors;
pub mod logging;
pub mod logs;
pub mod model;
pub mod paths;
pub mod process;
pub mod store;
pub mod tools;

mod error;

pub use error::{Error, Result};
pub use paths::AppPaths;
pub use store::Database;

/// Versione di `archimede-core` (allineata alla versione del workspace).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
