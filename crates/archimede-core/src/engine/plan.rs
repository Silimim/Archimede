//! Pianificazione e controlli preliminari (§7, §8.2).
//!
//! Il preflight gira su **tutti** i servizi prima di eseguire qualsiasi cosa (principio 2,
//! §8.1): legge lo stato con gix (nessun processo, nessuna rete) e decide per ogni servizio
//! se verrà eseguito, se non c'è niente da fare, se va saltato per politica o se è
//! bloccato da un controllo. Lo stesso piano serve per l'anteprima nel dialog e, rifatto
//! al momento della conferma, per creare gli step del job.

use std::collections::HashMap;

use rayon::prelude::*;

use super::model::{
    CheckStatus, DirtyPolicy, ExecutionPolicy, JobPlan, MissingBranchPolicy, Operation,
    PlannedOutcome, PreflightCheck, RollbackTarget, ServicePlan, ServiceRef,
};
use super::steps::{StepAction, SwitchMode};
use crate::adapters::git::cli::{GitCli, stash_message};
use crate::adapters::git::inspect::{RepoInspection, inspect};
use crate::errors::git::validate_branch_name;
use crate::errors::{OpError, codes};

/// Uno step da creare per un servizio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedStep {
    /// Descrizione.
    pub label: String,
    /// Azione.
    pub action: StepAction,
    /// Dipende dallo step precedente dello stesso servizio.
    pub after_previous: bool,
    /// Nome con cui altri step possono dipendere da questo (es. `build:<servizio>/<target>`).
    pub key: Option<String>,
    /// Step (per nome) da cui dipende, anche di altri servizi.
    pub needs: Vec<String>,
}

/// Piano completo: anteprima e step per ogni servizio (nello stesso ordine).
#[derive(Debug, Clone)]
pub struct PlannedJob {
    /// Anteprima per la UI.
    pub plan: JobPlan,
    /// Step per servizio (vuoto se il servizio non viene eseguito).
    pub steps: Vec<Vec<PlannedStep>>,
    /// Nomi degli step dei servizi che non verranno eseguiti (bloccati, saltati), con
    /// l'indice del servizio: chi ne dipende viene saltato.
    pub provides: HashMap<String, usize>,
}

pub(crate) fn check(id: &str, status: CheckStatus, message: impl Into<String>) -> PreflightCheck {
    PreflightCheck {
        id: id.to_owned(),
        status,
        message: message.into(),
    }
}

pub(crate) struct ServiceDraft {
    pub plan: ServicePlan,
    pub steps: Vec<PlannedStep>,
}

impl ServiceDraft {
    pub(crate) fn new(service: &ServiceRef) -> Self {
        Self {
            plan: ServicePlan {
                service: service.clone(),
                current_branch: None,
                dirty: None,
                will_stash: false,
                checks: Vec::new(),
                images: Vec::new(),
                outcome: PlannedOutcome::Noop {
                    reason: String::new(),
                },
            },
            steps: Vec::new(),
        }
    }

    pub(crate) fn check(&mut self, id: &str, status: CheckStatus, message: impl Into<String>) {
        self.plan.checks.push(check(id, status, message));
    }

    pub(crate) fn fail(mut self, id: &str, error: OpError) -> Self {
        self.check(id, CheckStatus::Fail, error.message.clone());
        self.plan.outcome = PlannedOutcome::Fail { error };
        self.steps.clear();
        self
    }

    pub(crate) fn skip(mut self, reason: impl Into<String>) -> Self {
        self.plan.outcome = PlannedOutcome::Skip {
            reason: reason.into(),
        };
        self.steps.clear();
        self
    }

    pub(crate) fn noop(mut self, reason: impl Into<String>) -> Self {
        self.plan.outcome = PlannedOutcome::Noop {
            reason: reason.into(),
        };
        self.steps.clear();
        self
    }

    pub(crate) fn run(mut self, description: impl Into<String>, steps: Vec<PlannedStep>) -> Self {
        self.plan.outcome = PlannedOutcome::Run {
            description: description.into(),
        };
        self.steps = steps;
        self
    }
}

/// Controlli comuni: git presente, repository valido, operazione in corso, lock.
/// Restituisce l'ispezione oppure la bozza già fallita.
fn common_checks(
    mut draft: ServiceDraft,
    git: Result<&GitCli, &OpError>,
    needs_index: bool,
) -> Result<(ServiceDraft, RepoInspection), ServiceDraft> {
    match git {
        Ok(git) => draft.check("git", CheckStatus::Pass, git.describe()),
        Err(err) => return Err(draft.fail("git", err.clone())),
    }
    let repo = match inspect(std::path::Path::new(&draft.plan.service.path)) {
        Ok(repo) => repo,
        Err(message) => {
            return Err(draft.fail(
                "repo",
                OpError::new(codes::GIT_REPO_INVALID).with_detail(message),
            ));
        }
    };
    draft.check("repo", CheckStatus::Pass, "repository valido");
    draft.plan.current_branch = repo.branch.clone();
    draft.plan.dirty = repo.dirty.as_ref().ok().copied();
    if needs_index {
        if let Some(op) = repo.in_progress {
            return Err(draft.fail(
                "operation",
                OpError::new(codes::GIT_OPERATION_IN_PROGRESS)
                    .with_detail(format!("{} in corso", op.label())),
            ));
        }
        draft.check(
            "operation",
            CheckStatus::Pass,
            "nessuna operazione in corso",
        );
        if let Some((lock, _)) = &repo.index_lock {
            return Err(draft.fail(
                "lock",
                OpError::new(codes::GIT_INDEX_LOCKED).with_detail(lock.display().to_string()),
            ));
        }
        draft.check("lock", CheckStatus::Pass, "repository libero");
    }
    Ok((draft, repo))
}

/// Politica per il working tree sporco. `Ok(true)` = serve lo stash automatico.
fn dirty_check(
    draft: &mut ServiceDraft,
    repo: &RepoInspection,
    policy: DirtyPolicy,
    stash_allowed: bool,
) -> Result<bool, Outcome> {
    let dirty = match &repo.dirty {
        Ok(dirty) => *dirty,
        Err(message) => {
            draft.check(
                "worktree",
                CheckStatus::Warn,
                format!("modifiche non verificabili: {message}"),
            );
            return Ok(false);
        }
    };
    if !dirty {
        draft.check(
            "worktree",
            CheckStatus::Pass,
            "nessuna modifica non committata",
        );
        return Ok(false);
    }
    match policy {
        DirtyPolicy::Block => Err(Outcome::Fail(OpError::new(codes::GIT_DIRTY_WORKTREE))),
        DirtyPolicy::Stash if stash_allowed => {
            draft.check(
                "worktree",
                CheckStatus::Warn,
                "modifiche non committate: verranno messe da parte con uno stash automatico",
            );
            Ok(true)
        }
        DirtyPolicy::Stash => Err(Outcome::Fail(
            OpError::new(codes::GIT_DIRTY_WORKTREE)
                .with_detail("lo stash automatico non è disponibile per questa operazione"),
        )),
        DirtyPolicy::Skip => Err(Outcome::Skip(
            "modifiche non committate (politica: salta il servizio)".to_owned(),
        )),
        DirtyPolicy::Proceed => {
            draft.check(
                "worktree",
                CheckStatus::Warn,
                "modifiche non committate: git si fermerà se dovesse sovrascriverle",
            );
            Ok(false)
        }
    }
}

enum Outcome {
    Fail(OpError),
    Skip(String),
}

fn apply(draft: ServiceDraft, outcome: Outcome) -> ServiceDraft {
    match outcome {
        Outcome::Fail(error) => draft.fail("worktree", error),
        Outcome::Skip(reason) => {
            let mut draft = draft;
            draft.check("worktree", CheckStatus::Warn, reason.clone());
            draft.skip(reason)
        }
    }
}

fn plan_fetch(service: &ServiceRef, git: Result<&GitCli, &OpError>) -> ServiceDraft {
    let draft = ServiceDraft::new(service);
    let (mut draft, repo) = match common_checks(draft, git, false) {
        Ok(ok) => ok,
        Err(failed) => return failed,
    };
    if repo.remotes.is_empty() {
        draft.check("remote", CheckStatus::Warn, "nessun remote configurato");
        return draft.skip("nessun remote configurato");
    }
    draft.check("remote", CheckStatus::Pass, repo.remotes.join(", "));
    draft.run(
        "git fetch",
        vec![PlannedStep {
            label: "Fetch".into(),
            action: StepAction::GitFetch,
            after_previous: false,
            key: None,
            needs: Vec::new(),
        }],
    )
}

fn plan_pull(
    service: &ServiceRef,
    git: Result<&GitCli, &OpError>,
    dirty: DirtyPolicy,
) -> ServiceDraft {
    let draft = ServiceDraft::new(service);
    let (mut draft, repo) = match common_checks(draft, git, true) {
        Ok(ok) => ok,
        Err(failed) => return failed,
    };
    if repo.detached {
        draft.check(
            "upstream",
            CheckStatus::Warn,
            "HEAD staccato: nessun branch",
        );
        return draft.skip("HEAD staccato: non c'è un branch da aggiornare");
    }
    if repo.unborn {
        draft.check("upstream", CheckStatus::Warn, "branch senza commit");
        return draft.skip("il branch non ha ancora commit");
    }
    let Some(upstream) = repo.upstream.clone() else {
        draft.check("upstream", CheckStatus::Warn, "nessun upstream configurato");
        return draft.skip("il branch non ha un upstream: niente da aggiornare");
    };
    draft.check(
        "upstream",
        CheckStatus::Pass,
        format!("upstream {upstream}"),
    );
    if let Err(outcome) = dirty_check(&mut draft, &repo, dirty, false) {
        return apply(draft, outcome);
    }
    draft.run(
        format!("git pull --ff-only da {upstream}"),
        vec![PlannedStep {
            label: "Pull (fast-forward)".into(),
            action: StepAction::GitPull,
            after_previous: false,
            key: None,
            needs: Vec::new(),
        }],
    )
}

fn plan_switch(
    service: &ServiceRef,
    git: Result<&GitCli, &OpError>,
    branch: &str,
    missing: MissingBranchPolicy,
    dirty: DirtyPolicy,
    job_id: &str,
) -> ServiceDraft {
    let draft = ServiceDraft::new(service);
    if let Err(error) = validate_branch_name(branch) {
        return draft.fail("branch", error);
    }
    let (mut draft, repo) = match common_checks(draft, git, true) {
        Ok(ok) => ok,
        Err(failed) => return failed,
    };
    if repo.branch.as_deref() == Some(branch) {
        draft.check("branch", CheckStatus::Pass, format!("già su {branch}"));
        return draft.noop(format!("già su {branch}"));
    }
    let (mode, description) = if repo.has_local(branch) {
        draft.check(
            "branch",
            CheckStatus::Pass,
            format!("{branch} esiste in locale"),
        );
        (SwitchMode::Local, format!("git switch {branch}"))
    } else if let Some(remote) = repo.remote_with(branch) {
        draft.check(
            "branch",
            CheckStatus::Pass,
            format!("{branch} esiste su {remote}: verrà creato il branch locale che lo traccia"),
        );
        (
            SwitchMode::Track {
                remote: remote.to_owned(),
            },
            format!("crea {branch} che traccia {remote}/{branch}"),
        )
    } else {
        match missing {
            MissingBranchPolicy::Skip => {
                draft.check("branch", CheckStatus::Warn, format!("{branch} non esiste"));
                return draft.skip(format!("{branch} non esiste in questo servizio"));
            }
            MissingBranchPolicy::Abort => {
                return draft.fail(
                    "branch",
                    OpError::new(codes::GIT_BRANCH_NOT_FOUND)
                        .with_detail(format!("{branch} non esiste (politica: annulla tutto)")),
                );
            }
            MissingBranchPolicy::CreateFromDefault => match repo.default_branch.clone() {
                Some(start) if !start.starts_with('-') => {
                    draft.check(
                        "branch",
                        CheckStatus::Warn,
                        format!("{branch} non esiste: verrà creato da {start}"),
                    );
                    (
                        SwitchMode::Create {
                            start_point: start.clone(),
                        },
                        format!("crea {branch} da {start}"),
                    )
                }
                _ => {
                    return draft.fail(
                        "branch",
                        OpError::new(codes::GIT_BRANCH_NOT_FOUND)
                            .with_detail("nessun branch di default da cui crearlo"),
                    );
                }
            },
        }
    };
    let stash = match dirty_check(&mut draft, &repo, dirty, true) {
        Ok(stash) => stash,
        Err(outcome) => return apply(draft, outcome),
    };
    draft.plan.will_stash = stash;
    let description = if stash {
        format!("stash automatico, poi {description}")
    } else {
        description
    };
    draft.run(
        description,
        vec![PlannedStep {
            label: format!("Cambio branch → {branch}"),
            action: StepAction::GitSwitch {
                branch: branch.to_owned(),
                mode,
                stash: stash.then(|| stash_message(job_id)),
            },
            after_previous: false,
            key: None,
            needs: Vec::new(),
        }],
    )
}

fn plan_rollback(
    service: &ServiceRef,
    git: Result<&GitCli, &OpError>,
    target: Option<&RollbackTarget>,
    restore_only: bool,
) -> ServiceDraft {
    let draft = ServiceDraft::new(service);
    let Some(target) = target else {
        return draft.noop("niente da ripristinare");
    };
    let (mut draft, repo) = match common_checks(draft, git, true) {
        Ok(ok) => ok,
        Err(failed) => return failed,
    };
    let mut steps = Vec::new();
    let mut parts = Vec::new();
    if target.switch_back && !restore_only {
        let back = match (&target.branch, &target.head) {
            (Some(branch), _) if repo.branch.as_deref() == Some(branch) => None,
            (None, Some(head)) if repo.detached && repo.head.as_deref() == Some(head) => None,
            (Some(branch), _) => {
                if !repo.has_local(branch) {
                    return draft.fail(
                        "branch",
                        OpError::new(codes::GIT_BRANCH_NOT_FOUND)
                            .with_detail(format!("il branch di partenza {branch} non esiste più")),
                    );
                }
                Some((branch.clone(), SwitchMode::Local))
            }
            (None, Some(head)) => Some((
                head.chars().take(12).collect(),
                SwitchMode::Detach {
                    commit: head.clone(),
                },
            )),
            (None, None) => None,
        };
        match back {
            Some((branch, mode)) => {
                if let Err(outcome) = dirty_check(&mut draft, &repo, DirtyPolicy::Block, false) {
                    return apply(draft, outcome);
                }
                draft.check("branch", CheckStatus::Pass, format!("ritorno a {branch}"));
                parts.push(format!("git switch {branch}"));
                steps.push(PlannedStep {
                    label: format!("Ritorno a {branch}"),
                    action: StepAction::GitSwitch {
                        branch,
                        mode,
                        stash: None,
                    },
                    after_previous: false,
                    key: None,
                    needs: Vec::new(),
                });
            }
            None => draft.check("branch", CheckStatus::Pass, "già sul branch di partenza"),
        }
    }
    if let Some(message) = &target.stash {
        if repo.dirty.as_ref().is_ok_and(|d| *d) {
            draft.check(
                "worktree",
                CheckStatus::Warn,
                "modifiche non committate: lo stash potrebbe andare in conflitto (resterebbe conservato)",
            );
        }
        parts.push("ripristino dello stash automatico".to_owned());
        let after_previous = !steps.is_empty();
        steps.push(PlannedStep {
            label: "Ripristino stash".into(),
            action: StepAction::GitRestoreStash {
                message: message.clone(),
            },
            after_previous,
            key: None,
            needs: Vec::new(),
        });
    }
    if steps.is_empty() {
        return draft.noop("già nello stato di partenza");
    }
    draft.run(parts.join(", poi "), steps)
}

/// Pianifica un'operazione sui servizi indicati. `job_id` serve al messaggio degli stash
/// automatici (nell'anteprima è un segnaposto).
pub fn plan_operation(
    operation: &Operation,
    title: String,
    policy: ExecutionPolicy,
    services: &[ServiceRef],
    git: Result<&GitCli, &OpError>,
    job_id: &str,
) -> PlannedJob {
    let drafts: Vec<ServiceDraft> = services
        .par_iter()
        .map(|service| match operation {
            Operation::Fetch => plan_fetch(service, git),
            Operation::Pull { dirty } => plan_pull(service, git, *dirty),
            Operation::SwitchBranch {
                branch,
                missing,
                dirty,
                ..
            } => plan_switch(service, git, branch, *missing, *dirty, job_id),
            Operation::Rollback { targets, .. } => plan_rollback(
                service,
                git,
                targets.iter().find(|t| t.service_id == service.id),
                false,
            ),
            Operation::RestoreStashes { targets, .. } => plan_rollback(
                service,
                git,
                targets.iter().find(|t| t.service_id == service.id),
                true,
            ),
            Operation::Docker { .. } => {
                ServiceDraft::new(service).noop("pianificato dal preflight Docker")
            }
            Operation::Ai { .. } | Operation::AiDiscard { .. } => {
                ServiceDraft::new(service).noop("pianificato dal preflight AI")
            }
            Operation::GithubCi { import } => plan_github_ci(service, import),
        })
        .collect();
    assemble(
        operation,
        title,
        policy,
        drafts,
        Vec::new(),
        Vec::new(),
        HashMap::new(),
        None,
    )
}

/// Import di un run di CI fallito: nessun controllo sul repository locale (si legge solo
/// GitHub).
fn plan_github_ci(service: &ServiceRef, import: &super::model::CiImport) -> ServiceDraft {
    let workflows: Vec<String> = import
        .runs
        .iter()
        .map(|r| format!("{} #{}", r.workflow, r.number))
        .collect();
    ServiceDraft::new(service).run(
        format!("log dei job falliti di {}", workflows.join(", ")),
        vec![PlannedStep {
            label: format!("CI GitHub · {}", workflows.join(", ")),
            action: StepAction::GithubCi {
                import: Box::new(import.clone()),
            },
            after_previous: false,
            key: None,
            needs: Vec::new(),
        }],
    )
}

/// Piano finale dalle bozze dei servizi: conteggi, motivo del blocco, anteprima.
#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble(
    operation: &Operation,
    title: String,
    policy: ExecutionPolicy,
    drafts: Vec<ServiceDraft>,
    checks: Vec<PreflightCheck>,
    warnings: Vec<String>,
    provides: HashMap<String, usize>,
    global_block: Option<String>,
) -> PlannedJob {
    let runnable = drafts
        .iter()
        .filter(|d| matches!(d.plan.outcome, PlannedOutcome::Run { .. }))
        .count();
    let failing = drafts
        .iter()
        .filter(|d| matches!(d.plan.outcome, PlannedOutcome::Fail { .. }))
        .count();
    let abort_missing = matches!(
        operation,
        Operation::SwitchBranch {
            missing: MissingBranchPolicy::Abort,
            ..
        }
    ) && drafts.iter().any(|d| {
        matches!(&d.plan.outcome, PlannedOutcome::Fail { error } if error.code == codes::GIT_BRANCH_NOT_FOUND)
    });
    let blocked = if let Some(reason) = global_block {
        Some(reason)
    } else if abort_missing {
        Some("il branch non esiste in tutti i servizi e la politica è «annulla tutto»".to_owned())
    } else if failing > 0 && policy != ExecutionPolicy::ContinueOnError {
        Some(format!(
            "{failing} {} non {} i controlli preliminari: con questa politica non si tocca nulla",
            if failing == 1 { "servizio" } else { "servizi" },
            if failing == 1 { "supera" } else { "superano" },
        ))
    } else if runnable == 0 {
        Some("nessun servizio da eseguire".to_owned())
    } else {
        None
    };

    let (plans, steps): (Vec<ServicePlan>, Vec<Vec<PlannedStep>>) =
        drafts.into_iter().map(|d| (d.plan, d.steps)).unzip();
    PlannedJob {
        plan: JobPlan {
            kind: operation.kind(),
            title,
            policy,
            services: plans,
            checks,
            warnings,
            runnable: u32::try_from(runnable).unwrap_or(u32::MAX),
            blocked,
        },
        steps,
        provides,
    }
}
