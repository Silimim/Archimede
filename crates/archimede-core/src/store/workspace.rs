//! Persistenza del workspace: radici, gruppi, progetti manuali, override e cache della
//! scansione (migrazione `0002_workspace`).

use rusqlite::{OptionalExtension, params};

use super::Database;
use crate::discovery::scan::RootScan;
use crate::model::{
    Exclusion, GroupRecord, ManualProjectRecord, OverrideSet, ProjectOverride, ScanOptions,
    ServiceOverride, WorkspaceRoot,
};
use crate::{Error, Result};

/// Versione del formato JSON della cache della scansione: una cache con un formato
/// diverso viene ignorata (e rigenerata dalla scansione successiva).
pub const SCAN_CACHE_FORMAT: i64 = 1;

/// Scansione letta dalla cache.
#[derive(Debug, Clone)]
pub struct CachedScan {
    /// Scansione.
    pub scan: RootScan,
    /// Fine della scansione (ms dall'epoca Unix).
    pub scanned_at_ms: f64,
    /// Durata della scansione (ms).
    pub duration_ms: f64,
}

fn to_u32(value: i64) -> Result<u32> {
    u32::try_from(value)
        .map_err(|_| Error::invalid("INTERNAL_DB", format!("id fuori intervallo: {value}")))
}

impl Database {
    // --- Radici -----------------------------------------------------------------------

    /// Radici del workspace, in ordine di inserimento.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la lettura fallisce.
    pub fn list_roots(&self) -> Result<Vec<WorkspaceRoot>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, path, max_depth, exclude_patterns, nested_repos FROM workspace_roots ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, bool>(4)?,
            ))
        })?;
        let mut roots = Vec::new();
        for row in rows {
            let (id, path, max_depth, patterns, nested) = row?;
            roots.push(WorkspaceRoot {
                id: to_u32(id)?,
                path,
                options: ScanOptions {
                    max_depth: to_u32(max_depth)?,
                    exclude_patterns: serde_json::from_str(&patterns)?,
                    nested_repos: nested,
                },
            });
        }
        Ok(roots)
    }

    /// Aggiunge una radice.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] (`WORKSPACE_ROOT_DUPLICATE`) se la radice esiste già,
    /// [`Error::Database`] per gli altri errori.
    pub fn insert_root(
        &self,
        path: &str,
        path_key: &str,
        options: &ScanOptions,
    ) -> Result<WorkspaceRoot> {
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM workspace_roots WHERE path_key = ?1)",
            [path_key],
            |r| r.get(0),
        )?;
        if exists {
            return Err(Error::invalid(
                "WORKSPACE_ROOT_DUPLICATE",
                format!("la cartella {path} è già una radice del workspace"),
            ));
        }
        self.conn.execute(
            "INSERT INTO workspace_roots (path, path_key, max_depth, exclude_patterns, nested_repos) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                path,
                path_key,
                options.max_depth,
                serde_json::to_string(&options.exclude_patterns)?,
                options.nested_repos
            ],
        )?;
        Ok(WorkspaceRoot {
            id: to_u32(self.conn.last_insert_rowid())?,
            path: path.to_owned(),
            options: options.clone(),
        })
    }

    /// Aggiorna le opzioni di scansione di una radice.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] se la radice non esiste.
    pub fn update_root_options(&self, id: u32, options: &ScanOptions) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE workspace_roots SET max_depth = ?2, exclude_patterns = ?3, nested_repos = ?4 WHERE id = ?1",
            params![
                id,
                options.max_depth,
                serde_json::to_string(&options.exclude_patterns)?,
                options.nested_repos
            ],
        )?;
        if changed == 0 {
            return Err(root_not_found(id));
        }
        Ok(())
    }

    /// Rimuove una radice (e la sua cache). Gli override restano: se i suoi repository
    /// spariscono dall'albero diventano orfani, non vengono cancellati.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] se la radice non esiste.
    pub fn delete_root(&self, id: u32) -> Result<()> {
        if self
            .conn
            .execute("DELETE FROM workspace_roots WHERE id = ?1", [id])?
            == 0
        {
            return Err(root_not_found(id));
        }
        Ok(())
    }

    // --- Override ---------------------------------------------------------------------

    /// Tutti gli override salvati.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la lettura fallisce.
    pub fn load_overrides(&self) -> Result<OverrideSet> {
        let mut set = OverrideSet::default();

        let mut stmt = self
            .conn
            .prepare("SELECT id, name, color, sort_order FROM groups ORDER BY sort_order, id")?;
        for row in stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })? {
            let (id, name, color, sort_order) = row?;
            set.groups.push(GroupRecord {
                id: to_u32(id)?,
                name,
                color,
                sort_order,
            });
        }

        let mut stmt = self
            .conn
            .prepare("SELECT id, name FROM manual_projects ORDER BY id")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get(1)?)))? {
            let (id, name) = row?;
            set.manual_projects.push(ManualProjectRecord {
                id: to_u32(id)?,
                name,
            });
        }

        let mut stmt = self.conn.prepare(
            "SELECT project_key, name, color, icon, group_id, merged_into FROM project_overrides ORDER BY project_key",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get(5)?,
            ))
        })? {
            let (project_key, name, color, icon, group_id, merged_into) = row?;
            set.projects.push(ProjectOverride {
                project_key,
                name,
                color,
                icon,
                group_id: group_id.map(to_u32).transpose()?,
                merged_into,
            });
        }

        let mut stmt = self.conn.prepare(
            "SELECT repo_key, project_key, name FROM service_overrides ORDER BY repo_key",
        )?;
        for row in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
            let (repo_key, project_key, name) = row?;
            set.services.push(ServiceOverride {
                repo_key,
                project_key,
                name,
            });
        }

        let mut stmt = self
            .conn
            .prepare("SELECT path_key, path FROM exclusions ORDER BY path_key")?;
        for row in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (path_key, path) = row?;
            set.exclusions.push(Exclusion { path_key, path });
        }
        Ok(set)
    }

    /// Override di un progetto (vuoto se non ce n'è).
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la lettura fallisce.
    pub fn project_override(&self, project_key: &str) -> Result<ProjectOverride> {
        let found = self
            .conn
            .query_row(
                "SELECT name, color, icon, group_id, merged_into FROM project_overrides WHERE project_key = ?1",
                [project_key],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get::<_, Option<i64>>(3)?,
                        r.get(4)?,
                    ))
                },
            )
            .optional()?;
        Ok(match found {
            Some((name, color, icon, group_id, merged_into)) => ProjectOverride {
                project_key: project_key.to_owned(),
                name,
                color,
                icon,
                group_id: group_id.map(to_u32).transpose()?,
                merged_into,
            },
            None => ProjectOverride {
                project_key: project_key.to_owned(),
                ..ProjectOverride::default()
            },
        })
    }

    /// Salva l'override di un progetto (un override vuoto viene rimosso).
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la scrittura fallisce.
    pub fn save_project_override(&self, o: &ProjectOverride) -> Result<()> {
        if o.is_empty() {
            return self.delete_project_override(&o.project_key);
        }
        self.conn.execute(
            "INSERT INTO project_overrides (project_key, name, color, icon, group_id, merged_into) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT (project_key) DO UPDATE SET name = ?2, color = ?3, icon = ?4, group_id = ?5, \
             merged_into = ?6, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
            params![o.project_key, o.name, o.color, o.icon, o.group_id, o.merged_into],
        )?;
        Ok(())
    }

    /// Rimuove l'override di un progetto.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la scrittura fallisce.
    pub fn delete_project_override(&self, project_key: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM project_overrides WHERE project_key = ?1",
            [project_key],
        )?;
        Ok(())
    }

    /// Override di un servizio (vuoto se non ce n'è).
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la lettura fallisce.
    pub fn service_override(&self, repo_key: &str) -> Result<ServiceOverride> {
        let found = self
            .conn
            .query_row(
                "SELECT project_key, name FROM service_overrides WHERE repo_key = ?1",
                [repo_key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (project_key, name) = found.unwrap_or_default();
        Ok(ServiceOverride {
            repo_key: repo_key.to_owned(),
            project_key,
            name,
        })
    }

    /// Salva l'override di un servizio (un override vuoto viene rimosso).
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la scrittura fallisce.
    pub fn save_service_override(&self, o: &ServiceOverride) -> Result<()> {
        if o.is_empty() {
            return self.delete_service_override(&o.repo_key);
        }
        self.conn.execute(
            "INSERT INTO service_overrides (repo_key, project_key, name) VALUES (?1, ?2, ?3) \
             ON CONFLICT (repo_key) DO UPDATE SET project_key = ?2, name = ?3, \
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
            params![o.repo_key, o.project_key, o.name],
        )?;
        Ok(())
    }

    /// Rimuove l'override di un servizio.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la scrittura fallisce.
    pub fn delete_service_override(&self, repo_key: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM service_overrides WHERE repo_key = ?1",
            [repo_key],
        )?;
        Ok(())
    }

    /// Aggiunge un'esclusione (idempotente).
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la scrittura fallisce.
    pub fn insert_exclusion(&self, path_key: &str, path: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO exclusions (path_key, path) VALUES (?1, ?2) ON CONFLICT (path_key) DO NOTHING",
            params![path_key, path],
        )?;
        Ok(())
    }

    /// Rimuove un'esclusione. Restituisce `false` se non esisteva.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la scrittura fallisce.
    pub fn delete_exclusion(&self, path_key: &str) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM exclusions WHERE path_key = ?1", [path_key])?
            > 0)
    }

    /// Crea un progetto manuale e ne restituisce l'id.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la scrittura fallisce.
    pub fn insert_manual_project(&self, name: &str) -> Result<u32> {
        self.conn
            .execute("INSERT INTO manual_projects (name) VALUES (?1)", [name])?;
        to_u32(self.conn.last_insert_rowid())
    }

    /// Elimina un progetto manuale con i suoi override e gli spostamenti verso di esso
    /// (azione esplicita dell'utente: i servizi tornano ai progetti automatici).
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] se il progetto non esiste.
    pub fn delete_manual_project(&self, id: u32, project_key: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        if tx.execute("DELETE FROM manual_projects WHERE id = ?1", [id])? == 0 {
            return Err(Error::not_found(
                "NODE_NOT_FOUND",
                format!("progetto {project_key} non trovato"),
            ));
        }
        tx.execute(
            "DELETE FROM project_overrides WHERE project_key = ?1",
            [project_key],
        )?;
        tx.execute(
            "UPDATE project_overrides SET merged_into = NULL WHERE merged_into = ?1",
            [project_key],
        )?;
        tx.execute(
            "UPDATE service_overrides SET project_key = NULL WHERE project_key = ?1",
            [project_key],
        )?;
        tx.execute(
            "DELETE FROM project_overrides WHERE name IS NULL AND color IS NULL AND icon IS NULL \
             AND group_id IS NULL AND merged_into IS NULL",
            [],
        )?;
        tx.execute(
            "DELETE FROM service_overrides WHERE project_key IS NULL AND name IS NULL",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Crea un gruppo e ne restituisce l'id.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la scrittura fallisce.
    pub fn insert_group(&self, name: &str, color: Option<&str>) -> Result<u32> {
        self.conn.execute(
            "INSERT INTO groups (name, color, sort_order) \
             VALUES (?1, ?2, (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM groups))",
            params![name, color],
        )?;
        to_u32(self.conn.last_insert_rowid())
    }

    /// Modifica un gruppo.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] se il gruppo non esiste.
    pub fn update_group(&self, id: u32, name: &str, color: Option<&str>, order: i32) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE groups SET name = ?2, color = ?3, sort_order = ?4 WHERE id = ?1",
            params![id, name, color, order],
        )?;
        if changed == 0 {
            return Err(group_not_found(id));
        }
        Ok(())
    }

    /// Elimina un gruppo: i progetti restano, senza gruppo.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] se il gruppo non esiste.
    pub fn delete_group(&self, id: u32) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        if tx.execute("DELETE FROM groups WHERE id = ?1", [id])? == 0 {
            return Err(group_not_found(id));
        }
        tx.execute(
            "DELETE FROM project_overrides WHERE name IS NULL AND color IS NULL AND icon IS NULL \
             AND group_id IS NULL AND merged_into IS NULL",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    // --- Cache della scansione -------------------------------------------------------

    /// Salva la scansione di una radice.
    ///
    /// # Errors
    ///
    /// [`Error::Serialization`] o [`Error::Database`].
    pub fn save_scan(&self, scan: &RootScan, scanned_at_ms: f64, duration_ms: f64) -> Result<()> {
        let data = serde_json::to_string(scan)?;
        self.conn.execute(
            "INSERT INTO scan_cache (root_id, format, scanned_at_ms, scan_duration_ms, data) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (root_id) DO UPDATE SET format = ?2, scanned_at_ms = ?3, scan_duration_ms = ?4, data = ?5",
            params![scan.root_id, SCAN_CACHE_FORMAT, scanned_at_ms, duration_ms, data],
        )?;
        Ok(())
    }

    /// Scansioni in cache. Le voci illeggibili o di un altro formato sono ignorate.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] se la lettura fallisce.
    pub fn load_scans(&self) -> Result<Vec<CachedScan>> {
        let mut stmt = self.conn.prepare(
            "SELECT root_id, scanned_at_ms, scan_duration_ms, data FROM scan_cache WHERE format = ?1",
        )?;
        let rows = stmt.query_map([SCAN_CACHE_FORMAT], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (root_id, scanned_at_ms, duration_ms, data) = row?;
            match serde_json::from_str::<RootScan>(&data) {
                Ok(scan) if i64::from(scan.root_id) == root_id => out.push(CachedScan {
                    scan,
                    scanned_at_ms,
                    duration_ms,
                }),
                Ok(_) => tracing::warn!(root_id, "cache della scansione incoerente, ignorata"),
                Err(err) => {
                    tracing::warn!(root_id, %err, "cache della scansione illeggibile, ignorata")
                }
            }
        }
        Ok(out)
    }
}

fn root_not_found(id: u32) -> Error {
    Error::not_found(
        "WORKSPACE_ROOT_NOT_FOUND",
        format!("radice {id} non trovata"),
    )
}

fn group_not_found(id: u32) -> Error {
    Error::not_found("NODE_NOT_FOUND", format!("gruppo {id} non trovato"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> ScanOptions {
        ScanOptions {
            max_depth: 3,
            exclude_patterns: vec!["old-*".into()],
            nested_repos: true,
        }
    }

    #[test]
    fn roots_round_trip() {
        let db = Database::open_in_memory().unwrap();
        let root = db
            .insert_root("C:\\Projects", "c:/projects", &options())
            .unwrap();
        assert_eq!(db.list_roots().unwrap(), vec![root.clone()]);
        let err = db
            .insert_root("c:\\projects\\", "c:/projects", &options())
            .unwrap_err();
        assert_eq!(err.code(), "WORKSPACE_ROOT_DUPLICATE");

        let updated = ScanOptions::default();
        db.update_root_options(root.id, &updated).unwrap();
        assert_eq!(db.list_roots().unwrap()[0].options, updated);
        db.delete_root(root.id).unwrap();
        assert!(db.list_roots().unwrap().is_empty());
        assert_eq!(
            db.delete_root(root.id).unwrap_err().code(),
            "WORKSPACE_ROOT_NOT_FOUND"
        );
    }

    #[test]
    fn overrides_round_trip_and_empty_ones_are_removed() {
        let db = Database::open_in_memory().unwrap();
        let group = db.insert_group("Clienti", Some("#112233")).unwrap();
        let manual = db.insert_manual_project("Code").unwrap();
        let mut po = db.project_override("c:/p/shop").unwrap();
        assert!(po.is_empty());
        po.name = Some("Negozio".into());
        po.group_id = Some(group);
        db.save_project_override(&po).unwrap();
        db.save_service_override(&ServiceOverride {
            repo_key: "c:/p/shop/api".into(),
            project_key: Some(format!("manual:{manual}")),
            name: None,
        })
        .unwrap();
        db.insert_exclusion("c:/p/old", "C:\\p\\old").unwrap();
        db.insert_exclusion("c:/p/old", "C:\\p\\old").unwrap();

        let set = db.load_overrides().unwrap();
        assert_eq!(set.groups[0].name, "Clienti");
        assert_eq!(set.manual_projects[0].name, "Code");
        assert_eq!(set.projects, vec![po.clone()]);
        assert_eq!(set.services.len(), 1);
        assert_eq!(set.exclusions.len(), 1);

        // Eliminando il gruppo, l'override del progetto perde solo il gruppo.
        db.delete_group(group).unwrap();
        assert_eq!(db.project_override("c:/p/shop").unwrap().group_id, None);
        assert_eq!(
            db.project_override("c:/p/shop").unwrap().name.as_deref(),
            Some("Negozio")
        );

        // Eliminando il progetto manuale, gli spostamenti verso di esso spariscono.
        db.delete_manual_project(manual, &format!("manual:{manual}"))
            .unwrap();
        assert!(db.load_overrides().unwrap().services.is_empty());

        // Un override svuotato viene rimosso.
        po.name = None;
        po.group_id = None;
        db.save_project_override(&po).unwrap();
        assert!(db.load_overrides().unwrap().projects.is_empty());
        assert!(db.delete_exclusion("c:/p/old").unwrap());
        assert!(!db.delete_exclusion("c:/p/old").unwrap());
    }

    #[test]
    fn scan_cache_round_trip_and_cascade() {
        let db = Database::open_in_memory().unwrap();
        let root = db
            .insert_root("/srv", "/srv", &ScanOptions::default())
            .unwrap();
        let scan = RootScan {
            root_id: root.id,
            root_path: "/srv".into(),
            warnings: vec!["x".into()],
            ..RootScan::default()
        };
        db.save_scan(&scan, 10.0, 2.5).unwrap();
        db.save_scan(&scan, 20.0, 3.5).unwrap();
        let cached = db.load_scans().unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].scan, scan);
        assert!((cached[0].scanned_at_ms - 20.0).abs() < f64::EPSILON);

        db.connection()
            .execute("UPDATE scan_cache SET data = 'rotto'", [])
            .unwrap();
        assert!(
            db.load_scans().unwrap().is_empty(),
            "una cache illeggibile è ignorata"
        );

        db.delete_root(root.id).unwrap();
        let count: i64 = db
            .connection()
            .query_row("SELECT COUNT(*) FROM scan_cache", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }
}
