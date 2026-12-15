//! Import dei run di GitHub Actions falliti (§10, Fase 6): lo step scarica i log dei job
//! falliti nel log dello step e fallisce con `GH_CI_FAILED`. Il report Markdown (§8.6) e
//! l'analisi con Antigravity (Fase 5) funzionano poi come per ogni altro errore.

use std::sync::Arc;

use super::model::CiImport;
use super::runner::StepContext;
use crate::adapters::github::api::GithubApi;
use crate::adapters::github::model::{ApiJob, CiRun, JobsPage};
use crate::errors::{ErrorLocation, OpError, codes};
use crate::logs::Stream;

/// Tipo di errore aperto da un run di CI fallito.
pub(crate) const SLOT: &str = "github_ci";
/// Job falliti di cui si scaricano i log, per run.
const MAX_JOBS_PER_RUN: usize = 5;
/// Dimensione massima del log scaricato per job (si tiene la parte finale).
const MAX_LOG_BYTES: usize = 1024 * 1024;

fn failed(conclusion: Option<&str>) -> bool {
    matches!(
        conclusion,
        Some("failure" | "timed_out" | "startup_failure")
    )
}

/// Riga del log di Actions resa leggibile: senza BOM, senza il timestamp iniziale e senza
/// sequenze di escape ANSI. Le righe di debug del runner vengono scartate (`None`).
pub(crate) fn clean_line(raw: &str) -> Option<String> {
    let line = raw.trim_start_matches('\u{feff}').trim_end_matches('\r');
    let line = strip_timestamp(line);
    if line.starts_with("##[debug]") {
        return None;
    }
    Some(strip_ansi(line))
}

/// Toglie il timestamp ISO 8601 che Actions antepone a ogni riga
/// (`2026-12-14T16:46:52.4930202Z `).
fn strip_timestamp(line: &str) -> &str {
    let bytes = line.as_bytes();
    let looks_like = bytes.len() > 20
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[..4].iter().all(u8::is_ascii_digit);
    if !looks_like {
        return line;
    }
    match line.find("Z ") {
        Some(end) if end < 40 => &line[end + 2..],
        _ => line,
    }
}

/// Toglie le sequenze CSI (`ESC [ … lettera`) e gli altri escape a due caratteri.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('[') => {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() || next == '~' {
                        break;
                    }
                }
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    out
}

/// Job falliti di un run.
async fn failed_jobs(
    api: &GithubApi,
    import: &CiImport,
    run: &CiRun,
) -> Result<Vec<ApiJob>, OpError> {
    let page = api
        .get_json::<JobsPage>(&format!(
            "/repos/{}/{}/actions/runs/{}/jobs?filter=latest&per_page=100",
            import.owner, import.repo, run.id
        ))
        .await?;
    Ok(page
        .value
        .jobs
        .into_iter()
        .filter(|j| failed(j.conclusion.as_deref()))
        .collect())
}

pub(crate) async fn execute(
    ctx: &StepContext,
    import: &CiImport,
) -> Result<Option<String>, OpError> {
    let api: Arc<GithubApi> = ctx
        .inner
        .github
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .ok_or_else(|| {
            OpError::new(codes::GH_AUTH).with_detail("nessun token GitHub disponibile")
        })?;
    let log = &ctx.log;
    log.system(&format!(
        "Repository {}/{} · branch {} · HEAD locale {}",
        import.owner,
        import.repo,
        import.branch,
        import
            .local_head
            .as_deref()
            .map_or("—", |h| h.get(..7).unwrap_or(h))
    ));
    let mut summaries = Vec::new();
    let mut location: Option<ErrorLocation> = None;
    for run in &import.runs {
        if ctx.cancel.is_cancelled() {
            return Err(OpError::new(codes::CANCELLED));
        }
        log.system(&format!(
            "── {} #{} (tentativo {}) · {} · commit {} · {}",
            run.workflow,
            run.number,
            run.attempt,
            run.event,
            run.head_sha.get(..7).unwrap_or(&run.head_sha),
            run.url
        ));
        let jobs = failed_jobs(&api, import, run).await?;
        if jobs.is_empty() {
            log.system("Nessun job fallito nel run (fallito all'avvio o annullato).");
            summaries.push(format!("{} #{}", run.workflow, run.number));
        }
        for job in jobs.iter().take(MAX_JOBS_PER_RUN) {
            let step = job
                .steps
                .iter()
                .find(|s| failed(s.conclusion.as_deref()))
                .map(|s| s.name.clone());
            log.system(&format!(
                "── Job «{}»{} · {}",
                job.name,
                step.as_deref()
                    .map(|s| format!(" · step fallito «{s}»"))
                    .unwrap_or_default(),
                job.html_url.as_deref().unwrap_or(&run.url)
            ));
            if location.is_none() {
                location = Some(ErrorLocation {
                    step: Some(match &step {
                        Some(step) => format!("{} › {step}", job.name),
                        None => job.name.clone(),
                    }),
                    file: run.path.clone(),
                    line: None,
                });
            }
            summaries.push(match &step {
                Some(step) => format!("{} #{} · {} › {step}", run.workflow, run.number, job.name),
                None => format!("{} #{} · {}", run.workflow, run.number, job.name),
            });
            match api
                .job_log(&import.owner, &import.repo, job.id, MAX_LOG_BYTES)
                .await
            {
                Ok(text) => {
                    for line in text.lines().filter_map(clean_line) {
                        log.push(Stream::Out, &line);
                    }
                }
                // Limite o rete: errore transitorio, lo step viene ritentato.
                Err(err) if err.retryable => return Err(err),
                Err(err) => log.system(&format!("Log del job non disponibile: {err}")),
            }
        }
        if jobs.len() > MAX_JOBS_PER_RUN {
            log.system(&format!(
                "Altri {} job falliti: vedi il run su GitHub.",
                jobs.len() - MAX_JOBS_PER_RUN
            ));
        }
    }
    let links: Vec<&str> = import.runs.iter().map(|r| r.url.as_str()).collect();
    let mut error = OpError::new(codes::GH_CI_FAILED).with_detail(format!(
        "{} · {}",
        summaries.join("; "),
        links.join(" ")
    ));
    error.location = location;
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_log_lines_are_cleaned() {
        assert_eq!(
            clean_line("\u{feff}2026-12-14T16:46:52.4930202Z test result: FAILED."),
            Some("test result: FAILED.".into())
        );
        assert_eq!(
            clean_line(
                "2026-12-14T16:46:52.4922940Z \u{1b}[1m\u{1b}[91merror\u{1b}[0m: test failed"
            ),
            Some("error: test failed".into())
        );
        assert_eq!(
            clean_line("2026-12-14T16:43:53.9656833Z ##[debug]Starting"),
            None
        );
        assert_eq!(
            clean_line("riga senza timestamp\r"),
            Some("riga senza timestamp".into())
        );
        assert_eq!(clean_line(""), Some(String::new()));
    }
}
