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
    CheckStatus, CommitOptions, DirtyPolicy, ExecutionPolicy, JobPlan, MissingBranchPolicy,
    Operation, PlannedCommit, PlannedOutcome, PreflightCheck, RollbackTarget, ServicePlan,
    ServiceRef,
};
use super::steps::{StepAction, SwitchMode};
use crate::adapters::git::cli::{GitCli, stash_message};
use crate::adapters::git::inspect::{RepoInspection, inspect, working_changes};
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
                commit: None,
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
    job_id: &str,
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
    let stash = match dirty_check(&mut draft, &repo, dirty, true) {
        Ok(stash) => stash,
        Err(outcome) => return apply(draft, outcome),
    };
    draft.plan.will_stash = stash;
    let description = if stash {
        format!("stash automatico, git pull --ff-only da {upstream}, poi ripristino dello stash")
    } else {
        format!("git pull --ff-only da {upstream}")
    };
    draft.run(
        description,
        vec![PlannedStep {
            label: "Pull (fast-forward)".into(),
            action: StepAction::GitPull {
                stash: stash.then(|| stash_message(job_id)),
            },
            after_previous: false,
            key: None,
            needs: Vec::new(),
        }],
    )
}

/// `origin/feature/x` → (`origin`, `feature/x`): il remote più lungo che fa da prefisso
/// (anche i nomi dei remote possono contenere `/`).
fn split_upstream<'a>(upstream: &'a str, remotes: &'a [String]) -> Option<(&'a str, &'a str)> {
    remotes
        .iter()
        .filter(|r| {
            upstream.len() > r.len() + 1
                && upstream.starts_with(r.as_str())
                && upstream.as_bytes()[r.len()] == b'/'
        })
        .max_by_key(|r| r.len())
        .map(|r| (r.as_str(), &upstream[r.len() + 1..]))
}

/// Remote su cui pubblicare un branch senza upstream: `origin`, oppure l'unico remote.
fn default_remote(remotes: &[String]) -> Option<&str> {
    if remotes.iter().any(|r| r == "origin") {
        Some("origin")
    } else if remotes.len() == 1 {
        remotes.first().map(String::as_str)
    } else {
        None
    }
}

/// Elenco breve di file per i controlli (`a.txt, b.txt e altri 3`).
fn file_list(files: &[String]) -> String {
    const SHOWN: usize = 4;
    let head = files
        .iter()
        .take(SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    match files.len().saturating_sub(SHOWN) {
        0 => head,
        rest => format!("{head} e altri {rest}"),
    }
}

/// Commit da creare prima del push: `Ok(None)` se non c'è niente da committare.
fn plan_commit(
    draft: &mut ServiceDraft,
    service: &ServiceRef,
    commit: &CommitOptions,
    branch: &str,
) -> Result<Option<PlannedStep>, OpError> {
    let changes = match working_changes(std::path::Path::new(&service.path)) {
        Ok(changes) => changes,
        Err(message) => {
            return Err(OpError::new(codes::GIT_REPO_INVALID)
                .with_detail(format!("modifiche non leggibili: {message}")));
        }
    };
    if !commit.include_untracked && !changes.untracked.is_empty() {
        draft.check(
            "untracked",
            CheckStatus::Warn,
            format!(
                "file non tracciati esclusi dal commit: {}",
                file_list(&changes.untracked)
            ),
        );
    }
    if changes.is_empty(commit.include_untracked) {
        draft.check("commit", CheckStatus::Pass, "niente da committare");
        return Ok(None);
    }
    let mut files = changes.tracked.clone();
    if commit.include_untracked {
        files.extend(changes.untracked.iter().cloned());
    }
    files.sort();
    let to_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    draft.plan.commit = Some(PlannedCommit {
        total: to_u32(files.len()),
        files: files.iter().take(50).cloned().collect(),
        untracked_excluded: if commit.include_untracked {
            0
        } else {
            to_u32(changes.untracked.len())
        },
    });
    let Some(message) = commit.message_for(&service.id) else {
        return Err(OpError::new(codes::GIT_COMMIT_MESSAGE_MISSING));
    };
    if commit.include_untracked && !changes.untracked.is_empty() {
        draft.check(
            "untracked",
            CheckStatus::Warn,
            format!(
                "file non tracciati inclusi nel commit: {}",
                file_list(&changes.untracked)
            ),
        );
    }
    draft.check(
        "commit",
        CheckStatus::Pass,
        format!("{} file da committare: {}", files.len(), file_list(&files)),
    );
    Ok(Some(PlannedStep {
        label: "Commit".into(),
        action: StepAction::GitCommit {
            message: message.to_owned(),
            include_untracked: commit.include_untracked,
            branch: Some(branch.to_owned()),
        },
        after_previous: false,
        key: None,
        needs: Vec::new(),
    }))
}

fn plan_push(
    service: &ServiceRef,
    git: Result<&GitCli, &OpError>,
    set_upstream: bool,
    commit: Option<&CommitOptions>,
) -> ServiceDraft {
    let draft = ServiceDraft::new(service);
    // Il commit scrive l'index: servono anche i controlli su lock e operazioni in corso.
    let (mut draft, repo) = match common_checks(draft, git, commit.is_some()) {
        Ok(ok) => ok,
        Err(failed) => return failed,
    };
    if repo.detached {
        draft.check(
            "upstream",
            CheckStatus::Warn,
            "HEAD staccato: nessun branch",
        );
        return draft.skip("HEAD staccato: non c'è un branch da pubblicare");
    }
    let Some(branch) = repo.branch.clone().filter(|_| !repo.unborn) else {
        draft.check("upstream", CheckStatus::Warn, "branch senza commit");
        return draft.skip("il branch non ha ancora commit");
    };
    let (remote, remote_branch, set) = match repo.upstream.as_deref() {
        Some(upstream) => match split_upstream(upstream, &repo.remotes) {
            Some((remote, remote_branch)) => {
                draft.check(
                    "upstream",
                    CheckStatus::Pass,
                    format!("upstream {upstream}"),
                );
                (remote.to_owned(), remote_branch.to_owned(), false)
            }
            None => {
                draft.check(
                    "upstream",
                    CheckStatus::Warn,
                    format!("l'upstream {upstream} non corrisponde a un remote configurato"),
                );
                return draft.skip(format!("upstream {upstream} non su un remote noto"));
            }
        },
        None if set_upstream => {
            match default_remote(&repo.remotes) {
                Some(remote) => {
                    draft.check(
                    "upstream",
                    CheckStatus::Warn,
                    format!("nessun upstream: verrà creato {remote}/{branch} e impostato come upstream"),
                );
                    (remote.to_owned(), branch.clone(), true)
                }
                None if repo.remotes.is_empty() => {
                    draft.check("remote", CheckStatus::Warn, "nessun remote configurato");
                    return draft.skip("nessun remote configurato");
                }
                None => {
                    draft.check(
                        "remote",
                        CheckStatus::Warn,
                        format!("più remote ({}) e nessun «origin»", repo.remotes.join(", ")),
                    );
                    return draft.skip("più remote e nessun «origin»: imposta l'upstream a mano");
                }
            }
        }
        None => {
            draft.check("upstream", CheckStatus::Warn, "nessun upstream configurato");
            return draft.skip(
                "il branch non ha un upstream (attiva «imposta l'upstream» per pubblicarlo)",
            );
        }
    };
    if let Err(error) = validate_branch_name(&remote_branch) {
        return draft.fail("upstream", error);
    }
    if remote.starts_with('-') {
        return draft.fail(
            "remote",
            OpError::new(codes::GIT_REMOTE_NOT_FOUND)
                .with_detail(format!("nome del remote non ammesso: «{remote}»")),
        );
    }
    let commit_step = match commit {
        Some(commit) => match plan_commit(&mut draft, service, commit, &branch) {
            Ok(step) => step,
            Err(error) => return draft.fail("commit", error),
        },
        None => None,
    };
    if set {
        // Nessun upstream, ma il branch di destinazione può esistere già sul remote (dati
        // dell'ultimo fetch): se ha commit che non hai il push sarebbe rifiutato, e il
        // commit resterebbe solo in locale.
        let destination = format!("refs/remotes/{remote}/{remote_branch}");
        match crate::adapters::git::ahead_behind_ref(
            std::path::Path::new(&service.path),
            &destination,
        ) {
            Ok(Some((_, behind))) if behind > 0 => {
                return draft.fail(
                    "commits",
                    OpError::new(codes::GIT_PUSH_REJECTED).with_detail(format!(
                        "{remote}/{remote_branch} esiste già e ha {behind} commit che non hai (dati dell'ultimo fetch): fai prima il pull"
                    )),
                );
            }
            Ok(Some((ahead, _))) => draft.check(
                "commits",
                CheckStatus::Pass,
                format!(
                    "{remote}/{remote_branch} esiste già: {} commit da pubblicare",
                    ahead + u32::from(commit_step.is_some())
                ),
            ),
            Ok(None) => {}
            Err(_) => draft.check(
                "commits",
                CheckStatus::Warn,
                "commit da pubblicare non calcolabili: decide git",
            ),
        }
    } else {
        // Commit da pubblicare, con i soli dati locali (aggiornati all'ultimo fetch).
        let counts = crate::adapters::git::read_status(std::path::Path::new(&service.path))
            .ok()
            .and_then(|r| r.status.ahead.zip(r.status.behind));
        match counts {
            Some((0, behind)) if commit_step.is_some() && behind > 0 => {
                return draft.fail(
                    "commits",
                    OpError::new(codes::GIT_PUSH_REJECTED).with_detail(format!(
                        "il remote ha {behind} commit che non hai (dati dell'ultimo fetch): fai prima il pull, poi committa e pubblica"
                    )),
                );
            }
            Some((0, _)) if commit_step.is_some() => draft.check(
                "commits",
                CheckStatus::Pass,
                "1 commit da pubblicare (quello nuovo)",
            ),
            Some((0, 0)) => {
                draft.check("commits", CheckStatus::Pass, "allineato all'upstream");
                return draft.noop(format!(
                    "niente da pubblicare: già allineato a {remote}/{remote_branch}"
                ));
            }
            Some((0, behind)) => {
                draft.check(
                    "commits",
                    CheckStatus::Pass,
                    format!("nessun commit locale; il remote è avanti di {behind}"),
                );
                return draft.noop("niente da pubblicare (il remote è avanti: fai il pull)");
            }
            Some((ahead, behind)) if behind > 0 => {
                return draft.fail(
                    "commits",
                    OpError::new(codes::GIT_PUSH_REJECTED).with_detail(format!(
                        "{ahead} commit locali, ma il remote ne ha {behind} che non hai (dati dell'ultimo fetch): fai prima il pull"
                    )),
                );
            }
            Some((ahead, _)) => draft.check(
                "commits",
                CheckStatus::Pass,
                if commit_step.is_some() {
                    format!("{} commit da pubblicare (compreso quello nuovo)", ahead + 1)
                } else {
                    format!("{ahead} commit da pubblicare")
                },
            ),
            None => draft.check(
                "commits",
                CheckStatus::Warn,
                "commit da pubblicare non calcolabili: decide git",
            ),
        }
    }
    if commit.is_none() && repo.dirty.as_ref().is_ok_and(|d| *d) {
        draft.check(
            "worktree",
            CheckStatus::Warn,
            "modifiche non committate: non vengono pubblicate (solo i commit)",
        );
    }
    let push_description = if set {
        format!("git push --set-upstream {remote} {branch}")
    } else {
        format!("git push {remote} {branch} → {remote_branch}")
    };
    let mut steps = Vec::with_capacity(2);
    let description = match commit_step {
        Some(step) => {
            let subject = match &step.action {
                StepAction::GitCommit { message, .. } => {
                    message.lines().next().unwrap_or_default().to_owned()
                }
                _ => String::new(),
            };
            steps.push(step);
            format!("commit «{subject}», poi {push_description}")
        }
        None => push_description,
    };
    // Il push parte solo se il commit (quando c'è) è riuscito.
    let after_previous = !steps.is_empty();
    steps.push(PlannedStep {
        label: "Push".into(),
        action: StepAction::GitPush {
            source: Some(branch.clone()),
            remote,
            branch: remote_branch,
            set_upstream: set,
        },
        after_previous,
        key: None,
        needs: Vec::new(),
    });
    draft.run(description, steps)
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
            Operation::Pull { dirty } => plan_pull(service, git, *dirty, job_id),
            Operation::Push {
                set_upstream,
                commit,
            } => plan_push(service, git, *set_upstream, commit.as_ref()),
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
