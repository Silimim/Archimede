//! Migrazioni dello schema SQLite, incluse nel binario.
//!
//! Ogni migrazione è un file `sql/NNNN_nome.sql` registrato in [`MIGRATIONS`] con una
//! versione crescente e contigua (1, 2, 3…). Le migrazioni applicate sono registrate nella
//! tabella `schema_migrations`; ognuna gira in una transazione propria, quindi un errore
//! lascia il database all'ultima versione completata.
//!
//! Regole:
//! - una migrazione pubblicata **non si modifica mai**: si aggiunge una nuova migrazione;
//! - un database con versione maggiore di quella supportata non viene toccato
//!   ([`Error::SchemaTooNew`]).

use rusqlite::{Connection, params};

use crate::{Error, Result};

/// Una migrazione dello schema.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    /// Versione raggiunta applicando la migrazione (da 1, contigua).
    pub version: u32,
    /// Nome breve, registrato nel database.
    pub name: &'static str,
    /// Script SQL (può contenere più istruzioni).
    pub sql: &'static str,
}

/// Elenco ordinato delle migrazioni dell'applicazione.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("sql/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "workspace",
        sql: include_str!("sql/0002_workspace.sql"),
    },
    Migration {
        version: 3,
        name: "jobs",
        sql: include_str!("sql/0003_jobs.sql"),
    },
    Migration {
        version: 4,
        name: "docker",
        sql: include_str!("sql/0004_docker.sql"),
    },
    Migration {
        version: 5,
        name: "ai",
        sql: include_str!("sql/0005_ai.sql"),
    },
    Migration {
        version: 6,
        name: "github",
        sql: include_str!("sql/0006_github.sql"),
    },
];

/// Esito di [`migrate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MigrationOutcome {
    /// Versione prima della migrazione.
    pub from: u32,
    /// Versione dopo la migrazione.
    pub to: u32,
    /// Numero di migrazioni applicate.
    pub applied: usize,
}

/// Versione più recente definita in [`MIGRATIONS`].
pub fn latest_version() -> u32 {
    latest_of(MIGRATIONS)
}

fn latest_of(migrations: &[Migration]) -> u32 {
    migrations.last().map_or(0, |m| m.version)
}

const BOOTSTRAP_SQL: &str = "
    CREATE TABLE IF NOT EXISTS schema_migrations (
        version    INTEGER PRIMARY KEY NOT NULL,
        name       TEXT NOT NULL,
        applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
    ) STRICT;
";

/// Versione corrente dello schema (0 per un database vuoto).
///
/// # Errors
///
/// [`Error::Database`] se la lettura fallisce.
pub fn current_version(conn: &Connection) -> Result<u32> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master \
         WHERE type = 'table' AND name = 'schema_migrations')",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        return Ok(0);
    }
    let version: Option<u32> =
        conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })?;
    Ok(version.unwrap_or(0))
}

/// Applica a `conn` le migrazioni di `migrations` non ancora applicate.
///
/// # Errors
///
/// [`Error::SchemaTooNew`] se il database è più recente dell'elenco,
/// [`Error::Migration`] se una migrazione fallisce (quella migrazione viene annullata),
/// [`Error::Database`] per gli altri errori SQLite.
pub fn migrate(conn: &mut Connection, migrations: &[Migration]) -> Result<MigrationOutcome> {
    debug_assert!(is_well_formed(migrations), "elenco migrazioni non valido");

    conn.execute_batch(BOOTSTRAP_SQL)?;
    let from = current_version(conn)?;
    let supported = latest_of(migrations);
    if from > supported {
        return Err(Error::SchemaTooNew {
            found: from,
            supported,
        });
    }

    let mut applied = 0;
    for migration in migrations.iter().filter(|m| m.version > from) {
        apply(conn, migration).map_err(|source| Error::Migration {
            version: migration.version,
            name: migration.name,
            source,
        })?;
        tracing::debug!(
            version = migration.version,
            name = migration.name,
            "migrazione applicata"
        );
        applied += 1;
    }

    Ok(MigrationOutcome {
        from,
        to: current_version(conn)?,
        applied,
    })
}

fn apply(conn: &mut Connection, migration: &Migration) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute_batch(migration.sql)?;
    tx.execute(
        "INSERT INTO schema_migrations (version, name) VALUES (?1, ?2)",
        params![migration.version, migration.name],
    )?;
    tx.commit()
}

/// Le versioni partono da 1, sono contigue e i nomi sono unici e non vuoti.
fn is_well_formed(migrations: &[Migration]) -> bool {
    let contiguous = migrations
        .iter()
        .zip(1u32..)
        .all(|(m, expected)| m.version == expected);
    let names_ok = migrations.iter().enumerate().all(|(i, m)| {
        !m.name.trim().is_empty() && migrations[..i].iter().all(|other| other.name != m.name)
    });
    contiguous && names_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [name],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn app_migrations_are_well_formed() {
        assert!(!MIGRATIONS.is_empty());
        assert!(is_well_formed(MIGRATIONS));
    }

    #[test]
    fn well_formedness_rejects_gaps_and_duplicates() {
        let gap = [
            Migration {
                version: 1,
                name: "a",
                sql: "",
            },
            Migration {
                version: 3,
                name: "b",
                sql: "",
            },
        ];
        let dup = [
            Migration {
                version: 1,
                name: "a",
                sql: "",
            },
            Migration {
                version: 2,
                name: "a",
                sql: "",
            },
        ];
        let zero = [Migration {
            version: 0,
            name: "a",
            sql: "",
        }];
        assert!(!is_well_formed(&gap));
        assert!(!is_well_formed(&dup));
        assert!(!is_well_formed(&zero));
    }

    #[test]
    fn fresh_database_reaches_latest_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        assert_eq!(current_version(&conn).unwrap(), 0);

        let outcome = migrate(&mut conn, MIGRATIONS).unwrap();
        assert_eq!(outcome.from, 0);
        assert_eq!(outcome.to, latest_version());
        assert_eq!(outcome.applied, MIGRATIONS.len());
        for table in [
            "app_meta",
            "workspace_roots",
            "groups",
            "manual_projects",
            "project_overrides",
            "service_overrides",
            "exclusions",
            "scan_cache",
            "jobs",
            "job_steps",
            "open_errors",
        ] {
            assert!(table_exists(&conn, table), "tabella {table} mancante");
        }

        let recorded: Vec<(u32, String)> = conn
            .prepare("SELECT version, name FROM schema_migrations ORDER BY version")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let expected: Vec<(u32, String)> = MIGRATIONS
            .iter()
            .map(|m| (m.version, m.name.to_owned()))
            .collect();
        assert_eq!(recorded, expected);
    }

    #[test]
    fn migrating_twice_is_a_no_op() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn, MIGRATIONS).unwrap();
        let second = migrate(&mut conn, MIGRATIONS).unwrap();
        assert_eq!(second.applied, 0);
        assert_eq!(second.from, second.to);
    }

    #[test]
    fn new_migrations_are_applied_incrementally() {
        let v1 = [Migration {
            version: 1,
            name: "one",
            sql: "CREATE TABLE a (x INTEGER);",
        }];
        let v2 = [
            v1[0],
            Migration {
                version: 2,
                name: "two",
                sql: "CREATE TABLE b (y INTEGER);",
            },
        ];
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn, &v1).unwrap();
        let outcome = migrate(&mut conn, &v2).unwrap();
        assert_eq!(
            outcome,
            MigrationOutcome {
                from: 1,
                to: 2,
                applied: 1
            }
        );
        assert!(table_exists(&conn, "a") && table_exists(&conn, "b"));
    }

    #[test]
    fn failing_migration_is_rolled_back() {
        let migrations = [
            Migration {
                version: 1,
                name: "ok",
                sql: "CREATE TABLE a (x INTEGER);",
            },
            Migration {
                version: 2,
                name: "broken",
                sql: "CREATE TABLE b (y INTEGER); THIS IS NOT SQL;",
            },
        ];
        let mut conn = Connection::open_in_memory().unwrap();
        let err = migrate(&mut conn, &migrations).unwrap_err();
        assert!(
            matches!(
                err,
                Error::Migration {
                    version: 2,
                    name: "broken",
                    ..
                }
            ),
            "errore inatteso: {err:?}"
        );
        assert_eq!(current_version(&conn).unwrap(), 1);
        assert!(table_exists(&conn, "a"));
        assert!(
            !table_exists(&conn, "b"),
            "la migrazione fallita non va applicata a metà"
        );
    }

    #[test]
    fn newer_schema_is_refused() {
        let v2 = [
            Migration {
                version: 1,
                name: "one",
                sql: "",
            },
            Migration {
                version: 2,
                name: "two",
                sql: "",
            },
        ];
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn, &v2).unwrap();
        let err = migrate(&mut conn, &v2[..1]).unwrap_err();
        assert!(
            matches!(
                err,
                Error::SchemaTooNew {
                    found: 2,
                    supported: 1
                }
            ),
            "errore inatteso: {err:?}"
        );
    }
}
