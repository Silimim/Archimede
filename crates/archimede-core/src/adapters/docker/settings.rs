//! Impostazioni Docker effettive di un target (§5.4, §7.3).
//!
//! Precedenza: **override UI > `archimede.toml` > rilevamento automatico** (compose,
//! nome della cartella). Nessun registry predefinito globale (decisione D1): senza un
//! registry l'immagine si costruisce in locale ma il push non è possibile.
//!
//! I build arg segreti hanno solo il nome nelle impostazioni: il valore è nel keyring di
//! sistema ([`SecretStore`]) oppure, se lì manca, nell'ambiente di Archimede; arriva a
//! `docker` come variabile d'ambiente (`--build-arg NOME` senza valore), quindi non
//! compare mai negli argomenti del processo, e viene redatto dai log.

use std::collections::HashMap;
use std::sync::Mutex;

use super::reference::{
    normalize_registry, parse_image, repository, slug, valid_arg_name, valid_platform, validate_tag,
};
use crate::model::{
    BuildArgSetting, DockerDefaults, DockerSettings, DockerTarget, DockerTargetSource,
    EffectiveBuildArg, ImageOverride, ResolvedTarget, SettingSource,
};

/// Nome del servizio nel keyring di sistema.
pub const KEYRING_SERVICE: &str = "archimede";

/// Chiave di un build arg segreto nel keyring.
pub fn secret_key(project_id: &str, name: &str) -> String {
    format!("docker-build-arg:{project_id}:{name}")
}

/// Archivio dei segreti (keyring di sistema; in memoria nei test).
pub trait SecretStore: Send + Sync {
    /// Valore, se presente.
    ///
    /// # Errors
    ///
    /// Il keyring non è disponibile o non risponde.
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    /// Salva un valore.
    ///
    /// # Errors
    ///
    /// Il keyring non è disponibile o rifiuta il valore.
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    /// Elimina un valore (nessun errore se non c'era).
    ///
    /// # Errors
    ///
    /// Il keyring non è disponibile.
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// Keyring del sistema operativo (Credential Manager su Windows, Secret Service su Linux).
#[derive(Debug, Clone, Copy, Default)]
pub struct KeyringStore;

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, key).map_err(|e| e.to_string())?;
        match entry.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        keyring::Entry::new(KEYRING_SERVICE, key)
            .and_then(|e| e.set_password(value))
            .map_err(|e| e.to_string())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, key).map_err(|e| e.to_string())?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    }
}

/// Segreti in memoria (test, o nessun keyring disponibile).
#[derive(Debug, Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().map_err(|e| e.to_string())?.get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|e| e.to_string())?
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.lock().map_err(|e| e.to_string())?.remove(key);
        Ok(())
    }
}

fn target_source(target: &DockerTarget) -> SettingSource {
    match target.source {
        DockerTargetSource::Config { .. } => SettingSource::Config,
        _ => SettingSource::Auto,
    }
}

fn upsert(args: &mut Vec<EffectiveBuildArg>, arg: EffectiveBuildArg) {
    match args.iter_mut().find(|a| a.name == arg.name) {
        Some(existing) => *existing = arg,
        None => args.push(arg),
    }
}

/// Impostazioni effettive di un target.
pub fn resolve_target(
    ui: &DockerSettings,
    toml_registry: Option<&str>,
    defaults: &DockerDefaults,
    service_id: &str,
    target: &DockerTarget,
) -> ResolvedTarget {
    let (registry, registry_source) = match ui.registry.as_deref().map(str::trim) {
        Some(r) if !r.is_empty() => (Some(r.to_owned()), SettingSource::Ui),
        _ => match toml_registry.map(str::trim) {
            Some(r) if !r.is_empty() => (Some(r.to_owned()), SettingSource::Config),
            _ => (None, SettingSource::Default),
        },
    };
    let (image, image_source) = match ui
        .images
        .iter()
        .find(|o| o.service_id == service_id && o.target == target.name)
    {
        Some(o) => (o.image.trim().to_owned(), SettingSource::Ui),
        None => match &target.image {
            Some(image) if !image.trim().is_empty() => {
                (image.trim().to_owned(), target_source(target))
            }
            _ => (slug(&target.name), SettingSource::Auto),
        },
    };
    let repository = repository(registry.as_deref(), &image).unwrap_or(image);
    let tag_latest = ui.tag_latest.or(defaults.tag_latest).unwrap_or(false);
    let extra_tags = match &ui.extra_tags {
        Some(tags) => tags.clone(),
        None => defaults.tags.clone(),
    };
    let platforms = match &ui.platforms {
        Some(p) if !p.is_empty() => p.clone(),
        _ if !target.platforms.is_empty() => target.platforms.clone(),
        _ => defaults.platforms.clone(),
    };
    let mut build_args = Vec::new();
    for arg in &target.build_args {
        upsert(
            &mut build_args,
            EffectiveBuildArg {
                name: arg.name.clone(),
                value: arg.value.clone(),
                secret: false,
                source: target_source(target),
            },
        );
    }
    for arg in &defaults.build_args {
        upsert(
            &mut build_args,
            EffectiveBuildArg {
                name: arg.name.clone(),
                value: arg.value.clone(),
                secret: false,
                source: SettingSource::Config,
            },
        );
    }
    for name in &defaults.secret_build_args {
        upsert(
            &mut build_args,
            EffectiveBuildArg {
                name: name.clone(),
                value: None,
                secret: true,
                source: SettingSource::Config,
            },
        );
    }
    for arg in &ui.build_args {
        upsert(
            &mut build_args,
            EffectiveBuildArg {
                name: arg.name.clone(),
                value: if arg.secret { None } else { arg.value.clone() },
                secret: arg.secret,
                source: SettingSource::Ui,
            },
        );
    }
    ResolvedTarget {
        target: target.clone(),
        repository,
        image_source,
        registry,
        registry_source,
        tag_latest,
        extra_tags,
        platforms,
        build_args,
    }
}

/// Valida e normalizza le impostazioni scelte nella UI.
///
/// # Errors
///
/// Il primo valore non valido, con il motivo.
pub fn validate_settings(settings: &DockerSettings) -> Result<DockerSettings, String> {
    let registry = match settings.registry.as_deref().map(str::trim) {
        Some(r) if !r.is_empty() => Some(normalize_registry(r)?),
        _ => None,
    };
    let extra_tags = match &settings.extra_tags {
        Some(tags) => {
            let mut clean = Vec::new();
            for tag in tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
                validate_tag(tag)?;
                if !clean.iter().any(|t: &String| t == tag) {
                    clean.push(tag.to_owned());
                }
            }
            Some(clean)
        }
        None => None,
    };
    let platforms = match &settings.platforms {
        Some(platforms) => {
            let mut clean = Vec::new();
            for p in platforms.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
                if !valid_platform(p) {
                    return Err(format!(
                        "piattaforma «{p}» non valida: usa os/arch, es. linux/amd64"
                    ));
                }
                clean.push(p.to_owned());
            }
            Some(clean)
        }
        None => None,
    };
    let mut out = DockerSettings {
        registry,
        tag_latest: settings.tag_latest,
        extra_tags,
        platforms,
        ..DockerSettings::default()
    };
    for arg in &settings.build_args {
        let name = arg.name.trim();
        if !valid_arg_name(name) {
            return Err(format!(
                "build arg «{name}» non valido: lettere, cifre e `_`, senza cifra iniziale"
            ));
        }
        if out.build_args.iter().any(|a| a.name == name) {
            return Err(format!("build arg «{name}» ripetuto"));
        }
        out.build_args.push(BuildArgSetting {
            name: name.to_owned(),
            value: if arg.secret { None } else { arg.value.clone() },
            secret: arg.secret,
        });
    }
    for o in &settings.images {
        let image = o.image.trim();
        if image.is_empty() {
            continue;
        }
        parse_image(image)?;
        out.images.push(ImageOverride {
            service_id: o.service_id.clone(),
            target: o.target.clone(),
            image: image.to_owned(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BuildArg;

    fn target(source: DockerTargetSource) -> DockerTarget {
        DockerTarget {
            name: "Api Server".into(),
            dockerfile: "Dockerfile".into(),
            context: ".".into(),
            image: None,
            build_args: vec![BuildArg {
                name: "MODE".into(),
                value: Some("compose".into()),
            }],
            platforms: Vec::new(),
            source,
            depends_on: Vec::new(),
        }
    }

    #[test]
    fn automatic_values_without_configuration() {
        let t = target(DockerTargetSource::Dockerfile);
        let r = resolve_target(
            &DockerSettings::default(),
            None,
            &DockerDefaults::default(),
            "s",
            &t,
        );
        assert_eq!(r.repository, "api-server");
        assert_eq!(r.image_source, SettingSource::Auto);
        assert_eq!(
            (r.registry, r.registry_source),
            (None, SettingSource::Default)
        );
        assert!(!r.tag_latest && r.extra_tags.is_empty() && r.platforms.is_empty());
        assert_eq!(r.build_args[0].source, SettingSource::Auto);
    }

    #[test]
    fn ui_beats_toml_beats_detection() {
        let mut t = target(DockerTargetSource::Compose {
            file: "c.yml".into(),
            service: "api".into(),
        });
        t.image = Some("shop-api:dev".into());
        t.platforms = vec!["linux/arm64".into()];
        let defaults = DockerDefaults {
            tag_latest: Some(true),
            tags: vec!["stable".into()],
            platforms: vec!["linux/amd64".into()],
            build_args: vec![BuildArg {
                name: "MODE".into(),
                value: Some("toml".into()),
            }],
            secret_build_args: vec!["NPM_TOKEN".into()],
        };
        // Solo toml + compose.
        let r = resolve_target(
            &DockerSettings::default(),
            Some("ghcr.io/acme"),
            &defaults,
            "s",
            &t,
        );
        assert_eq!(r.repository, "ghcr.io/acme/shop-api");
        assert_eq!(r.image_source, SettingSource::Auto);
        assert_eq!(r.registry_source, SettingSource::Config);
        assert!(r.tag_latest);
        assert_eq!(r.extra_tags, ["stable"]);
        assert_eq!(
            r.platforms,
            ["linux/arm64"],
            "le piattaforme del target vincono sul progetto"
        );
        assert_eq!(r.build_args[0].value.as_deref(), Some("toml"));
        assert!(r.build_args[1].secret && r.build_args[1].value.is_none());

        // La UI vince su tutto.
        let ui = DockerSettings {
            registry: Some("localhost:5000".into()),
            tag_latest: Some(false),
            extra_tags: Some(Vec::new()),
            platforms: Some(vec!["linux/amd64".into()]),
            build_args: vec![
                BuildArgSetting {
                    name: "MODE".into(),
                    value: Some("ui".into()),
                    secret: false,
                },
                BuildArgSetting {
                    name: "NPM_TOKEN".into(),
                    value: Some("non deve restare".into()),
                    secret: true,
                },
            ],
            images: vec![ImageOverride {
                service_id: "s".into(),
                target: "Api Server".into(),
                image: "negozio/api".into(),
            }],
        };
        let r = resolve_target(&ui, Some("ghcr.io/acme"), &defaults, "s", &t);
        assert_eq!(r.repository, "localhost:5000/negozio/api");
        assert_eq!(
            (r.image_source, r.registry_source),
            (SettingSource::Ui, SettingSource::Ui)
        );
        assert!(!r.tag_latest && r.extra_tags.is_empty());
        assert_eq!(r.platforms, ["linux/amd64"]);
        assert_eq!(r.build_args[0].value.as_deref(), Some("ui"));
        assert_eq!(
            r.build_args[1].value, None,
            "il valore segreto non passa mai di qui"
        );
        // L'override dell'immagine vale solo per il suo servizio.
        let other = resolve_target(&ui, None, &defaults, "altro", &t);
        assert_eq!(other.repository, "localhost:5000/shop-api");
    }

    #[test]
    fn settings_are_validated() {
        let ok = validate_settings(&DockerSettings {
            registry: Some(" https://ghcr.io/acme/ ".into()),
            extra_tags: Some(vec!["stable".into(), "stable".into(), " ".into()]),
            build_args: vec![BuildArgSetting {
                name: "TOKEN".into(),
                value: Some("x".into()),
                secret: true,
            }],
            ..DockerSettings::default()
        })
        .unwrap();
        assert_eq!(ok.registry.as_deref(), Some("ghcr.io/acme"));
        assert_eq!(ok.extra_tags.unwrap(), ["stable"]);
        assert_eq!(ok.build_args[0].value, None);
        for bad in [
            DockerSettings {
                registry: Some("Not Valid".into()),
                ..DockerSettings::default()
            },
            DockerSettings {
                extra_tags: Some(vec!["-x".into()]),
                ..DockerSettings::default()
            },
            DockerSettings {
                platforms: Some(vec!["windows".into()]),
                ..DockerSettings::default()
            },
            DockerSettings {
                build_args: vec![BuildArgSetting {
                    name: "A-B".into(),
                    value: None,
                    secret: false,
                }],
                ..DockerSettings::default()
            },
            DockerSettings {
                images: vec![ImageOverride {
                    service_id: "s".into(),
                    target: "t".into(),
                    image: "Maiuscole".into(),
                }],
                ..DockerSettings::default()
            },
        ] {
            assert!(validate_settings(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn memory_store_round_trip() {
        let store = MemoryStore::default();
        let key = secret_key("/w/shop", "NPM_TOKEN");
        assert_eq!(store.get(&key).unwrap(), None);
        store.set(&key, "valore").unwrap();
        assert_eq!(store.get(&key).unwrap().as_deref(), Some("valore"));
        store.delete(&key).unwrap();
        store.delete(&key).unwrap();
        assert_eq!(store.get(&key).unwrap(), None);
    }
}
