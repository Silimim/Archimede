//! Discovery e raggruppamento dei repository (§5).
//!
//! - [`scan`]: visita delle radici, repository, target Docker, stato git;
//! - [`grouping`]: regole R1–R4 e override dell'utente → albero del workspace;
//! - [`workspace`]: stato in memoria, persistenza, watcher incrementale ed eventi.

pub mod config;
pub mod docker;
pub mod grouping;
pub mod watcher;
pub mod workspace;

pub use workspace::{EventSink, Workspace};
pub mod pathkey;
pub mod scan;

#[cfg(test)]
mod grouping_tests;
