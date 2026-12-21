//! Esecuzione degli step git (§7.1, §7.2) con la CLI `git`.
//!
//! - fetch: `git fetch`;
//! - pull: `git pull --no-rebase --ff-only` (divergenza → `GIT_NOT_FAST_FORWARD`, nessuna
//!   modifica), con stash automatico facoltativo: le modifiche vengono messe da parte prima
//!   del pull e ripristinate subito dopo, anche se il pull fallisce; se il ripristino va in
//!   conflitto lo stash resta conservato (`GIT_STASH_CONFLICT`, ripristinabile dal report);
//! - commit (prima del push, se richiesto): `git add -A` (o `-u` senza i file non
//!   tracciati) e `git commit -m <messaggio>`, con gli hook del repository attivi (rifiuto
//!   di un hook → `GIT_COMMIT_FAILED`, identità mancante → `GIT_IDENTITY_MISSING`);
//! - push: `git push -- <remote> refs/heads/<locale>:refs/heads/<branch>` (il branch
//!   locale visto dal preflight, non HEAD), mai forzato (rifiuto →
//!   `GIT_PUSH_REJECTED` o `GIT_PUSH_DECLINED`, nessuna modifica);
//! - cambio branch: branch di partenza registrato **prima** di toccare qualcosa, stash
//!   automatico facoltativo, `git switch`; se il cambio fallisce e lo stash era stato
//!   creato, lo stash viene riapplicato subito (il servizio torna com'era);
//! - ripristino stash: `git stash pop` dello stash con il messaggio del job.
//!
//! I nomi di branch sono validati in pianificazione e passati dopo `--` dove git lo
//! permette (§13).

use std::path::PathBuf;

use super::runner::StepContext;
use super::steps::{StepAction, SwitchMode};
use crate::adapters::git::cli::find_stash;
use crate::adapters::git::inspect::{self, RepoInspection};
use crate::errors::git::{GitOp, classify, validate_branch_name};
use crate::errors::{OpError, codes};
use crate::process::ProcessOutput;

/// Esegue uno step git. `Ok` porta un'eventuale nota sull'esito.
pub(crate) async fn execute(
    ctx: &StepContext,
    action: &StepAction,
) -> Result<Option<String>, OpError> {
    match action {
        StepAction::GitFetch => {
            git_ok(ctx, GitOp::Fetch, &["fetch"]).await?;
            Ok(None)
        }
        StepAction::GitPull { stash } => pull(ctx, stash.as_deref()).await,
        StepAction::GitCommit {
            message,
            include_untracked,
            branch,
        } => commit(ctx, message, *include_untracked, branch.as_deref()).await,
        StepAction::GitPush {
            source,
            remote,
            branch,
            set_upstream,
        } => push(ctx, source.as_deref(), remote, branch, *set_upstream).await,
        StepAction::GitSwitch {
            branch,
            mode,
            stash,
        } => switch(ctx, branch, mode, stash.as_deref()).await,
        StepAction::GitRestoreStash { message } => {
            ensure_unlocked(ctx).await?;
            restore_stash(ctx, message).await
        }
        StepAction::DockerBuild { .. }
        | StepAction::DockerPush { .. }
        | StepAction::AiSession { .. }
        | StepAction::AiDiscard { .. }
        | StepAction::GithubCi { .. } => {
            Err(OpError::new(codes::INTERNAL_PANIC).with_detail("step non git"))
        }
    }
}

/// Esegue git e classifica un exit code diverso da zero.
async fn git_ok(ctx: &StepContext, op: GitOp, args: &[&str]) -> Result<ProcessOutput, OpError> {
    let out = ctx.git(args, false).await?;
    if out.success() {
        Ok(out)
    } else {
        let mut err = classify(op, out.exit_code(), &out.tail);
        err.command = Some(out.command.clone());
        Err(err)
    }
}

pub(crate) async fn inspect_repo(ctx: &StepContext) -> Result<RepoInspection, OpError> {
    let path = PathBuf::from(&ctx.service.path);
    tokio::task::spawn_blocking(move || inspect::inspect(&path))
        .await
        .map_err(|e| OpError::new(codes::INTERNAL_PANIC).with_detail(e.to_string()))?
        .map_err(|message| OpError::new(codes::GIT_REPO_INVALID).with_detail(message))
}

/// Un `index.lock` comparso dopo il preflight (un altro processo git): ci si ferma senza
/// toccarlo (§8.8).
async fn ensure_unlocked(ctx: &StepContext) -> Result<(), OpError> {
    let repo = inspect_repo(ctx).await?;
    if let Some(op) = repo.in_progress {
        return Err(OpError::new(codes::GIT_OPERATION_IN_PROGRESS)
            .with_detail(format!("{} in corso", op.label())));
    }
    match repo.index_lock {
        Some((lock, _)) => {
            Err(OpError::new(codes::GIT_INDEX_LOCKED).with_detail(lock.display().to_string()))
        }
        None => Ok(()),
    }
}

async fn pull(ctx: &StepContext, stash: Option<&str>) -> Result<Option<String>, OpError> {
    ensure_unlocked(ctx).await?;
    let stashed = match stash {
        Some(message) => stash_changes(ctx, message).await?,
        None => None,
    };
    let result = git_ok(ctx, GitOp::Pull, &["pull", "--no-rebase", "--ff-only"]).await;
    let up_to_date = result.as_ref().is_ok_and(|out| {
        out.tail
            .iter()
            .any(|l| l.contains("Already up to date") || l.contains("Already up-to-date"))
    });
    let Some(message) = stashed else {
        return result.map(|_| up_to_date.then(|| "già aggiornato".to_owned()));
    };
    // Le modifiche tornano al loro posto in ogni caso, anche se il pull è fallito.
    match (result, restore_stash(ctx, message).await) {
        (Ok(_), Ok(_)) => {
            ctx.record(|d| d.stash_restored = true);
            Ok(Some(if up_to_date {
                "già aggiornato · modifiche ripristinate".to_owned()
            } else {
                "aggiornato · modifiche ripristinate".to_owned()
            }))
        }
        (Ok(_), Err(pop)) => {
            ctx.log.system(&format!(
                "Pull riuscito, ma lo stash «{message}» non si riapplica senza conflitti: è conservato"
            ));
            Err(pop.with_detail(format!(
                "pull riuscito; lo stash «{message}» è conservato (ripristinalo dal report o a mano)"
            )))
        }
        (Err(err), Ok(_)) => {
            ctx.record(|d| d.stash_restored = true);
            ctx.log
                .system("Pull fallito: modifiche ripristinate dallo stash automatico");
            Err(err)
        }
        (Err(err), Err(pop)) => {
            ctx.log.system(&format!(
                "Pull fallito e ripristino dello stash non riuscito ({}): lo stash «{message}» è conservato",
                pop.code
            ));
            Err(err)
        }
    }
}

/// Stash automatico delle modifiche tracciate. `Ok(Some)` se lo stash è stato creato
/// (registrato nel journal prima di crearlo), `Ok(None)` se non c'era niente da salvare.
async fn stash_changes<'a>(
    ctx: &StepContext,
    message: &'a str,
) -> Result<Option<&'a str>, OpError> {
    let repo = inspect_repo(ctx).await?;
    if !repo.dirty.as_ref().is_ok_and(|d| *d) {
        return Ok(None);
    }
    ctx.record(|d| d.stash = Some(message.to_owned()));
    match git_ok(ctx, GitOp::Stash, &["stash", "push", "-m", message]).await {
        Ok(out)
            if out
                .tail
                .iter()
                .any(|l| l.contains("No local changes to save")) =>
        {
            ctx.record(|d| d.stash = None);
            Ok(None)
        }
        Ok(_) => {
            ctx.log
                .system(&format!("Modifiche messe da parte nello stash «{message}»"));
            Ok(Some(message))
        }
        Err(err) => {
            ctx.record(|d| d.stash = None);
            Err(err)
        }
    }
}

async fn commit(
    ctx: &StepContext,
    message: &str,
    include_untracked: bool,
    branch: Option<&str>,
) -> Result<Option<String>, OpError> {
    let message = message.trim();
    if message.is_empty() {
        return Err(OpError::new(codes::GIT_COMMIT_MESSAGE_MISSING));
    }
    ensure_unlocked(ctx).await?;
    // Il push pubblica il branch del preflight: il commit deve finire lì, altrimenti
    // resterebbe su un altro branch senza essere pubblicato.
    if let Some(expected) = branch {
        let repo = inspect_repo(ctx).await?;
        if repo.detached || repo.branch.as_deref() != Some(expected) {
            let current = repo.branch.as_deref().unwrap_or("HEAD staccato");
            return Err(OpError::new(codes::GIT_COMMIT_FAILED).with_detail(format!(
                "il branch è cambiato dopo il preflight ({expected} → {current}): nessun commit fatto"
            )));
        }
    }
    let add: &[&str] = if include_untracked {
        &["add", "-A"]
    } else {
        &["add", "-u"]
    };
    git_ok(ctx, GitOp::Commit, add).await?;
    // Niente da committare si decide dall'indice, non dal testo di `git commit` (un hook
    // potrebbe stampare qualsiasi cosa): `--quiet` esce con 0 se l'indice è uguale a HEAD.
    let staged = ctx
        .git(
            &[
                "diff",
                "--cached",
                "--quiet",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=none",
            ],
            false,
        )
        .await?;
    match staged.exit_code() {
        Some(0) => {
            ctx.log
                .system("Niente da committare: il push pubblica i commit già presenti");
            return Ok(Some("niente da committare".to_owned()));
        }
        Some(1) => {}
        code => {
            let mut err = classify(GitOp::Commit, code, &staged.tail);
            err.command = Some(staged.command.clone());
            return Err(err);
        }
    }
    // Programma + argomenti: il messaggio è il valore di `-m`, mai interpretato.
    let out = ctx.git(&["commit", "-m", message], false).await?;
    if out.success() {
        return Ok(Some(commit_note(&out.tail, message)));
    }
    let mut err = classify(GitOp::Commit, out.exit_code(), &out.tail);
    err.command = Some(out.command.clone());
    Err(err)
}

/// `[main 1a2b3c4] oggetto` → `commit 1a2b3c4 «oggetto»`.
fn commit_note(lines: &[String], message: &str) -> String {
    let subject = message.lines().next().unwrap_or_default();
    let hash = lines.iter().find_map(|l| {
        let inner = l.trim().strip_prefix('[')?.split_once(']')?.0;
        inner.split_whitespace().last().map(ToOwned::to_owned)
    });
    match hash {
        Some(hash) => format!("commit {hash} «{subject}»"),
        None => format!("commit «{subject}»"),
    }
}

async fn push(
    ctx: &StepContext,
    source: Option<&str>,
    remote: &str,
    branch: &str,
    set_upstream: bool,
) -> Result<Option<String>, OpError> {
    validate_branch_name(branch)?;
    if let Some(source) = source {
        validate_branch_name(source)?;
    }
    if remote.is_empty() || remote.starts_with('-') {
        return Err(OpError::new(codes::GIT_REMOTE_NOT_FOUND)
            .with_detail(format!("nome del remote non ammesso: «{remote}»")));
    }
    let source = source.map_or_else(|| "HEAD".to_owned(), |s| format!("refs/heads/{s}"));
    let refspec = format!("{source}:refs/heads/{branch}");
    let mut args = vec!["push"];
    if set_upstream {
        args.push("--set-upstream");
    }
    // Mai `--force`: un rifiuto del remote è un errore da mostrare, non da aggirare.
    args.extend(["--", remote, &refspec]);
    let out = git_ok(ctx, GitOp::Push, &args).await?;
    let up_to_date = out.tail.iter().any(|l| l.contains("Everything up-to-date"));
    Ok(Some(if up_to_date {
        "niente da pubblicare".to_owned()
    } else if set_upstream {
        format!("pubblicato su {remote}/{branch} (upstream impostato)")
    } else {
        format!("pubblicato su {remote}/{branch}")
    }))
}

async fn switch(
    ctx: &StepContext,
    branch: &str,
    mode: &SwitchMode,
    stash: Option<&str>,
) -> Result<Option<String>, OpError> {
    if !matches!(mode, SwitchMode::Detach { .. }) {
        validate_branch_name(branch)?;
    }
    let repo = inspect_repo(ctx).await?;
    if let Some(op) = repo.in_progress {
        return Err(OpError::new(codes::GIT_OPERATION_IN_PROGRESS)
            .with_detail(format!("{} in corso", op.label())));
    }
    if let Some((lock, _)) = &repo.index_lock {
        return Err(OpError::new(codes::GIT_INDEX_LOCKED).with_detail(lock.display().to_string()));
    }
    // Branch di partenza registrato nel journal prima di toccare il repository.
    ctx.record(|d| {
        if d.start_branch.is_none() && d.start_head.is_none() {
            d.start_branch.clone_from(&repo.branch);
            d.start_head.clone_from(&repo.head);
        }
    });
    let already = match mode {
        SwitchMode::Detach { commit } => repo.detached && repo.head.as_deref() == Some(commit),
        _ => repo.branch.as_deref() == Some(branch),
    };
    if already {
        ctx.log.system(&format!("Già su {branch}: niente da fare"));
        return Ok(Some(format!("già su {branch}")));
    }

    let mut stashed: Option<&str> = None;
    if let Some(message) = stash
        && repo.dirty.as_ref().is_ok_and(|d| *d)
    {
        ctx.record(|d| d.stash = Some(message.to_owned()));
        let out = git_ok(ctx, GitOp::Stash, &["stash", "push", "-m", message]).await;
        match out {
            Ok(out)
                if out
                    .tail
                    .iter()
                    .any(|l| l.contains("No local changes to save")) =>
            {
                ctx.record(|d| d.stash = None);
            }
            Ok(_) => {
                ctx.log
                    .system(&format!("Modifiche messe da parte nello stash «{message}»"));
                stashed = Some(message);
            }
            Err(err) => {
                ctx.record(|d| d.stash = None);
                return Err(err);
            }
        }
    }

    let start_point;
    let args: Vec<&str> = match mode {
        SwitchMode::Local => vec!["switch", "--no-guess", "--", branch],
        SwitchMode::Track { remote } => {
            start_point = format!("{remote}/{branch}");
            vec!["switch", "-c", branch, "--track", &start_point]
        }
        SwitchMode::Create { start_point } => {
            vec!["switch", "--no-track", "-c", branch, start_point]
        }
        SwitchMode::Detach { commit } => vec!["switch", "--detach", commit],
    };
    if args
        .iter()
        .skip(1)
        .any(|a| a.starts_with('-') && !KNOWN_FLAGS.contains(a))
    {
        return Err(OpError::new(codes::GIT_BRANCH_INVALID).with_detail("argomento non ammesso"));
    }
    match git_ok(ctx, GitOp::Switch, &args).await {
        Ok(_) => {
            ctx.record(|d| d.switched = true);
            Ok(stashed.map(|m| format!("modifiche nello stash «{m}»")))
        }
        Err(err) => {
            if let Some(message) = stashed {
                // Il cambio non è avvenuto: si riapplica subito lo stash.
                ctx.log
                    .system("Cambio di branch fallito: ripristino dello stash automatico");
                match restore_stash(ctx, message).await {
                    Ok(_) => ctx.record(|d| {
                        d.stash = None;
                    }),
                    Err(pop) => ctx.log.system(&format!(
                        "Ripristino dello stash non riuscito ({}): lo stash è conservato",
                        pop.code
                    )),
                }
            }
            Err(err)
        }
    }
}

const KNOWN_FLAGS: &[&str] = &[
    "--no-guess",
    "--",
    "-c",
    "--track",
    "--no-track",
    "--detach",
];

pub(crate) async fn restore_stash(
    ctx: &StepContext,
    message: &str,
) -> Result<Option<String>, OpError> {
    let list = ctx
        .git(&["stash", "list", "--format=%gd%x09%gs"], true)
        .await?;
    if !list.success() {
        let mut err = classify(GitOp::Other, list.exit_code(), &list.tail);
        err.command = Some(list.command.clone());
        return Err(err);
    }
    let Some(reference) = find_stash(&list.stdout, message) else {
        ctx.log.system(&format!(
            "Nessuno stash «{message}»: già ripristinato o rimosso"
        ));
        return Ok(Some("nessuno stash da ripristinare".to_owned()));
    };
    git_ok(ctx, GitOp::StashPop, &["stash", "pop", &reference]).await?;
    ctx.log.system(&format!("Stash «{message}» ripristinato"));
    Ok(Some("stash ripristinato".to_owned()))
}
