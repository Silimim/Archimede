//! Richieste AI (§9.2) risolte in operazioni, e loro preflight (§8.2: `agy` presente e
//! autenticato; per il fix anche repository libero e working tree pulito o stash
//! confermato).

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use super::ai_session::{self, AiJobSpec, AiSession, AiSource, FixState};
use super::model::{
    CheckStatus, DirtyPolicy, ExecutionPolicy, JobRequest, Operation, PreflightCheck, ServiceRef,
    StepStatus,
};
use super::plan::{PlannedJob, PlannedStep, ServiceDraft, assemble, check};
use super::runner::lock;
use super::steps::StepAction;
use super::{Engine, Resolved};
use crate::adapters::ai::{AiMode, AiOptions};
use crate::adapters::git::inspect::{RepoInspection, inspect};
use crate::errors::git::validate_branch_name;
use crate::errors::{OpError, codes};
use crate::{Error, Result};

/// Nome del branch di fix di un job.
pub fn fix_branch(job_id: &str) -> String {
    format!("archimede/fix-{job_id}")
}

/// Messaggio dello stash automatico di un fix.
pub fn fix_stash_message(job_id: &str) -> String {
    format!("archimede:ai:{job_id}")
}

impl Engine {
    /// Una sessione dal journal.
    pub(super) fn load_session(&self, id: &str) -> Result<AiSession> {
        let db = lock(&self.inner.db);
        ai_session::load(db.connection(), id)
    }

    /// L'errore di uno step fallito, da analizzare.
    fn ai_source(&self, job_id: &str, step_id: &str) -> Result<AiSource> {
        let job = self.source_job(job_id)?;
        let step = job.step(step_id).ok_or_else(|| {
            Error::not_found("STEP_NOT_FOUND", format!("step {step_id} non trovato"))
        })?;
        let error = step
            .error
            .as_ref()
            .filter(|_| step.status == StepStatus::Failed)
            .ok_or_else(|| Error::invalid("NOTHING_TO_ANALYZE", "lo step non è fallito"))?;
        Ok(AiSource {
            job_id: job.id.clone(),
            step_id: step.id.clone(),
            attempt: step.attempts.max(1),
            service: step.service.clone(),
            code: error.code.clone(),
            message: error.message.clone(),
            job_title: job.title.clone(),
        })
    }

    /// Le richieste AI in operazione, titolo e servizi.
    pub(super) fn resolve_ai(&self, request: &JobRequest) -> Result<Resolved> {
        let spec = |mode, sources: Vec<AiSource>, project: String, options: &AiOptions| AiJobSpec {
            mode,
            sources,
            project,
            options: options.clone(),
            parent_id: None,
            feedback: None,
            conversation: None,
            diagnosis: None,
            continue_fix: None,
            dirty: DirtyPolicy::Block,
        };
        let resolved = |spec: AiJobSpec, title: String, node_id: Option<String>| {
            let mut services: Vec<ServiceRef> = Vec::new();
            for source in &spec.sources {
                if !services.iter().any(|s| s.id == source.service.id) {
                    services.push(source.service.clone());
                }
            }
            Resolved {
                operation: Operation::Ai {
                    spec: Box::new(spec),
                },
                title,
                policy: ExecutionPolicy::ContinueOnError,
                node_id,
                parent_id: None,
                services,
            }
        };
        match request {
            JobRequest::AiAnalyze {
                job_id,
                step_id,
                options,
            } => {
                let source = self.ai_source(job_id, step_id)?;
                let title = format!(
                    "Analisi AI · {}/{}",
                    source.service.project, source.service.name
                );
                let node = Some(source.service.id.clone());
                let project = source.service.project.clone();
                Ok(resolved(
                    spec(AiMode::Analyze, vec![source], project, options),
                    title,
                    node,
                ))
            }
            JobRequest::AiAnalyzeNode { node_id, options } => {
                let node = self.node(node_id)?;
                let open: Vec<(String, String)> = {
                    let errors = lock(&self.inner.open_errors);
                    node.services
                        .iter()
                        .flat_map(|s| errors.get(&s.id).into_iter().flatten())
                        .map(|e| (e.job_id.clone(), e.step_id.clone()))
                        .collect()
                };
                let sources: Vec<AiSource> = open
                    .iter()
                    .filter_map(|(job, step)| self.ai_source(job, step).ok())
                    .collect();
                match sources.len() {
                    0 => Err(Error::invalid(
                        "NOTHING_TO_ANALYZE",
                        "nessun errore aperto da analizzare",
                    )),
                    1 => {
                        let source = &sources[0];
                        self.resolve_ai(&JobRequest::AiAnalyze {
                            job_id: source.job_id.clone(),
                            step_id: source.step_id.clone(),
                            options: options.clone(),
                        })
                    }
                    n => {
                        let projects: BTreeSet<&str> =
                            sources.iter().map(|s| s.service.project.as_str()).collect();
                        let project = if projects.len() == 1 {
                            sources[0].service.project.clone()
                        } else {
                            node.label.clone()
                        };
                        let title = format!("Analisi AI di progetto · {} ({n} errori)", node.label);
                        Ok(resolved(
                            spec(AiMode::Analyze, sources, project, options),
                            title,
                            Some(node_id.clone()),
                        ))
                    }
                }
            }
            JobRequest::AiFix {
                session_id,
                dirty,
                options,
            } => {
                let session = self.load_session(session_id)?;
                let [service] = session.services.as_slice() else {
                    return Err(Error::invalid(
                        "AI_FIX_MULTI_SERVICE",
                        "il fix si propone per un servizio alla volta: analizza il singolo servizio",
                    ));
                };
                self.ensure_no_pending_fix(&service.id)?;
                let mut spec = spec(
                    AiMode::Fix,
                    session.sources.clone(),
                    session.project.clone(),
                    options,
                );
                spec.parent_id = Some(session.id.clone());
                spec.diagnosis.clone_from(&session.diagnosis);
                spec.dirty = *dirty;
                let title = format!("Fix AI · {}/{}", service.project, service.name);
                Ok(resolved(spec, title, Some(service.id.clone())))
            }
            JobRequest::AiIterate {
                session_id,
                feedback,
                options,
            } => {
                let session = self.load_session(session_id)?;
                let (Some(fix), Some(conversation)) = (
                    session
                        .fix
                        .clone()
                        .filter(|f| f.state == FixState::Proposed),
                    session.conversation_id.clone(),
                ) else {
                    return Err(Error::invalid(
                        "AI_ITERATE_UNAVAILABLE",
                        "si può iterare solo su un fix proposto e non ancora deciso",
                    ));
                };
                let mut spec = spec(
                    AiMode::Fix,
                    session.sources.clone(),
                    session.project.clone(),
                    options,
                );
                spec.parent_id = Some(session.id.clone());
                spec.feedback = Some(feedback.trim().to_owned());
                spec.conversation = Some(conversation);
                let title = format!(
                    "Fix AI (iterazione) · {}/{}",
                    fix.service.project, fix.service.name
                );
                let node = Some(fix.service.id.clone());
                spec.continue_fix = Some(fix);
                Ok(resolved(spec, title, node))
            }
            JobRequest::AiDiscard { session_id } => {
                let session = self.load_session(session_id)?;
                let fix = session
                    .fix
                    .filter(|f| f.state == FixState::Proposed)
                    .ok_or_else(|| {
                        Error::invalid(
                            "AI_FIX_NOT_PENDING",
                            "nessun fix da scartare in questa sessione",
                        )
                    })?;
                Ok(Resolved {
                    operation: Operation::AiDiscard {
                        session_id: session_id.clone(),
                    },
                    title: format!(
                        "Scarta fix AI · {}/{}",
                        fix.service.project, fix.service.name
                    ),
                    policy: ExecutionPolicy::ContinueOnError,
                    node_id: Some(fix.service.id.clone()),
                    parent_id: None,
                    services: vec![fix.service],
                })
            }
            _ => Err(Error::invalid("INTERNAL_UNKNOWN", "richiesta non AI")),
        }
    }

    /// Un solo fix in attesa di decisione per servizio: il repository è sul suo branch.
    fn ensure_no_pending_fix(&self, service_id: &str) -> Result<()> {
        let sessions = {
            let db = lock(&self.inner.db);
            ai_session::list(db.connection(), 200)?
        };
        if sessions
            .iter()
            .any(|s| s.fix_pending() && s.fix.as_ref().is_some_and(|f| f.service.id == service_id))
        {
            return Err(Error::invalid(
                "AI_FIX_PENDING",
                "c'è già un fix da accettare o scartare per questo servizio",
            ));
        }
        Ok(())
    }

    /// Preflight delle operazioni AI.
    pub(super) async fn preflight_ai(
        &self,
        resolved: &Resolved,
        job_id: &str,
    ) -> Result<PlannedJob> {
        let mut checks: Vec<PreflightCheck> = Vec::new();
        let mut block: Option<String> = None;
        if let Operation::Ai { .. } = resolved.operation {
            let health = self.ai_health_for_preflight().await;
            match &health.error {
                Some(err) if !health.ready() || !health.installed => {
                    checks.push(check("ai", CheckStatus::Fail, err.message.clone()));
                    block = Some(format!("{}: {}. {}", err.code, err.message, err.suggestion));
                }
                _ => {
                    let version = health
                        .version
                        .clone()
                        .unwrap_or_else(|| "versione sconosciuta".into());
                    let auth = match health.authenticated {
                        Some(true) => "autenticato",
                        Some(false) => "non autenticato",
                        None => "autenticazione non verificabile",
                    };
                    checks.push(check(
                        "ai",
                        CheckStatus::Pass,
                        format!("{} {version} · {auth}", health.provider),
                    ));
                }
            }
        }
        let operation = resolved.operation.clone();
        let services = resolved.services.clone();
        let session = match &operation {
            Operation::AiDiscard { session_id } => Some(self.load_session(session_id)?),
            _ => None,
        };
        let job_id = job_id.to_owned();
        let title = resolved.title.clone();
        let policy = resolved.policy;
        let drafts = tokio::task::spawn_blocking(move || {
            let Some(primary) = services.first() else {
                return Vec::new();
            };
            vec![match &operation {
                Operation::Ai { spec } => plan_session(primary, spec, &job_id),
                Operation::AiDiscard { .. } => plan_discard(primary, session.as_ref()),
                _ => ServiceDraft::new(primary).noop("non AI"),
            }]
        })
        .await
        .map_err(|e| Error::invalid("INTERNAL_PANIC", e.to_string()))?;
        Ok(assemble(
            &resolved.operation,
            title,
            policy,
            drafts,
            checks,
            Vec::new(),
            HashMap::new(),
            block,
        ))
    }
}

fn repo_of(
    draft: ServiceDraft,
) -> std::result::Result<(ServiceDraft, RepoInspection), ServiceDraft> {
    match inspect(Path::new(&draft.plan.service.path)) {
        Ok(repo) => {
            let mut draft = draft;
            draft.check("repo", CheckStatus::Pass, "repository valido");
            draft.plan.current_branch = repo.branch.clone();
            draft.plan.dirty = repo.dirty.as_ref().ok().copied();
            Ok((draft, repo))
        }
        Err(message) => Err(draft.fail(
            "repo",
            OpError::new(codes::GIT_REPO_INVALID).with_detail(message),
        )),
    }
}

fn repo_free(draft: &mut ServiceDraft, repo: &RepoInspection) -> std::result::Result<(), OpError> {
    if let Some(op) = repo.in_progress {
        return Err(OpError::new(codes::GIT_OPERATION_IN_PROGRESS)
            .with_detail(format!("{} in corso", op.label())));
    }
    if let Some((lock, _)) = &repo.index_lock {
        return Err(OpError::new(codes::GIT_INDEX_LOCKED).with_detail(lock.display().to_string()));
    }
    draft.check("operation", CheckStatus::Pass, "repository libero");
    Ok(())
}

fn session_step(spec: &AiJobSpec) -> PlannedStep {
    let mut services: Vec<String> = Vec::new();
    for source in &spec.sources {
        if !services.contains(&source.service.id) {
            services.push(source.service.id.clone());
        }
    }
    let label = match (spec.mode, spec.sources.len(), &spec.continue_fix) {
        (AiMode::Analyze, 1, _) => "Analisi AI".to_owned(),
        (AiMode::Analyze, n, _) => format!("Analisi AI di {n} errori"),
        (AiMode::Fix, _, None) => "Fix AI".to_owned(),
        (AiMode::Fix, _, Some(_)) => "Fix AI (iterazione)".to_owned(),
    };
    PlannedStep {
        label,
        action: StepAction::AiSession {
            mode: spec.mode,
            services,
        },
        after_previous: false,
        key: None,
        needs: Vec::new(),
    }
}

fn plan_session(service: &ServiceRef, spec: &AiJobSpec, job_id: &str) -> ServiceDraft {
    let draft = ServiceDraft::new(service);
    let (mut draft, repo) = match repo_of(draft) {
        Ok(ok) => ok,
        Err(failed) => return failed,
    };
    if spec.mode == AiMode::Analyze {
        let description = if spec.sources.len() == 1 {
            "analisi in sola lettura: nessuna modifica ai file".to_owned()
        } else {
            format!(
                "analisi in sola lettura di {} errori in una sessione",
                spec.sources.len()
            )
        };
        return draft.run(description, vec![session_step(spec)]);
    }
    if let Err(err) = repo_free(&mut draft, &repo) {
        return draft.fail("operation", err);
    }
    let dirty = repo.dirty.as_ref().ok().copied().unwrap_or(false);
    let description = match &spec.continue_fix {
        Some(fix) => {
            if !repo.has_local(&fix.branch) {
                return draft.fail(
                    "branch",
                    OpError::new(codes::GIT_BRANCH_NOT_FOUND)
                        .with_detail(format!("il branch di fix {} non esiste più", fix.branch)),
                );
            }
            if repo.branch.as_deref() != Some(fix.branch.as_str()) {
                if dirty {
                    return draft.fail(
                        "worktree",
                        OpError::new(codes::GIT_DIRTY_WORKTREE)
                            .with_detail("modifiche non committate: per tornare sul branch di fix il working tree deve essere pulito"),
                    );
                }
                draft.check(
                    "branch",
                    CheckStatus::Warn,
                    format!("il repository tornerà sul branch {}", fix.branch),
                );
            } else if dirty {
                return draft.fail(
                    "worktree",
                    OpError::new(codes::GIT_DIRTY_WORKTREE)
                        .with_detail("modifiche non committate sul branch di fix: committale o annullale prima di iterare"),
                );
            } else {
                draft.check(
                    "branch",
                    CheckStatus::Pass,
                    format!("sul branch {}", fix.branch),
                );
            }
            format!("nuova iterazione sul branch {}", fix.branch)
        }
        None => {
            let branch = fix_branch(job_id);
            if job_id != "<jobId>"
                && let Err(err) = validate_branch_name(&branch)
            {
                return draft.fail("branch", err);
            }
            if repo.unborn || repo.head.is_none() {
                return draft.fail(
                    "branch",
                    OpError::new(codes::GIT_REPO_INVALID)
                        .with_detail("il repository non ha commit"),
                );
            }
            if dirty {
                match spec.dirty {
                    DirtyPolicy::Stash => {
                        draft.check(
                            "worktree",
                            CheckStatus::Warn,
                            "modifiche non committate: verranno messe da parte con uno stash automatico e ripristinate scartando il fix",
                        );
                        draft.plan.will_stash = true;
                    }
                    _ => {
                        return draft.fail(
                            "worktree",
                            OpError::new(codes::GIT_DIRTY_WORKTREE)
                                .with_detail("il fix parte da un working tree pulito: conferma lo stash automatico"),
                        );
                    }
                }
            } else {
                draft.check(
                    "worktree",
                    CheckStatus::Pass,
                    "nessuna modifica non committata",
                );
            }
            let from = repo
                .branch
                .clone()
                .unwrap_or_else(|| "HEAD staccato".into());
            format!("fix sul nuovo branch {branch} (da {from}); nessun push")
        }
    };
    draft.run(description, vec![session_step(spec)])
}

fn plan_discard(service: &ServiceRef, session: Option<&AiSession>) -> ServiceDraft {
    let draft = ServiceDraft::new(service);
    let Some(fix) = session.and_then(|s| s.fix.as_ref()) else {
        return draft.fail(
            "fix",
            OpError::new(codes::AI_FIX_INVALID).with_detail("nessun fix"),
        );
    };
    let (mut draft, repo) = match repo_of(draft) {
        Ok(ok) => ok,
        Err(failed) => return failed,
    };
    if let Err(err) = repo_free(&mut draft, &repo) {
        return draft.fail("operation", err);
    }
    let on_fix = repo.branch.as_deref() == Some(fix.branch.as_str());
    if on_fix && repo.dirty.as_ref().ok().copied().unwrap_or(false) {
        return draft.fail(
            "worktree",
            OpError::new(codes::GIT_DIRTY_WORKTREE)
                .with_detail("modifiche non committate sul branch di fix: committale o annullale prima di scartare"),
        );
    }
    let back = fix
        .base_branch
        .clone()
        .unwrap_or_else(|| fix.base_head.chars().take(7).collect());
    let mut parts = Vec::new();
    if on_fix {
        parts.push(format!("torna a {back}"));
    }
    if repo.has_local(&fix.branch) {
        parts.push(format!("elimina {}", fix.branch));
    }
    if let Some(stash) = &fix.stash {
        parts.push(format!("ripristina lo stash «{stash}»"));
    }
    if parts.is_empty() {
        return draft.run("branch di fix già eliminato", vec![discard_step(session)]);
    }
    draft.run(parts.join(", "), vec![discard_step(session)])
}

fn discard_step(session: Option<&AiSession>) -> PlannedStep {
    PlannedStep {
        label: "Scarta fix".into(),
        action: StepAction::AiDiscard {
            session_id: session.map(|s| s.id.clone()).unwrap_or_default(),
        },
        after_previous: false,
        key: None,
        needs: Vec::new(),
    }
}
