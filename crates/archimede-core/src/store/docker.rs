//! Impostazioni Docker dei progetti (migrazione `0004_docker`).

use rusqlite::{OptionalExtension, params};

use super::Database;
use crate::Result;
use crate::model::DockerSettings;

impl Database {
    /// Impostazioni Docker di un progetto (vuote se non ce ne sono).
    ///
    /// # Errors
    ///
    /// Errori del database o JSON non valido.
    pub fn docker_settings(&self, project_id: &str) -> Result<DockerSettings> {
        let text: Option<String> = self
            .connection()
            .query_row(
                "SELECT settings FROM docker_settings WHERE project_id = ?1",
                params![project_id],
                |row| row.get(0),
            )
            .optional()?;
        match text {
            Some(text) => Ok(serde_json::from_str(&text)?),
            None => Ok(DockerSettings::default()),
        }
    }

    /// Salva le impostazioni (vuote = riga eliminata).
    ///
    /// # Errors
    ///
    /// Errori del database.
    pub fn save_docker_settings(
        &self,
        project_id: &str,
        settings: &DockerSettings,
        now_ms: i64,
    ) -> Result<()> {
        if *settings == DockerSettings::default() {
            self.connection().execute(
                "DELETE FROM docker_settings WHERE project_id = ?1",
                params![project_id],
            )?;
        } else {
            self.connection().execute(
                "INSERT INTO docker_settings (project_id, settings, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT (project_id) DO UPDATE SET settings = ?2, updated_at = ?3",
                params![project_id, serde_json::to_string(settings)?, now_ms],
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BuildArgSetting;

    #[test]
    fn settings_round_trip_and_empty_ones_are_removed() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(
            db.docker_settings("/w/shop").unwrap(),
            DockerSettings::default()
        );
        let settings = DockerSettings {
            registry: Some("localhost:5000".into()),
            tag_latest: Some(true),
            build_args: vec![BuildArgSetting {
                name: "TOKEN".into(),
                value: None,
                secret: true,
            }],
            ..DockerSettings::default()
        };
        db.save_docker_settings("/w/shop", &settings, 1).unwrap();
        assert_eq!(db.docker_settings("/w/shop").unwrap(), settings);
        db.save_docker_settings("/w/shop", &DockerSettings::default(), 2)
            .unwrap();
        let rows: i64 = db
            .connection()
            .query_row("SELECT COUNT(*) FROM docker_settings", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }
}
