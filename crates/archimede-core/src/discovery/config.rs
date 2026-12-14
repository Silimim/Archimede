//! File di progetto opzionale `archimede.toml` (§5.4).
//!
//! Può stare nella cartella di un progetto o nella radice di un repository. Precedenza:
//! **override UI > `archimede.toml` > rilevamento automatico**.
//!
//! ```toml
//! [project]
//! name = "Shop"
//! registry = "ghcr.io/acme"
//! tag_latest = true                 # tag `latest` oltre a <branch>-<sha7> (D2)
//! tags = ["stable"]                 # tag aggiuntivi
//! platforms = ["linux/amd64"]
//! secret_build_args = ["NPM_TOKEN"] # valore dal keyring (UI) o dall'ambiente
//!
//! [project.build_args]
//! NODE_ENV = "production"
//!
//! [service.api]          # "api" = nome del servizio (cartella o servizio compose)
//! dockerfile = "Dockerfile"   # relativo alla radice del repository
//! context = "."               # relativo alla radice del repository
//! image = "shop-api"
//! platforms = ["linux/amd64"]
//! ```
//!
//! In un `archimede.toml` dentro un repository, una sola sezione `[service.<nome>]` si
//! applica a quel repository anche se il nome non coincide. Le chiavi sconosciute sono
//! ignorate (le fasi successive aggiungeranno tag e altre opzioni).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::{BuildArg, DockerDefaults};

/// Nome del file di progetto.
pub const CONFIG_FILE_NAME: &str = "archimede.toml";

/// Contenuto di `archimede.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchimedeConfig {
    /// Sezione `[project]`.
    #[serde(default)]
    pub project: Option<ProjectConfig>,
    /// Sezioni `[service.<nome>]`.
    #[serde(default)]
    pub service: BTreeMap<String, ServiceConfig>,
}

/// Sezione `[project]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectConfig {
    /// Nome del progetto.
    pub name: Option<String>,
    /// Registry Docker.
    pub registry: Option<String>,
    /// Aggiunge il tag `latest`.
    #[serde(default)]
    pub tag_latest: Option<bool>,
    /// Tag aggiuntivi.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Piattaforme di build.
    #[serde(default)]
    pub platforms: Vec<String>,
    /// Build arg in chiaro.
    #[serde(default)]
    pub build_args: BTreeMap<String, String>,
    /// Nomi dei build arg segreti (mai il valore in questo file).
    #[serde(default)]
    pub secret_build_args: Vec<String>,
}

impl ProjectConfig {
    /// Impostazioni Docker dichiarate.
    pub fn docker_defaults(&self) -> DockerDefaults {
        DockerDefaults {
            tag_latest: self.tag_latest,
            tags: self.tags.clone(),
            platforms: self.platforms.clone(),
            build_args: self
                .build_args
                .iter()
                .map(|(name, value)| BuildArg {
                    name: name.clone(),
                    value: Some(value.clone()),
                })
                .collect(),
            secret_build_args: self.secret_build_args.clone(),
        }
    }
}

/// Sezione `[service.<nome>]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceConfig {
    /// Dockerfile, relativo alla radice del repository.
    pub dockerfile: Option<String>,
    /// Contesto di build, relativo alla radice del repository.
    pub context: Option<String>,
    /// Nome dell'immagine.
    pub image: Option<String>,
    /// Piattaforme di build.
    #[serde(default)]
    pub platforms: Vec<String>,
}

impl ServiceConfig {
    /// La sezione dichiara un target Docker (almeno uno tra dockerfile, context, image).
    pub fn declares_target(&self) -> bool {
        self.dockerfile.is_some() || self.context.is_some() || self.image.is_some()
    }
}

/// Esito della lettura di `archimede.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigFile {
    /// Percorso del file.
    pub path: String,
    /// Contenuto valido, oppure l'errore che lo rende inutilizzabile.
    pub parsed: Result<ArchimedeConfig, String>,
}

impl ConfigFile {
    /// Configurazione valida, se il file era leggibile.
    pub fn config(&self) -> Option<&ArchimedeConfig> {
        self.parsed.as_ref().ok()
    }
}

/// Legge `archimede.toml` dalla cartella indicata, se presente.
pub fn read_config(dir: &Path) -> Option<ConfigFile> {
    let path = dir.join(CONFIG_FILE_NAME);
    if !path.is_file() {
        return None;
    }
    let parsed = std::fs::read_to_string(&path)
        .map_err(|e| format!("file non leggibile: {e}"))
        .and_then(|text| parse_config(&text));
    Some(ConfigFile {
        path: path.display().to_string(),
        parsed,
    })
}

/// Interpreta il contenuto di `archimede.toml`.
///
/// # Errors
///
/// Il messaggio dell'errore di sintassi o di tipo.
pub fn parse_config(text: &str) -> Result<ArchimedeConfig, String> {
    let config: ArchimedeConfig = toml::from_str(text).map_err(|e| e.to_string())?;
    if let Some(name) = config.project.as_ref().and_then(|p| p.name.as_deref())
        && name.trim().is_empty()
    {
        return Err("[project] name non può essere vuoto".to_owned());
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_example() {
        let config = parse_config(
            r#"
            [project]
            name = "Shop"
            registry = "ghcr.io/acme"

            [service.api]
            dockerfile = "Dockerfile"
            context = "."
            image = "shop-api"
            platforms = ["linux/amd64"]
            "#,
        )
        .unwrap();
        let project = config.project.unwrap();
        assert_eq!(project.name.as_deref(), Some("Shop"));
        assert_eq!(project.registry.as_deref(), Some("ghcr.io/acme"));
        let api = &config.service["api"];
        assert_eq!(api.image.as_deref(), Some("shop-api"));
        assert_eq!(api.platforms, vec!["linux/amd64"]);
        assert!(api.declares_target());
    }

    #[test]
    fn docker_keys_of_the_project() {
        let config = parse_config(
            "[project]\nregistry = \"localhost:5000\"\ntag_latest = true\ntags = [\"stable\"]\n\
             secret_build_args = [\"NPM_TOKEN\"]\n[project.build_args]\nNODE_ENV = \"production\"\n",
        )
        .unwrap();
        let d = config.project.unwrap().docker_defaults();
        assert_eq!(d.tag_latest, Some(true));
        assert_eq!(d.tags, ["stable"]);
        assert_eq!(d.secret_build_args, ["NPM_TOKEN"]);
        assert_eq!(d.build_args[0].name, "NODE_ENV");
    }

    #[test]
    fn unknown_keys_are_ignored_and_sections_optional() {
        let config = parse_config("[project]\nname = \"X\"\nfuture = [\"latest\"]\n").unwrap();
        assert!(config.service.is_empty());
        assert_eq!(parse_config("").unwrap(), ArchimedeConfig::default());
    }

    #[test]
    fn invalid_files_report_an_error() {
        assert!(parse_config("[project\nname = 1").is_err());
        assert!(parse_config("[project]\nname = 3").is_err());
        assert!(parse_config("[project]\nname = \"  \"").is_err());
    }

    #[test]
    fn reads_from_directory() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(read_config(tmp.path()).is_none());
        std::fs::write(
            tmp.path().join(CONFIG_FILE_NAME),
            "[project]\nname = \"Blog\"",
        )
        .unwrap();
        let file = read_config(tmp.path()).unwrap();
        assert_eq!(
            file.config()
                .unwrap()
                .project
                .as_ref()
                .unwrap()
                .name
                .as_deref(),
            Some("Blog")
        );
    }
}
