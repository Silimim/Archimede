//! Configurazione Docker dei progetti nel workspace: impostazioni della UI salvate nel
//! database, `archimede.toml` e target rilevati, combinati con la precedenza di §5.4.

use std::collections::{BTreeMap, BTreeSet};

use super::{Workspace, lock, require_project};
use crate::adapters::docker::reference::{default_tag, parse_image, tags};
use crate::adapters::docker::settings::{
    SecretStore, resolve_target, secret_key, validate_settings,
};
use crate::engine::clock::now_ms;
use crate::engine::model::ServiceRef;
use crate::model::{
    DockerConfigView, DockerDefaults, DockerServiceInfo, DockerSettings, DockerTarget, ServiceNode,
    TargetPreview,
};
use crate::{Error, Result};

/// Dati di un progetto copiati dallo stato (per non tenere il lock durante le letture).
struct ProjectDocker {
    id: String,
    name: String,
    registry: Option<String>,
    defaults: DockerDefaults,
    services: Vec<ServiceNode>,
}

/// Servizio con i dati Docker del suo progetto: (servizio, progetto, registry del toml,
/// valori di `archimede.toml`, target).
type ServiceDocker = (
    String,
    String,
    Option<String>,
    DockerDefaults,
    Vec<DockerTarget>,
);

/// Problema di un target risolto (nome dell'immagine non valido).
fn target_problem(repository: &str) -> Option<String> {
    parse_image(repository).err()
}

impl Workspace {
    fn project_docker(&self, project_id: &str) -> Result<ProjectDocker> {
        let state = lock(&self.inner.state);
        let project = require_project(&state.tree, project_id)?;
        Ok(ProjectDocker {
            id: project.id.clone(),
            name: project.name.clone(),
            registry: project.registry.clone(),
            defaults: project.docker_defaults.clone(),
            services: project.services.clone(),
        })
    }

    /// Impostazioni Docker della UI per un progetto.
    ///
    /// # Errors
    ///
    /// Errori del database.
    pub fn docker_settings(&self, project_id: &str) -> Result<DockerSettings> {
        lock(&self.inner.db).docker_settings(project_id)
    }

    /// Configurazione Docker di un progetto con l'anteprima dei target. `secrets` serve
    /// solo a sapere quali segreti hanno un valore salvato (il valore non esce di qui).
    ///
    /// # Errors
    ///
    /// `PROJECT_NOT_FOUND`; errori del database.
    pub fn docker_config(
        &self,
        project_id: &str,
        secrets: &dyn SecretStore,
    ) -> Result<DockerConfigView> {
        let project = self.project_docker(project_id)?;
        let settings = self.docker_settings(project_id)?;
        let mut targets = Vec::new();
        let mut secret_names: BTreeSet<String> = BTreeSet::new();
        for service in &project.services {
            for target in &service.docker_targets {
                let resolved = resolve_target(
                    &settings,
                    project.registry.as_deref(),
                    &project.defaults,
                    &service.id,
                    target,
                );
                secret_names.extend(
                    resolved
                        .build_args
                        .iter()
                        .filter(|a| a.secret)
                        .map(|a| a.name.clone()),
                );
                let git = service.git.as_ref();
                let default = default_tag(
                    git.and_then(|g| g.branch.as_deref()),
                    git.and_then(|g| g.head.as_deref()),
                    git.is_some_and(|g| g.dirty),
                );
                let tags = tags(&default, resolved.tag_latest, &resolved.extra_tags);
                targets.push(TargetPreview {
                    service_id: service.id.clone(),
                    service_name: service.name.clone(),
                    problem: target_problem(&resolved.repository),
                    resolved,
                    tags,
                });
            }
        }
        secret_names.extend(
            settings
                .build_args
                .iter()
                .filter(|a| a.secret)
                .map(|a| a.name.clone()),
        );
        let mut stored_secrets = Vec::new();
        let mut keyring_error = None;
        for name in secret_names {
            match secrets.get(&secret_key(&project.id, &name)) {
                Ok(Some(_)) => stored_secrets.push(name),
                Ok(None) => {}
                Err(err) => keyring_error = Some(err),
            }
        }
        Ok(DockerConfigView {
            project_id: project.id,
            project_name: project.name,
            settings,
            stored_secrets,
            keyring_error,
            config_registry: project.registry,
            config_defaults: project.defaults,
            targets,
        })
    }

    /// Salva le impostazioni Docker della UI. I valori dei build arg segreti in
    /// `secret_values` vanno nel keyring (una stringa vuota elimina il valore salvato);
    /// i segreti tolti dalle impostazioni vengono eliminati dal keyring.
    ///
    /// # Errors
    ///
    /// `DOCKER_SETTINGS_INVALID` con il motivo; `KEYRING_UNAVAILABLE`; errori del
    /// database.
    pub fn set_docker_settings(
        &self,
        project_id: &str,
        settings: &DockerSettings,
        secret_values: &BTreeMap<String, String>,
        secrets: &dyn SecretStore,
    ) -> Result<DockerConfigView> {
        self.project_docker(project_id)?;
        let clean = validate_settings(settings)
            .map_err(|message| Error::invalid("DOCKER_SETTINGS_INVALID", message))?;
        let previous = self.docker_settings(project_id)?;
        for (name, value) in secret_values {
            if !clean.build_args.iter().any(|a| a.secret && &a.name == name) {
                return Err(Error::invalid(
                    "DOCKER_SETTINGS_INVALID",
                    format!("{name} non è un build arg segreto"),
                ));
            }
            let key = secret_key(project_id, name);
            let result = if value.is_empty() {
                secrets.delete(&key)
            } else {
                secrets.set(&key, value)
            };
            result.map_err(|e| Error::invalid("KEYRING_UNAVAILABLE", e))?;
        }
        for removed in previous.build_args.iter().filter(|a| a.secret).filter(|a| {
            !clean
                .build_args
                .iter()
                .any(|b| b.secret && b.name == a.name)
        }) {
            if let Err(err) = secrets.delete(&secret_key(project_id, &removed.name)) {
                tracing::warn!(%err, name = %removed.name, "segreto non eliminato dal keyring");
            }
        }
        lock(&self.inner.db).save_docker_settings(project_id, &clean, now_ms())?;
        self.docker_config(project_id, secrets)
    }

    /// Target Docker dei servizi con le impostazioni effettive (per l'engine).
    pub(super) fn docker_service_infos(&self, services: &[ServiceRef]) -> Vec<DockerServiceInfo> {
        // Ordine dei lock: db → state. Prima si copia ciò che serve dallo stato.
        let wanted: Vec<ServiceDocker> = {
            let state = lock(&self.inner.state);
            services
                .iter()
                .filter_map(|s| {
                    let (project, service) = state.tree.service(&s.id)?;
                    Some((
                        service.id.clone(),
                        project.id.clone(),
                        project.registry.clone(),
                        project.docker_defaults.clone(),
                        service.docker_targets.clone(),
                    ))
                })
                .collect()
        };
        let mut settings: BTreeMap<String, DockerSettings> = BTreeMap::new();
        {
            let db = lock(&self.inner.db);
            for (_, project_id, ..) in &wanted {
                if !settings.contains_key(project_id) {
                    let loaded = db.docker_settings(project_id).unwrap_or_else(|err| {
                        tracing::warn!(%err, %project_id, "impostazioni Docker non lette");
                        DockerSettings::default()
                    });
                    settings.insert(project_id.clone(), loaded);
                }
            }
        }
        wanted
            .into_iter()
            .map(|(service_id, project_id, registry, defaults, targets)| {
                let ui = settings.get(&project_id).cloned().unwrap_or_default();
                DockerServiceInfo {
                    targets: targets
                        .iter()
                        .map(|t| {
                            resolve_target(&ui, registry.as_deref(), &defaults, &service_id, t)
                        })
                        .collect(),
                    service_id,
                    project_id,
                }
            })
            .collect()
    }
}
