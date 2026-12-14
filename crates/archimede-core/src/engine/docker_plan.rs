//! Pianificazione e controlli preliminari di build e push Docker (§7.3, §7.4, §8.2).
//!
//! Controlli comuni (una volta per job): CLI `docker`, daemon raggiungibile, buildx,
//! spazio su disco. Per servizio e target: stato git (per il tag), Dockerfile e contesto,
//! nome dell'immagine e tag, registry configurato, credenziali presenti (senza leggerle),
//! immagine locale per il solo push. L'ordine delle build segue il DAG di
//! [`crate::adapters::docker::dag`]: una build parte dopo quelle da cui dipende, il push
//! di un'immagine appena la sua build riesce.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;

use super::model::{
    CheckStatus, DockerMode, ExecutionPolicy, Operation, PlannedImage, PreflightCheck, ServiceRef,
};
use super::plan::{PlannedJob, PlannedStep, ServiceDraft, assemble, check};
use super::steps::{StepAction, StepBuildArg};
use crate::adapters::docker::credentials::{self, CredentialStatus};
use crate::adapters::docker::dag::{DagNode, dependencies, from_images};
use crate::adapters::docker::reference::{
    default_tag, has_registry, parse_image, registry_host, tags, validate_tag,
};
use crate::adapters::docker::settings::{SecretStore, secret_key};
use crate::adapters::docker::{self, DockerCli};
use crate::adapters::git::inspect;
use crate::errors::{OpError, codes};
use crate::model::{DockerServiceInfo, DockerTargetSource, ResolvedTarget};

/// Ingressi del preflight Docker.
pub(crate) struct DockerPlanInput {
    /// Cosa fare.
    pub mode: DockerMode,
    /// Operazione (per il piano).
    pub operation: Operation,
    /// Titolo del job.
    pub title: String,
    /// Politica.
    pub policy: ExecutionPolicy,
    /// Servizi del nodo.
    pub services: Vec<ServiceRef>,
    /// Target Docker dei servizi (dal workspace).
    pub infos: Vec<DockerServiceInfo>,
    /// Segreti (solo per sapere se c'è un valore).
    pub secrets: Arc<dyn SecretStore>,
    /// Spazio libero minimo per le build, in MiB.
    pub min_free_mib: u64,
    /// Cartella di ripiego per misurare lo spazio libero.
    pub data_dir: PathBuf,
}

/// Nome di uno step di build (per le dipendenze).
fn build_key(service_id: &str, target: &str) -> String {
    format!("build:{service_id}#{target}")
}

/// Stato git e file letti dal disco per un servizio.
struct ServiceDisk {
    branch: Option<String>,
    head: Option<String>,
    dirty: bool,
    repo_error: Option<String>,
    /// Per target: (Dockerfile trovato, contesto trovato, immagini `FROM`).
    targets: Vec<(bool, bool, Vec<String>)>,
}

fn read_disk(service: &ServiceRef, targets: &[ResolvedTarget]) -> ServiceDisk {
    let root = Path::new(&service.path);
    let (branch, head, dirty, repo_error) = match inspect::inspect(root) {
        Ok(repo) => (
            repo.branch.clone(),
            repo.head.clone(),
            repo.dirty.as_ref().is_ok_and(|d| *d),
            None,
        ),
        Err(message) => (None, None, false, Some(message)),
    };
    let targets = targets
        .iter()
        .map(|t| {
            let dockerfile = root.join(&t.target.dockerfile);
            let context = root.join(&t.target.context);
            let text = std::fs::read_to_string(&dockerfile).ok();
            let from = text.as_deref().map(from_images).unwrap_or_default();
            (text.is_some(), context.is_dir(), from)
        })
        .collect();
    ServiceDisk {
        branch,
        head,
        dirty,
        repo_error,
        targets,
    }
}

/// Un target valutato.
struct TargetDraft {
    service: usize,
    resolved: ResolvedTarget,
    references: Vec<String>,
    from: Vec<String>,
    checks: Vec<PreflightCheck>,
    error: Option<OpError>,
}

fn fail_with(error: &mut Option<OpError>, checks: &mut Vec<PreflightCheck>, id: &str, e: OpError) {
    checks.push(check(id, CheckStatus::Fail, e.message.clone()));
    if error.is_none() {
        *error = Some(e);
    }
}

fn label_of(service: &ServiceRef, target: &str) -> String {
    if target == service.name {
        service.name.clone()
    } else {
        format!("{}/{target}", service.name)
    }
}

/// Controlli comuni: restituisce i controlli e l'eventuale errore che blocca tutto.
async fn global_checks(input: &DockerPlanInput) -> (Vec<PreflightCheck>, Option<OpError>) {
    let mut checks = Vec::new();
    let Some(cli) = DockerCli::detect() else {
        let error = OpError::new(codes::ENV_DOCKER_MISSING);
        checks.push(check("docker", CheckStatus::Fail, error.message.clone()));
        return (checks, Some(error));
    };
    checks.push(check(
        "docker",
        CheckStatus::Pass,
        format!("CLI {}", cli.program.display()),
    ));
    let daemon = docker::probe_daemon().await;
    if !daemon.reachable {
        let error = OpError::new(codes::DOCKER_DAEMON_UNAVAILABLE)
            .with_detail(daemon.error.clone().unwrap_or_default());
        checks.push(check("daemon", CheckStatus::Fail, error.message.clone()));
        return (checks, Some(error));
    }
    checks.push(check(
        "daemon",
        CheckStatus::Pass,
        format!(
            "daemon {} ({})",
            daemon.version.as_deref().unwrap_or("?"),
            daemon.platform.as_deref().unwrap_or("?")
        ),
    ));
    if !input.mode.builds() {
        return (checks, None);
    }
    match cli.buildx_version().await {
        Ok(version) => checks.push(check(
            "buildx",
            CheckStatus::Pass,
            format!("buildx {version}"),
        )),
        Err(detail) => {
            let error = OpError::new(codes::DOCKER_BUILDX_MISSING).with_detail(detail);
            checks.push(check("buildx", CheckStatus::Fail, error.message.clone()));
            return (checks, Some(error));
        }
    }
    let root = daemon.root_dir.clone();
    let data_dir = input.data_dir.clone();
    let space =
        tokio::task::spawn_blocking(move || docker::docker_free_space(root.as_deref(), &data_dir))
            .await
            .ok()
            .flatten();
    let min = input.min_free_mib.saturating_mul(1024 * 1024);
    match space {
        Some((path, free)) if free < min => {
            let error = OpError::new(codes::ENV_DISK_LOW).with_detail(format!(
                "{} MiB liberi su {} (minimo {} MiB)",
                free / (1024 * 1024),
                path.display(),
                input.min_free_mib
            ));
            checks.push(check("disk", CheckStatus::Fail, error.message.clone()));
            return (checks, Some(error));
        }
        Some((path, free)) => checks.push(check(
            "disk",
            CheckStatus::Pass,
            format!(
                "{:.1} GiB liberi su {}",
                free as f64 / (1024.0 * 1024.0 * 1024.0),
                path.display()
            ),
        )),
        None => checks.push(check(
            "disk",
            CheckStatus::Warn,
            "spazio libero non misurabile",
        )),
    }
    (checks, None)
}

/// Preflight e piano di build/push.
#[allow(clippy::too_many_lines)]
pub(crate) async fn plan_docker(input: DockerPlanInput) -> PlannedJob {
    let mode = input.mode;
    let (global, global_error) = global_checks(&input).await;

    // Target per servizio (nello stesso ordine dei servizi).
    let mut per_service: Vec<Vec<ResolvedTarget>> = vec![Vec::new(); input.services.len()];
    let mut project_of: Vec<Option<String>> = vec![None; input.services.len()];
    for info in &input.infos {
        if let Some(i) = input.services.iter().position(|s| s.id == info.service_id) {
            per_service[i].clone_from(&info.targets);
            project_of[i] = Some(info.project_id.clone());
        }
    }

    // Stato git e file, in parallelo e fuori dal runtime asincrono.
    let services = input.services.clone();
    let targets_copy = per_service.clone();
    let disks: Vec<ServiceDisk> = tokio::task::spawn_blocking(move || {
        services
            .par_iter()
            .zip(targets_copy.par_iter())
            .map(|(s, t)| read_disk(s, t))
            .collect()
    })
    .await
    .unwrap_or_default();

    // Segreti senza valore (solo per l'avviso: il valore non esce dal keyring).
    let mut secret_names: Vec<(String, String)> = Vec::new();
    for (i, targets) in per_service.iter().enumerate() {
        let Some(project) = &project_of[i] else {
            continue;
        };
        for t in targets {
            for arg in t.build_args.iter().filter(|a| a.secret) {
                let pair = (project.clone(), arg.name.clone());
                if !secret_names.contains(&pair) {
                    secret_names.push(pair);
                }
            }
        }
    }
    let secrets = Arc::clone(&input.secrets);
    let lookup = secret_names.clone();
    let secret_state: HashMap<(String, String), Result<bool, String>> =
        tokio::task::spawn_blocking(move || {
            lookup
                .into_iter()
                .map(|(project, name)| {
                    let found = secrets
                        .get(&secret_key(&project, &name))
                        .map(|v| v.is_some());
                    ((project, name), found)
                })
                .collect()
        })
        .await
        .unwrap_or_default();

    // Valutazione dei target.
    let mut drafts_t: Vec<TargetDraft> = Vec::new();
    let mut service_checks: Vec<Vec<PreflightCheck>> = vec![Vec::new(); input.services.len()];
    for i in 0..input.services.len() {
        let Some(disk) = disks.get(i) else { continue };
        if let Some(message) = &disk.repo_error {
            service_checks[i].push(check(
                "repo",
                CheckStatus::Warn,
                format!("stato git non leggibile ({message}): tag senza commit"),
            ));
        } else if disk.dirty {
            service_checks[i].push(check(
                "worktree",
                CheckStatus::Warn,
                "modifiche non committate: il tag avrà il suffisso -dirty",
            ));
        }
        let default = default_tag(disk.branch.as_deref(), disk.head.as_deref(), disk.dirty);
        for (k, resolved) in per_service[i].iter().enumerate() {
            let (dockerfile_ok, context_ok, from) =
                disk.targets
                    .get(k)
                    .cloned()
                    .unwrap_or((false, false, Vec::new()));
            let mut checks = Vec::new();
            let mut error = None;
            let name = &resolved.target.name;
            if mode.builds() {
                if dockerfile_ok {
                    checks.push(check(
                        "dockerfile",
                        CheckStatus::Pass,
                        format!("{name}: {}", resolved.target.dockerfile),
                    ));
                } else {
                    fail_with(
                        &mut error,
                        &mut checks,
                        "dockerfile",
                        OpError::new(codes::DOCKER_DOCKERFILE_NOT_FOUND).with_detail(format!(
                            "{name}: {} non trovato",
                            resolved.target.dockerfile
                        )),
                    );
                }
                if !context_ok {
                    fail_with(
                        &mut error,
                        &mut checks,
                        "context",
                        OpError::new(codes::DOCKER_DOCKERFILE_NOT_FOUND).with_detail(format!(
                            "{name}: contesto {} non trovato",
                            resolved.target.context
                        )),
                    );
                }
                for arg in resolved.build_args.iter().filter(|a| a.secret) {
                    let state = project_of[i]
                        .as_ref()
                        .and_then(|p| secret_state.get(&(p.clone(), arg.name.clone())));
                    match state {
                        Some(Ok(true)) => {}
                        Some(Err(err)) => checks.push(check(
                            "secrets",
                            CheckStatus::Warn,
                            format!("{name}: keyring non disponibile per {} ({err})", arg.name),
                        )),
                        _ if std::env::var_os(&arg.name).is_some() => {}
                        _ => checks.push(check(
                            "secrets",
                            CheckStatus::Warn,
                            format!(
                                "{name}: il build arg segreto {} non ha un valore (keyring o ambiente)",
                                arg.name
                            ),
                        )),
                    }
                }
            }
            let mut references = Vec::new();
            match parse_image(&resolved.repository) {
                Ok(_) => {
                    let all = tags(&default, resolved.tag_latest, &resolved.extra_tags);
                    for tag in &all {
                        if let Err(reason) = validate_tag(tag) {
                            fail_with(
                                &mut error,
                                &mut checks,
                                "image",
                                OpError::new(codes::DOCKER_NAME_INVALID)
                                    .with_detail(format!("{name}: tag «{tag}»: {reason}")),
                            );
                        }
                    }
                    references = all
                        .iter()
                        .map(|t| format!("{}:{t}", resolved.repository))
                        .collect();
                }
                Err(reason) => fail_with(
                    &mut error,
                    &mut checks,
                    "image",
                    OpError::new(codes::DOCKER_NAME_INVALID)
                        .with_detail(format!("{name}: «{}»: {reason}", resolved.repository)),
                ),
            }
            if mode.pushes() && error.is_none() {
                if has_registry(&resolved.repository) {
                    checks.push(check(
                        "registry",
                        CheckStatus::Pass,
                        format!("{name}: {}", registry_host(&resolved.repository)),
                    ));
                } else {
                    fail_with(
                        &mut error,
                        &mut checks,
                        "registry",
                        OpError::new(codes::DOCKER_REGISTRY_NOT_CONFIGURED)
                            .with_detail(format!("{name}: {}", resolved.repository)),
                    );
                }
            }
            drafts_t.push(TargetDraft {
                service: i,
                resolved: resolved.clone(),
                references,
                from,
                checks,
                error,
            });
        }
    }

    // Credenziali (una volta per registry) e immagini locali per il solo push.
    if mode.pushes() && global_error.is_none() {
        let mut hosts: BTreeMap<String, CredentialStatus> = BTreeMap::new();
        for t in drafts_t.iter().filter(|t| t.error.is_none()) {
            let host = registry_host(&t.resolved.repository);
            if let std::collections::btree_map::Entry::Vacant(slot) = hosts.entry(host) {
                let status = credentials::check(slot.key()).await;
                slot.insert(status);
            }
        }
        for t in drafts_t.iter_mut().filter(|t| t.error.is_none()) {
            let host = registry_host(&t.resolved.repository);
            let name = t.resolved.target.name.clone();
            match hosts.get(&host) {
                Some(CredentialStatus::Present(source)) => t.checks.push(check(
                    "credentials",
                    CheckStatus::Pass,
                    format!("{name}: credenziali per {host} ({source})"),
                )),
                Some(CredentialStatus::NotRequired) => t.checks.push(check(
                    "credentials",
                    CheckStatus::Pass,
                    format!("{name}: registry locale, credenziali non necessarie"),
                )),
                Some(CredentialStatus::Unknown(reason)) => t.checks.push(check(
                    "credentials",
                    CheckStatus::Warn,
                    format!("{name}: credenziali per {host} non verificabili ({reason})"),
                )),
                Some(CredentialStatus::Missing) | None => fail_with(
                    &mut t.error,
                    &mut t.checks,
                    "credentials",
                    OpError::new(codes::DOCKER_REGISTRY_NO_AUTH).with_detail(format!(
                        "nessuna credenziale per {host}: docker login {host}"
                    )),
                ),
            }
            if mode == DockerMode::Push
                && t.error.is_none()
                && let Some(reference) = t.references.first().cloned()
            {
                match docker::image_exists(&reference).await {
                    Ok(true) => t.checks.push(check(
                        "image",
                        CheckStatus::Pass,
                        format!("{reference} presente in locale"),
                    )),
                    Ok(false) => fail_with(
                        &mut t.error,
                        &mut t.checks,
                        "image",
                        OpError::new(codes::DOCKER_IMAGE_NOT_FOUND).with_detail(reference),
                    ),
                    Err(reason) => t.checks.push(check(
                        "image",
                        CheckStatus::Warn,
                        format!("{reference}: non verificabile ({reason})"),
                    )),
                }
            }
        }
    }

    // Ordine delle build.
    let mut warnings = Vec::new();
    let mut needs: Vec<Vec<usize>> = vec![Vec::new(); drafts_t.len()];
    if mode.builds() {
        let nodes: Vec<DagNode> = drafts_t
            .iter()
            .map(|t| DagNode {
                compose: match &t.resolved.target.source {
                    DockerTargetSource::Compose { file, service } => {
                        Some((file.clone(), service.clone()))
                    }
                    _ => None,
                },
                depends_on: t.resolved.target.depends_on.clone(),
                repository: t.resolved.repository.clone(),
                from: t.from.clone(),
                label: label_of(&input.services[t.service], &t.resolved.target.name),
            })
            .collect();
        let (deps, cycle_warnings) = dependencies(&nodes);
        needs = deps;
        warnings.extend(cycle_warnings);
    }

    // Bozze dei servizi.
    let mut provides: HashMap<String, usize> = HashMap::new();
    let mut drafts = Vec::new();
    for (i, service) in input.services.iter().enumerate() {
        let mut draft = ServiceDraft::new(service);
        if let Some(disk) = disks.get(i) {
            draft.plan.current_branch.clone_from(&disk.branch);
            draft.plan.dirty = disk.repo_error.is_none().then_some(disk.dirty);
        }
        for c in &service_checks[i] {
            draft.check(&c.id, c.status, c.message.clone());
        }
        let mine: Vec<usize> = (0..drafts_t.len())
            .filter(|&k| drafts_t[k].service == i)
            .collect();
        let mut steps = Vec::new();
        let mut first_error = None;
        for &k in &mine {
            let t = &drafts_t[k];
            for c in &t.checks {
                draft.check(&c.id, c.status, c.message.clone());
            }
            if first_error.is_none() {
                first_error.clone_from(&t.error);
            }
            let after: Vec<String> = needs[k]
                .iter()
                .map(|&j| {
                    label_of(
                        &input.services[drafts_t[j].service],
                        &drafts_t[j].resolved.target.name,
                    )
                })
                .collect();
            draft.plan.images.push(PlannedImage {
                target: t.resolved.target.name.clone(),
                dockerfile: t.resolved.target.dockerfile.clone(),
                context: t.resolved.target.context.clone(),
                references: t.references.clone(),
                platforms: t.resolved.platforms.clone(),
                after,
            });
            let key = build_key(&service.id, &t.resolved.target.name);
            provides.insert(key.clone(), i);
            let label_suffix = if mine.len() > 1 || t.resolved.target.name != service.name {
                format!(" · {}", t.resolved.target.name)
            } else {
                String::new()
            };
            if mode.builds() {
                steps.push(PlannedStep {
                    label: format!("Build{label_suffix}"),
                    action: StepAction::DockerBuild {
                        project_id: project_of[i].clone().unwrap_or_default(),
                        target: t.resolved.target.name.clone(),
                        dockerfile: t.resolved.target.dockerfile.clone(),
                        context: t.resolved.target.context.clone(),
                        references: t.references.clone(),
                        platforms: t.resolved.platforms.clone(),
                        build_args: t
                            .resolved
                            .build_args
                            .iter()
                            .map(|a| StepBuildArg {
                                name: a.name.clone(),
                                value: if a.secret { None } else { a.value.clone() },
                                secret: a.secret,
                            })
                            .collect(),
                    },
                    after_previous: false,
                    key: Some(key.clone()),
                    needs: needs[k]
                        .iter()
                        .map(|&j| {
                            build_key(
                                &input.services[drafts_t[j].service].id,
                                &drafts_t[j].resolved.target.name,
                            )
                        })
                        .collect(),
                });
            }
            if mode.pushes() {
                steps.push(PlannedStep {
                    label: format!("Push{label_suffix}"),
                    action: StepAction::DockerPush {
                        target: t.resolved.target.name.clone(),
                        references: t.references.clone(),
                    },
                    after_previous: false,
                    key: None,
                    needs: if mode.builds() { vec![key] } else { Vec::new() },
                });
            }
        }
        let draft = if let Some(error) = &global_error {
            draft.fail("environment", error.clone())
        } else if mine.is_empty() {
            draft.check(
                "targets",
                CheckStatus::Warn,
                "nessuna immagine Docker (Dockerfile, compose o archimede.toml)",
            );
            draft.skip("nessuna immagine Docker da costruire")
        } else if let Some(error) = first_error {
            let mut draft = draft;
            draft.plan.outcome = super::model::PlannedOutcome::Fail { error };
            draft.steps.clear();
            draft
        } else {
            let images = draft.plan.images.len();
            let what = match mode {
                DockerMode::Build => "build",
                DockerMode::Push => "push",
                DockerMode::BuildPush => "build e push",
            };
            let description = if images == 1 {
                format!("{what} di {}", draft.plan.images[0].references.join(", "))
            } else {
                format!("{what} di {images} immagini")
            };
            draft.run(description, steps)
        };
        drafts.push(draft);
    }

    let global_block = global_error.map(|e| e.message);
    assemble(
        &input.operation,
        input.title,
        input.policy,
        drafts,
        global,
        warnings,
        provides,
        global_block,
    )
}
