//! Persistenza su SQLite (§3.1, §11.5).
//!
//! Il database contiene workspace, gruppi, override, storico operazioni e indice dei log.
//! Lo schema evolve con migrazioni incluse nel binario (vedi [`migrations`]), applicate
//! automaticamente all'apertura.

pub mod docker;
pub mod migrations;
pub mod workspace;

use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;

use crate::{Error, Result};

/// Tempo massimo di attesa su un database bloccato da un'altra connessione.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Connessione al database di Archimede, con lo schema già migrato.
#[derive(Debug)]
pub struct Database {
    conn: Connection,
}

impl Database {
    /// Apre (o crea) il database al percorso indicato e applica le migrazioni mancanti.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] se la cartella non è creabile, [`Error::Database`] se SQLite non
    /// apre il file, [`Error::Migration`] / [`Error::SchemaTooNew`] dalle migrazioni.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn)
    }

    /// Database in memoria, già migrato (utile per i test).
    ///
    /// # Errors
    ///
    /// Come [`Database::open`].
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let outcome = migrations::migrate(&mut conn, migrations::MIGRATIONS)?;
        if outcome.applied > 0 {
            tracing::info!(
                from = outcome.from,
                to = outcome.to,
                "schema del database migrato"
            );
        }
        Ok(Self { conn })
    }

    /// Versione corrente dello schema.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la lettura fallisce.
    pub fn schema_version(&self) -> Result<u32> {
        migrations::current_version(&self.conn)
    }

    /// Connessione sottostante.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Connessione sottostante (per le transazioni).
    pub fn connection_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_database_is_fully_migrated() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), migrations::latest_version());
    }

    #[test]
    fn file_database_is_created_and_survives_reopening() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("nested").join("archimede.db");

        {
            let db = Database::open(&path).unwrap();
            db.connection()
                .execute("INSERT INTO app_meta (key, value) VALUES ('k', 'v')", [])
                .unwrap();
        }
        assert!(path.is_file());

        let db = Database::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), migrations::latest_version());
        let value: String = db
            .connection()
            .query_row("SELECT value FROM app_meta WHERE key = 'k'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(value, "v");

        let mode: String = db
            .connection()
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
    }

    #[test]
    fn foreign_keys_are_enforced() {
        let db = Database::open_in_memory().unwrap();
        let on: i64 = db
            .connection()
            .pragma_query_value(None, "foreign_keys", |r| r.get(0))
            .unwrap();
        assert_eq!(on, 1);
    }
}
