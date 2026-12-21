//! Esecuzione delle sessioni AI (§9.2) come step dell'Operation Engine.
//!
//! - **Analisi**: report e log degli errori copiati in `<job>/ai/` (leggibili
//!   dall'agente), prompt dal template §9.3, `agy` in sola lettura; prima e dopo si
//!   confronta lo stato git dei repository e si segnala ogni modifica.
//! - **Fix**: working tree pulito (o stash automatico confermato), branch
//!   `archimede/fix-<jobId>` dal branch corrente, `agy` autorizzato a modificare i file
//!   (mai a usare git). Alla fine le modifiche diventano un commit sul branch di fix: il
//!   diff è `base..branch`, e scartare non lascia residui (si torna al branch di partenza,
//!   il branch viene eliminato, lo stash ripristinato). Se l'agente non cambia nulla il
//!   branch viene eliminato subito.
//! - **Scarta**: come sopra, come step git (lock esclusivo del repository).

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::ai_plan::{fix_branch, fix_stash_message};
use super::ai_session::{
    self, AiFix, AiJobSpec, AiSession, AiSessionStatus, AiSource, FileChange, FixState,
};
use super::clock::now_ms;
use super::git_ops;
use super::model::{DirtyPolicy, JobStatus, Operation, StepStatus};
use super::runner::{EngineEvent, Inner, LogSink, StepContext, lock};
use super::steps::{JobRecord, StepAction};
use crate::adapters::ai::prompt::{PromptInput, PromptReport, build_prompt};
use crate::adapters::ai::{AiMode, AiOutcome, AiOutput, AiRequest, AiRun, Confidence};
use crate::errors::git::{GitOp, classify, validate_branch_name};
use crate::errors::{OpError, codes};
use crate::process::{self, NullSink, ProcessOutput};

/// Righe di log copiate per l'agente (le ultime).
const MAX_LOG_LINES: usize = 20_000;
/// Tempo massimo dei comandi git di servizio.
const GIT_TIMEOUT: Duration = Duration::from_secs(120);

#[allow(clippy::cast_precision_loss)]
fn now_f64() -> f64 {
    now_ms() as f64
}

/// Modifica una sessione: journal, poi notifica alla UI.
pub(crate) fn update_session(
    inner: &Inner,
    id: &str,
    f: impl FnOnce(&mut AiSession),
) -> Option<AiSession> {
    let session = inner.journal(|db| {
        let mut session = ai_session::load(db.connection(), id)?;
        f(&mut session);
        ai_session::save(db.connection(), &session, now_ms())?;
        Ok(session)
    })?;
    (inner.sink)(EngineEvent::AiSession(Box::new(session.clone())));
    Some(session)
}

/// Registra la sessione di un job AI appena creato.
pub(crate) fn create_session(inner: &Inner, record: &JobRecord) {
    let Operation::Ai { spec } = &record.operation else {
        return;
    };
    let mut services = Vec::new();
    for source in &spec.sources {
        if !services
            .iter()
            .any(|s: &crate::engine::model::ServiceRef| s.id == source.service.id)
        {
            services.push(source.service.clone());
        }
    }
    let provider = inner.ai_provider().name().to_owned();
    #[allow(clippy::cast_precision_loss)]
    let session = AiSession {
        id: record.id.clone(),
        mode: spec.mode,
        status: AiSessionStatus::Running,
        provider,
        title: record.title.clone(),
        project: spec.project.clone(),
        node_id: record.node_id.clone(),
        services,
        sources: spec.sources.clone(),
        options: spec.options.clone(),
        parent_id: spec.parent_id.clone(),
        feedback: spec.feedback.clone(),
        conversation_id: spec.conversation.clone(),
        model: spec.options.model.clone(),
        diagnosis: None,
        response: None,
        usage: None,
        error: None,
        warnings: Vec::new(),
        fix: None,
        created_at: record.created_at as f64,
        finished_at: None,
    };
    if inner
        .journal(|db| ai_session::save(db.connection(), &session, now_ms()))
        .is_some()
    {
        (inner.sink)(EngineEvent::AiSession(Box::new(session)));
    }
}

/// A fine job: una sessione rimasta in corso (annullata in coda, bloccata, panic) prende
/// l'esito del job.
pub(crate) fn finish_session(inner: &Inner, record: &JobRecord) {
    if !matches!(record.operation, Operation::Ai { .. }) {
        return;
    }
    let still_running = {
        let db = lock(&inner.db);
        ai_session::load(db.connection(), &record.id)
            .is_ok_and(|s| s.status == AiSessionStatus::Running)
    };
    if !still_running {
        return;
    }
    let error = record
        .steps
        .iter()
        .find(|s| s.status == StepStatus::Failed)
        .and_then(|s| s.error.clone());
    let status = match record.status {
        JobStatus::Succeeded => AiSessionStatus::Succeeded,
        JobStatus::Cancelled => AiSessionStatus::Cancelled,
        JobStatus::Interrupted => AiSessionStatus::Interrupted,
        _ if record
            .steps
            .iter()
            .any(|s| s.status == StepStatus::Cancelled) =>
        {
            AiSessionStatus::Cancelled
        }
        _ => AiSessionStatus::Failed,
    };
    update_session(inner, &record.id, |s| {
        s.status = status;
        if s.error.is_none() {
            s.error = error;
        }
        s.finished_at = Some(now_f64());
    });
}

/// Esegue uno step AI. `Ok` porta la nota sull'esito.
pub(crate) async fn execute(
    ctx: &StepContext,
    action: &StepAction,
) -> Result<Option<String>, OpError> {
    let (job_id, operation) = {
        let record = lock(&ctx.job.record);
        (record.id.clone(), record.operation.clone())
    };
    match (action, operation) {
        (StepAction::AiSession { .. }, Operation::Ai { spec }) => match spec.mode {
            AiMode::Analyze => analyze(ctx, &job_id, &spec).await,
            AiMode::Fix => fix(ctx, &job_id, &spec).await,
        },
        (StepAction::AiDiscard { session_id }, _) => discard(ctx, session_id).await,
        _ => Err(OpError::new(codes::INTERNAL_UNKNOWN).with_detail("step AI senza sessione")),
    }
}

fn repos_of(spec: &AiJobSpec) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    spec.sources
        .iter()
        .filter(|s| seen.insert(s.service.path.clone()))
        .map(|s| PathBuf::from(&s.service.path))
        .collect()
}

/// Cartella di lavoro: il repository, o l'antenato comune dei repository del progetto.
fn working_dir(repos: &[PathBuf]) -> PathBuf {
    let Some(first) = repos.first() else {
        return PathBuf::from(".");
    };
    let mut common = first.clone();
    for repo in &repos[1..] {
        while !repo.starts_with(&common) {
            if !common.pop() {
                return first.clone();
            }
        }
    }
    if common.parent().is_none() {
        first.clone()
    } else {
        common
    }
}

/// Copia report e log degli errori nella cartella della sessione (testo semplice: i log
/// dei job conclusi sono compressi).
async fn prepare_context(
    inner: &Arc<Inner>,
    job_id: &str,
    sources: &[AiSource],
) -> Result<(PathBuf, Vec<PromptReport>), OpError> {
    let inner = Arc::clone(inner);
    let job_id = job_id.to_owned();
    let sources = sources.to_vec();
    tokio::task::spawn_blocking(move || {
        let io = |e: std::io::Error| OpError::new(codes::INTERNAL_IO).with_detail(e.to_string());
        let dir = inner.logs.job_dir(&job_id).map_err(io)?.join("ai");
        std::fs::create_dir_all(&dir).map_err(io)?;
        let mut reports = Vec::new();
        for (i, source) in sources.iter().enumerate() {
            let n = i + 1;
            let report_path = dir.join(format!("report-{n}.md"));
            let report = inner
                .logs
                .report_path(&source.job_id, &source.step_id)
                .and_then(std::fs::read_to_string)
                .unwrap_or_else(|_| {
                    format!(
                        "# Errore: {} — {}/{}\n- Job: {}\n- Messaggio: {}\n\n(report completo non disponibile: log eliminati dalla retention)\n",
                        source.code,
                        source.service.project,
                        source.service.name,
                        source.job_title,
                        source.message
                    )
                });
            std::fs::write(&report_path, report).map_err(io)?;
            let log_path = inner
                .logs
                .read_step(&source.job_id, &source.step_id, source.attempt, MAX_LOG_LINES)
                .ok()
                .and_then(|page| {
                    let path = dir.join(format!("log-{n}.txt"));
                    let mut text = String::new();
                    if page.truncated {
                        text.push_str(&format!(
                            "[prime {} righe omesse]\n",
                            page.total as usize - page.lines.len()
                        ));
                    }
                    for line in &page.lines {
                        text.push_str(&line.text);
                        text.push('\n');
                    }
                    std::fs::write(&path, text).ok().map(|()| path)
                });
            reports.push(PromptReport {
                service: format!("{}/{}", source.service.project, source.service.name),
                code: source.code.clone(),
                report_path,
                log_path,
                repo_path: source.service.path.clone(),
            });
        }
        Ok((dir, reports))
    })
    .await
    .map_err(|e| OpError::new(codes::INTERNAL_PANIC).with_detail(e.to_string()))?
}

fn ai_timeout(ctx: &StepContext, spec: &AiJobSpec) -> Duration {
    spec.options
        .timeout_secs
        .map_or(ctx.timeout, |s| Duration::from_secs(u64::from(s.max(30))))
}

fn run_of(ctx: &StepContext) -> AiRun {
    AiRun {
        log: Arc::new(LogSink(Arc::clone(&ctx.log))),
        cancel: ctx.cancel.clone(),
    }
}

/// git nel repository indicato, non annullabile (serve anche dopo un annullamento per
/// mettere al sicuro il lavoro dell'agente); con `log` il comando va nel log dello step.
async fn git_in(
    ctx: &StepContext,
    repo: &Path,
    args: &[&str],
    log: bool,
) -> Result<ProcessOutput, OpError> {
    let git = ctx
        .git
        .as_ref()
        .ok_or_else(|| OpError::new(codes::ENV_GIT_MISSING))?;
    let spec = git
        .command(repo, args.iter().copied(), GIT_TIMEOUT)
        .capture_stdout();
    if log {
        ctx.log
            .system(&format!("$ {}", ctx.redactor.redact(&spec.display())));
    }
    let sink: Arc<dyn process::LineSink> = if log {
        Arc::new(LogSink(Arc::clone(&ctx.log)))
    } else {
        Arc::new(NullSink)
    };
    let out = process::run(&spec, sink, &CancellationToken::new())
        .await
        .map_err(|e| {
            let code = if process::cwd_too_long(&e, &spec) {
                codes::ENV_PATH_TOO_LONG
            } else {
                codes::PROCESS_SPAWN_FAILED
            };
            OpError::new(code).with_detail(e.to_string())
        })?;
    if out.end == process::ProcessEnd::TimedOut {
        return Err(OpError::new(codes::PROCESS_TIMEOUT));
    }
    Ok(out)
}

async fn git_ok_in(
    ctx: &StepContext,
    repo: &Path,
    op: GitOp,
    args: &[&str],
) -> Result<ProcessOutput, OpError> {
    let out = git_in(ctx, repo, args, true).await?;
    if out.success() {
        Ok(out)
    } else {
        let mut err = classify(op, out.exit_code(), &out.tail);
        err.command = Some(out.command.clone());
        Err(err)
    }
}

/// Stato git di un repository: HEAD, file modificati e impronta del contenuto.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    head: Option<String>,
    status: BTreeSet<String>,
    diff: u64,
}

async fn snapshot(ctx: &StepContext, repo: &Path) -> Option<Snapshot> {
    let head = git_in(ctx, repo, &["rev-parse", "HEAD"], false)
        .await
        .ok()?;
    let status = git_in(
        ctx,
        repo,
        &["status", "--porcelain=v1", "--untracked-files=all"],
        false,
    )
    .await
    .ok()?;
    let diff = git_in(
        ctx,
        repo,
        &["diff", "HEAD", "--no-ext-diff", "--binary"],
        false,
    )
    .await
    .ok()?;
    let mut hasher = DefaultHasher::new();
    diff.stdout.hash(&mut hasher);
    Some(Snapshot {
        head: head.stdout.first().cloned(),
        status: status.stdout.into_iter().collect(),
        diff: hasher.finish(),
    })
}

/// Le differenze tra due istantanee, in parole.
fn compare(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    let mut changes = Vec::new();
    if before.head != after.head {
        changes.push("HEAD è cambiato (nuovo commit o cambio di branch)".to_owned());
    }
    let added: Vec<&String> = after.status.difference(&before.status).collect();
    let removed: Vec<&String> = before.status.difference(&after.status).collect();
    for line in added.iter().take(20) {
        changes.push(format!("nuovo stato: {}", line.trim()));
    }
    for line in removed.iter().take(20) {
        changes.push(format!("stato cambiato: {}", line.trim()));
    }
    if changes.is_empty() && before.diff != after.diff {
        changes.push("il contenuto dei file già modificati è cambiato".to_owned());
    }
    changes
}

fn confidence_label(c: Confidence) -> &'static str {
    match c {
        Confidence::Bassa => "bassa",
        Confidence::Media => "media",
        Confidence::Alta => "alta",
    }
}

fn apply_outcome(session: &mut AiSession, outcome: &AiOutcome) {
    session.conversation_id = outcome
        .conversation_id
        .clone()
        .or_else(|| session.conversation_id.clone());
    if outcome.model.is_some() {
        session.model.clone_from(&outcome.model);
    }
    session.diagnosis.clone_from(&outcome.diagnosis);
    session.response = Some(outcome.response.clone()).filter(|r| !r.trim().is_empty());
    session.usage = outcome.usage;
    if let Some(warning) = denied_summary(&outcome.denied) {
        session.warnings.push(warning);
    }
    if outcome.diagnosis.is_none() {
        session
            .warnings
            .push("Risultato strutturato non disponibile: leggi la risposta completa".into());
    }
}

/// Un solo avviso per le azioni negate all'agente (il dettaglio è nel log dello step),
/// senza le scritture del piano interno di agy nella sua cartella (`.gemini/…/brain`),
/// sempre negate in modalità piano e irrilevanti per l'utente.
fn denied_summary(denied: &[String]) -> Option<String> {
    let mut tools: Vec<(String, usize)> = Vec::new();
    for entry in denied {
        let lower = entry.to_ascii_lowercase().replace('\\', "/");
        if lower.contains(".gemini/") && lower.contains("/brain/") {
            continue;
        }
        let tool = entry
            .split(|c: char| c.is_whitespace() || c == ':')
            .next()
            .unwrap_or("azione")
            .to_owned();
        match tools.iter_mut().find(|(t, _)| *t == tool) {
            Some((_, n)) => *n += 1,
            None => tools.push((tool, 1)),
        }
    }
    let total: usize = tools.iter().map(|(_, n)| n).sum();
    if total == 0 {
        return None;
    }
    let list = tools
        .iter()
        .map(|(t, n)| {
            if *n > 1 {
                format!("{t} ×{n}")
            } else {
                t.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "L'agente ha tentato {total} {} non consentit{} da Archimede ({list}): negat{}, dettagli nel log",
        if total == 1 { "azione" } else { "azioni" },
        if total == 1 { "a" } else { "e" },
        if total == 1 { "a" } else { "e" },
    ))
}

fn fail_session(session: &mut AiSession, err: &OpError) {
    session.status = if err.is_cancellation() {
        AiSessionStatus::Cancelled
    } else {
        AiSessionStatus::Failed
    };
    session.error = Some(err.clone());
    session.finished_at = Some(now_f64());
}

async fn analyze(
    ctx: &StepContext,
    job_id: &str,
    spec: &AiJobSpec,
) -> Result<Option<String>, OpError> {
    let (dir, reports) = prepare_context(&ctx.inner, job_id, &spec.sources).await?;
    let repos = repos_of(spec);
    let mut before = Vec::new();
    for repo in &repos {
        before.push(snapshot(ctx, repo).await);
    }
    let prompt = build_prompt(&PromptInput {
        mode: AiMode::Analyze,
        project: spec.project.clone(),
        reports,
        feedback: None,
        previous: None,
    });
    let request = AiRequest {
        mode: AiMode::Analyze,
        cwd: working_dir(&repos),
        repos: repos.clone(),
        raw_log: Some(dir.join("agy-stream.ndjson")),
        read_dirs: vec![dir],
        prompt,
        model: spec.options.model.clone(),
        timeout: ai_timeout(ctx, spec),
        conversation: None,
        output: AiOutput::Diagnosis,
        skip_permissions: spec.options.skip_permissions,
    };
    ctx.log.system(&format!(
        "Analisi in sola lettura con {} (modello: {})",
        ctx.inner.ai_provider().name(),
        spec.options
            .model
            .as_deref()
            .unwrap_or("predefinito della CLI")
    ));
    let provider = ctx.inner.ai_provider();
    let result = provider.analyze(request, run_of(ctx)).await;

    // L'analisi non deve cambiare nulla: lo si verifica con git.
    let mut modified = Vec::new();
    for (repo, before) in repos.iter().zip(&before) {
        let after = snapshot(ctx, repo).await;
        match (before, after) {
            (Some(before), Some(after)) => {
                for change in compare(before, &after) {
                    modified.push(format!("{}: {change}", repo.display()));
                }
            }
            _ => modified.push(format!(
                "{}: stato git non verificabile prima o dopo l'analisi",
                repo.display()
            )),
        }
    }
    for line in &modified {
        ctx.log.system(&format!("Attenzione: {line}"));
    }
    if modified.is_empty() {
        ctx.log
            .system("Verifica: nessun file modificato durante l'analisi");
    }
    let warnings: Vec<String> = modified
        .into_iter()
        .map(|m| format!("Repository modificato durante l'analisi — {m}"))
        .collect();

    match result {
        Ok(outcome) => {
            let note = outcome.diagnosis.as_ref().map_or_else(
                || "risposta pronta (senza risultato strutturato)".to_owned(),
                |d| {
                    format!(
                        "diagnosi pronta · confidenza {}",
                        confidence_label(d.confidence)
                    )
                },
            );
            update_session(&ctx.inner, job_id, |s| {
                apply_outcome(s, &outcome);
                s.warnings.extend(warnings);
                s.status = AiSessionStatus::Succeeded;
                s.finished_at = Some(now_f64());
            });
            Ok(Some(note))
        }
        Err(err) => {
            update_session(&ctx.inner, job_id, |s| {
                s.warnings.extend(warnings);
                fail_session(s, &err);
            });
            Err(err)
        }
    }
}

fn parse_numstat(lines: &[String]) -> Vec<FileChange> {
    lines
        .iter()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let add = parts.next()?;
            let del = parts.next()?;
            let path = parts.next()?.trim();
            (!path.is_empty()).then(|| FileChange {
                path: path.to_owned(),
                additions: add.parse().ok(),
                deletions: del.parse().ok(),
            })
        })
        .collect()
}

/// Torna al punto di partenza ed elimina il branch di fix (nessun residuo).
async fn restore_base(ctx: &StepContext, repo: &Path, fix: &AiFix) -> Result<(), OpError> {
    let current = git_in(
        ctx,
        repo,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        false,
    )
    .await?
    .stdout
    .first()
    .cloned();
    if current.as_deref() == Some(fix.branch.as_str()) {
        let back = match &fix.base_branch {
            Some(branch) if validate_branch_name(branch).is_ok() => {
                git_in(ctx, repo, &["switch", "--no-guess", "--", branch], true).await?
            }
            _ => git_in(ctx, repo, &["switch", "--detach", &fix.base_head], true).await?,
        };
        if !back.success() {
            // Branch di partenza sparito: si torna al commit di partenza.
            git_ok_in(
                ctx,
                repo,
                GitOp::Switch,
                &["switch", "--detach", &fix.base_head],
            )
            .await?;
        }
    }
    let exists = git_in(
        ctx,
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{}", fix.branch),
        ],
        false,
    )
    .await?
    .success();
    if exists {
        validate_branch_name(&fix.branch)?;
        git_ok_in(ctx, repo, GitOp::Other, &["branch", "-D", &fix.branch]).await?;
        ctx.log.system(&format!("Branch {} eliminato", fix.branch));
    }
    Ok(())
}

/// Ripristina lo stash automatico del fix (se c'è ancora).
async fn restore_stash(ctx: &StepContext, fix: &AiFix) -> Result<(), OpError> {
    let Some(message) = &fix.stash else {
        return Ok(());
    };
    git_ops::restore_stash(ctx, message).await?;
    let job = fix.stash_job.clone().unwrap_or_default();
    if job == lock(&ctx.job.record).id {
        ctx.record(|d| d.stash_restored = true);
    } else if !job.is_empty() {
        ctx.inner
            .mark_stash_restored(&job, &fix.service.id, message);
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
async fn fix(ctx: &StepContext, job_id: &str, spec: &AiJobSpec) -> Result<Option<String>, OpError> {
    let repo = PathBuf::from(&ctx.service.path);
    let inspection = git_ops::inspect_repo(ctx).await?;
    if let Some(op) = inspection.in_progress {
        return Err(OpError::new(codes::GIT_OPERATION_IN_PROGRESS)
            .with_detail(format!("{} in corso", op.label())));
    }
    let mut fix = match &spec.continue_fix {
        Some(previous) => previous.clone(),
        None => AiFix {
            service: ctx.service.clone(),
            branch: fix_branch(job_id),
            base_branch: inspection.branch.clone(),
            base_head: inspection.head.clone().ok_or_else(|| {
                OpError::new(codes::GIT_REPO_INVALID).with_detail("il repository non ha commit")
            })?,
            stash: None,
            stash_job: None,
            commit: None,
            files: Vec::new(),
            state: FixState::Proposed,
        },
    };
    validate_branch_name(&fix.branch)?;

    // Working tree pulito, anche dai file non tracciati: finirebbero nel commit del fix.
    let status = git_ok_in(
        ctx,
        &repo,
        GitOp::Other,
        &["status", "--porcelain=v1", "--untracked-files=normal"],
    )
    .await?;
    if !status.stdout.is_empty() {
        let files: Vec<String> = status
            .stdout
            .iter()
            .map(|l| l.get(3..).unwrap_or(l).to_owned())
            .take(50)
            .collect();
        if spec.continue_fix.is_some() || spec.dirty != DirtyPolicy::Stash {
            return Err(OpError::new(codes::GIT_DIRTY_WORKTREE).with_files(files));
        }
        let message = fix_stash_message(job_id);
        ctx.record(|d| d.stash = Some(message.clone()));
        if let Err(err) = git_ok_in(
            ctx,
            &repo,
            GitOp::Stash,
            &["stash", "push", "--include-untracked", "-m", &message],
        )
        .await
        {
            ctx.record(|d| d.stash = None);
            return Err(err);
        }
        ctx.log
            .system(&format!("Modifiche dell'utente nello stash «{message}»"));
        fix.stash = Some(message);
        fix.stash_job = Some(job_id.to_owned());
    }

    // Branch di fix: nuovo dal commit corrente, o quello dell'iterazione precedente.
    if spec.continue_fix.is_some() {
        if inspection.branch.as_deref() != Some(fix.branch.as_str()) {
            git_ok_in(
                ctx,
                &repo,
                GitOp::Switch,
                &["switch", "--no-guess", "--", &fix.branch],
            )
            .await?;
        }
    } else {
        ctx.record(|d| {
            d.start_branch.clone_from(&inspection.branch);
            d.start_head.clone_from(&inspection.head);
        });
        if let Err(err) = git_ok_in(
            ctx,
            &repo,
            GitOp::Switch,
            &["switch", "--no-track", "-c", &fix.branch],
        )
        .await
        {
            if fix.stash.is_some() {
                let _ = restore_stash(ctx, &fix).await;
            }
            return Err(err);
        }
        ctx.record(|d| d.switched = true);
        ctx.log.system(&format!(
            "Branch di fix {} creato da {}",
            fix.branch,
            fix.base_branch.as_deref().unwrap_or(&fix.base_head)
        ));
    }

    let (dir, reports) = prepare_context(&ctx.inner, job_id, &spec.sources).await?;
    let prompt = build_prompt(&PromptInput {
        mode: AiMode::Fix,
        project: spec.project.clone(),
        reports,
        feedback: spec.feedback.clone(),
        previous: spec.diagnosis.clone(),
    });
    let request = AiRequest {
        mode: AiMode::Fix,
        cwd: repo.clone(),
        repos: vec![repo.clone()],
        raw_log: Some(dir.join("agy-stream.ndjson")),
        read_dirs: vec![dir],
        prompt,
        model: spec.options.model.clone(),
        timeout: ai_timeout(ctx, spec),
        conversation: spec.conversation.clone(),
        output: AiOutput::Diagnosis,
        skip_permissions: spec.options.skip_permissions,
    };
    if spec.options.skip_permissions {
        ctx.log.system(
            "Attenzione: approvazione automatica dei tool attiva (opzione avanzata); git e .git/ restano vietati",
        );
    }
    let provider = ctx.inner.ai_provider();
    let result = provider.fix(request, run_of(ctx)).await;

    // Si mette al sicuro il lavoro dell'agente (anche dopo un errore o un annullamento).
    let sealed = seal(ctx, job_id, &repo, &mut fix, spec.continue_fix.is_some()).await;
    let changed = match &sealed {
        Ok(changed) => *changed,
        Err(err) => {
            ctx.log
                .system(&format!("Stato del branch di fix non verificabile: {err}"));
            false
        }
    };
    let iteration = spec.continue_fix.is_some();
    let has_fix = changed || iteration;
    if !has_fix && sealed.is_ok() {
        // Nessuna modifica: si torna indietro subito, senza lasciare il branch.
        ctx.log
            .system("L'agente non ha modificato nessun file: il branch di fix viene eliminato");
        match restore_base(ctx, &repo, &fix).await {
            Ok(()) => {
                if let Err(err) = restore_stash(ctx, &fix).await {
                    ctx.log.system(&format!(
                        "Stash non ripristinato ({}): resta disponibile",
                        err.code
                    ));
                }
                fix.state = FixState::Empty;
            }
            Err(err) => ctx.log.system(&format!(
                "Ritorno al branch di partenza non riuscito: {err}"
            )),
        }
    }
    let parent = spec.parent_id.clone().filter(|_| iteration);
    if let Some(parent) = &parent {
        update_session(&ctx.inner, parent, |s| {
            if let Some(f) = s.fix.as_mut() {
                f.state = FixState::Superseded;
            }
        });
    }
    let record_fix = has_fix || fix.state == FixState::Empty || sealed.is_err();
    let sealed_err = sealed.err();
    match result {
        Ok(outcome) => {
            let note = if fix.state == FixState::Empty {
                "nessuna modifica proposta".to_owned()
            } else if !changed {
                "nessuna nuova modifica".to_owned()
            } else {
                let n = fix.files.len();
                format!("fix proposto su {} · {n} file", fix.branch)
            };
            update_session(&ctx.inner, job_id, |s| {
                apply_outcome(s, &outcome);
                if record_fix {
                    s.fix = Some(fix.clone());
                }
                if let Some(err) = &sealed_err {
                    s.warnings.push(format!("Branch di fix: {err}"));
                }
                s.status = AiSessionStatus::Succeeded;
                s.finished_at = Some(now_f64());
            });
            match sealed_err {
                Some(err) => Err(err),
                None => Ok(Some(note)),
            }
        }
        Err(err) => {
            update_session(&ctx.inner, job_id, |s| {
                if record_fix && fix.state != FixState::Empty {
                    s.warnings.push(
                        "Il fix è incompleto (sessione non conclusa): controlla il diff o scartalo"
                            .into(),
                    );
                }
                if record_fix {
                    s.fix = Some(fix.clone());
                }
                fail_session(s, &err);
            });
            Err(err)
        }
    }
}

/// Dopo l'agente: si verifica di essere ancora sul branch di fix, le modifiche diventano
/// un commit e si calcolano i file cambiati. `Ok(true)` se c'erano modifiche nuove.
async fn seal(
    ctx: &StepContext,
    job_id: &str,
    repo: &Path,
    fix: &mut AiFix,
    iteration: bool,
) -> Result<bool, OpError> {
    let current = git_in(
        ctx,
        repo,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        false,
    )
    .await?
    .stdout
    .first()
    .cloned();
    if current.as_deref() != Some(fix.branch.as_str()) {
        return Err(OpError::new(codes::AI_FIX_INVALID).with_detail(format!(
            "il repository non è più sul branch {} (ora: {})",
            fix.branch,
            current.as_deref().unwrap_or("HEAD staccato")
        )));
    }
    git_ok_in(ctx, repo, GitOp::Other, &["add", "--all"]).await?;
    let staged = git_in(ctx, repo, &["diff", "--cached", "--quiet"], false).await?;
    let changed = staged.exit_code() == Some(1);
    if changed {
        let subject = if iteration {
            format!("Fix proposto da Antigravity (iterazione, job {job_id})")
        } else {
            format!("Fix proposto da Antigravity (job {job_id})")
        };
        // Identità e firma esplicite: nessuna richiesta interattiva, configurazione git
        // dell'utente intatta. Gli hook del repository non girano su questo commit
        // temporaneo (lo farà il commit dell'utente quando accetta).
        git_ok_in(
            ctx,
            repo,
            GitOp::Other,
            &[
                "-c",
                "user.name=Archimede (AI)",
                "-c",
                "user.email=archimede@localhost",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--no-verify",
                "--quiet",
                "-m",
                &subject,
            ],
        )
        .await?;
        let head = git_in(ctx, repo, &["rev-parse", "HEAD"], false).await?;
        fix.commit = head.stdout.first().cloned();
        ctx.log.system(&format!(
            "Modifiche dell'agente nel commit {} sul branch {}",
            fix.commit
                .as_deref()
                .unwrap_or("?")
                .chars()
                .take(7)
                .collect::<String>(),
            fix.branch
        ));
    }
    if changed || iteration {
        let numstat = git_in(
            ctx,
            repo,
            &["diff", "--numstat", &fix.base_head, "HEAD"],
            false,
        )
        .await?;
        fix.files = parse_numstat(&numstat.stdout);
        let diff = git_in(
            ctx,
            repo,
            &["diff", "--no-ext-diff", &fix.base_head, "HEAD"],
            false,
        )
        .await?;
        if let Ok(dir) = ctx.inner.logs.job_dir(job_id) {
            let _ = std::fs::write(dir.join("fix.diff"), diff.stdout.join("\n"));
        }
        fix.state = FixState::Proposed;
    }
    Ok(changed)
}

async fn discard(ctx: &StepContext, session_id: &str) -> Result<Option<String>, OpError> {
    let session = {
        let db = lock(&ctx.inner.db);
        ai_session::load(db.connection(), session_id)
    }
    .map_err(|e| OpError::new(codes::AI_FIX_INVALID).with_detail(e.to_string()))?;
    let fix = session
        .fix
        .clone()
        .filter(|f| f.state == FixState::Proposed)
        .ok_or_else(|| OpError::new(codes::AI_FIX_INVALID).with_detail("nessun fix da scartare"))?;
    let repo = PathBuf::from(&fix.service.path);
    let current = git_in(
        ctx,
        &repo,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        false,
    )
    .await?
    .stdout
    .first()
    .cloned();
    if current.as_deref() == Some(fix.branch.as_str()) {
        let status = git_ok_in(
            ctx,
            &repo,
            GitOp::Other,
            &["status", "--porcelain=v1", "--untracked-files=normal"],
        )
        .await?;
        if !status.stdout.is_empty() {
            return Err(OpError::new(codes::GIT_DIRTY_WORKTREE)
                .with_detail("modifiche non committate sul branch di fix")
                .with_files(
                    status
                        .stdout
                        .iter()
                        .map(|l| l.get(3..).unwrap_or(l).to_owned())
                        .collect(),
                ));
        }
    }
    restore_base(ctx, &repo, &fix).await?;
    restore_stash(ctx, &fix).await?;
    update_session(&ctx.inner, session_id, |s| {
        if let Some(f) = s.fix.as_mut() {
            f.state = FixState::Discarded;
        }
    });
    let back = fix
        .base_branch
        .clone()
        .unwrap_or_else(|| fix.base_head.chars().take(7).collect());
    Ok(Some(format!("fix scartato · di nuovo su {back}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denied_actions_become_one_warning() {
        let denied = vec![
            "run_command git log -n 5: permission check failed".to_owned(),
            "run_command Get-ChildItem: permission check failed".to_owned(),
            "read_file .git\\logs\\HEAD: user denied".to_owned(),
            "write_file C:\\Users\\u\\.gemini\\antigravity-cli\\brain\\x\\plan.md: denied"
                .to_owned(),
        ];
        assert_eq!(
            denied_summary(&denied).unwrap(),
            "L'agente ha tentato 3 azioni non consentite da Archimede (run_command ×2, read_file): negate, dettagli nel log"
        );
        assert_eq!(denied_summary(&denied[3..]), None);
    }

    #[test]
    fn working_dir_is_the_common_ancestor() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(working_dir(&[p("/ws/shop/api")]), p("/ws/shop/api"));
        assert_eq!(
            working_dir(&[p("/ws/shop/api"), p("/ws/shop/web")]),
            p("/ws/shop")
        );
        // Nessun antenato utile (solo la radice): il primo repository.
        assert_eq!(working_dir(&[p("/a/x"), p("/b/y")]), p("/a/x"));
    }

    #[test]
    fn snapshots_report_changes() {
        let base = Snapshot {
            head: Some("a".into()),
            status: BTreeSet::from([" M src/a.rs".to_owned()]),
            diff: 1,
        };
        assert!(compare(&base, &base).is_empty());
        let mut after = base.clone();
        after.diff = 2;
        assert_eq!(
            compare(&base, &after),
            ["il contenuto dei file già modificati è cambiato"]
        );
        after.status.insert("?? nuovo.txt".into());
        after.head = Some("b".into());
        let changes = compare(&base, &after);
        assert_eq!(changes.len(), 2);
        assert!(changes[1].contains("nuovo.txt"));
    }

    #[test]
    fn numstat_is_parsed() {
        let files = parse_numstat(&["3\t1\tDockerfile".to_owned(), "-\t-\timg.png".to_owned()]);
        assert_eq!(files[0].additions, Some(3));
        assert_eq!(files[0].deletions, Some(1));
        assert_eq!(files[1].additions, None);
        assert_eq!(files[1].path, "img.png");
    }
}
