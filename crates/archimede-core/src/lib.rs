//! # archimede-core
//!
//! Il cuore di Archimede: dominio, persistenza, motore delle operazioni e adapter verso
//! git, Docker, GitHub e Antigravity. Questo crate **non dipende da Tauri** (vedi
//! `docs/ARCHIMEDE.md` §11): è testabile con `cargo test` e riutilizzabile da altre shell
//! (una futura CLI, un runtime diverso).
//!
//! Stato attuale (Fase 0): percorsi config/dati, logging con `tracing`, SQLite con
//! migrazioni incluse nel binario. Gli altri moduli sono scheletri che verranno riempiti
//! nelle fasi successive della roadmap (§16).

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
