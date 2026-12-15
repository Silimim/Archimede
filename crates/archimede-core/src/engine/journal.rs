//! Journal SQLite di job e step (§8.8): ogni transizione è scritta qui **prima** di
//! essere applicata in memoria o notificata alla UI.

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::model::{JobStatus, OpenError, ServiceRef, StepStatus};
use super::steps::{JobRecord, StepRecord};
use crate::{Error, Result};

/// Valore di un enum serializzato come stringa (`"running"`).
fn enum_str<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => s,
        Ok(other) => other.to_string(),
        Err(_) => String::new(),
    }
}

fn parse_enum<T: DeserializeOwned>(text: &str) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(text.to_owned())).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into())
    })
}

fn to_json<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

fn from_json<T: DeserializeOwned>(text: &str) -> rusqlite::Result<T> {
    serde_json::from_str(text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into())
    })
}

/// Inserisce un job con tutti i suoi step (in una transazione).
///
/// # Errors
///
/// Errori del database o di serializzazione.
pub fn insert_job(conn: &mut Connection, job: &JobRecord) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO jobs (id, kind, title, node_id, operation, policy, status, parent_id,
                           followups, created_at, started_at, finished_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            job.id,
            enum_str(&job.kind()),
            job.title,
            job.node_id,
            to_json(&job.operation)?,
            enum_str(&job.policy),
            enum_str(&job.status),
            job.parent_id,
            to_json(&job.followups)?,
            job.created_at,
            job.started_at,
            job.finished_at,
        ],
    )?;
    for step in &job.steps {
        tx.execute(
            "INSERT INTO job_steps (job_id, id, seq, service_id, service_name, service_path,
                                    project_name, label, action, resource, depends_on, status,
                                    attempts, note, error, data, started_at, finished_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                job.id,
                step.id,
                step.seq,
                step.service.id,
                step.service.name,
                step.service.path,
                step.service.project,
                step.label,
                to_json(&step.action)?,
                enum_str(&step.action.resource()),
                to_json(&step.depends_on)?,
                enum_str(&step.status),
                step.attempts,
                step.note,
                step.error.as_ref().map(to_json).transpose()?,
                to_json(&step.data)?,
                step.started_at,
                step.finished_at,
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Aggiorna lo stato di un job.
///
/// # Errors
///
/// Errori del database.
pub fn update_job(conn: &Connection, job: &JobRecord) -> Result<()> {
    conn.execute(
        "UPDATE jobs SET status = ?2, started_at = ?3, finished_at = ?4, followups = ?5
         WHERE id = ?1",
        params![
            job.id,
            enum_str(&job.status),
            job.started_at,
            job.finished_at,
            to_json(&job.followups)?,
        ],
    )?;
    Ok(())
}

/// Aggiorna uno step.
///
/// # Errors
///
/// Errori del database.
pub fn update_step(conn: &Connection, job_id: &str, step: &StepRecord) -> Result<()> {
    conn.execute(
        "UPDATE job_steps SET status = ?3, attempts = ?4, note = ?5, error = ?6, data = ?7,
                              started_at = ?8, finished_at = ?9
         WHERE job_id = ?1 AND id = ?2",
        params![
            job_id,
            step.id,
            enum_str(&step.status),
            step.attempts,
            step.note,
            step.error.as_ref().map(to_json).transpose()?,
            to_json(&step.data)?,
            step.started_at,
            step.finished_at,
        ],
    )?;
    Ok(())
}

const JOB_COLUMNS: &str = "id, title, node_id, operation, policy, status, parent_id, followups,
                           created_at, started_at, finished_at, logs_purged";

fn job_from_row(row: &Row<'_>) -> rusqlite::Result<JobRecord> {
    Ok(JobRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        node_id: row.get(2)?,
        operation: from_json(&row.get::<_, String>(3)?)?,
        policy: parse_enum(&row.get::<_, String>(4)?)?,
        status: parse_enum(&row.get::<_, String>(5)?)?,
        parent_id: row.get(6)?,
        followups: from_json(&row.get::<_, String>(7)?)?,
        created_at: row.get(8)?,
        started_at: row.get(9)?,
        finished_at: row.get(10)?,
        logs_purged: row.get(11)?,
        steps: Vec::new(),
    })
}

fn load_steps(conn: &Connection, job_id: &str) -> Result<Vec<StepRecord>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, seq, service_id, service_name, service_path, project_name, label, action,
                depends_on, status, attempts, note, error, data, started_at, finished_at
         FROM job_steps WHERE job_id = ?1 ORDER BY seq",
    )?;
    let steps = stmt
        .query_map([job_id], |row| {
            Ok(StepRecord {
                id: row.get(0)?,
                seq: row.get(1)?,
                service: ServiceRef {
                    id: row.get(2)?,
                    name: row.get(3)?,
                    path: row.get(4)?,
                    project: row.get(5)?,
                },
                label: row.get(6)?,
                action: from_json(&row.get::<_, String>(7)?)?,
                depends_on: from_json(&row.get::<_, String>(8)?)?,
                status: parse_enum(&row.get::<_, String>(9)?)?,
                attempts: row.get(10)?,
                note: row.get(11)?,
                error: row
                    .get::<_, Option<String>>(12)?
                    .map(|e| from_json(&e))
                    .transpose()?,
                data: from_json(&row.get::<_, String>(13)?)?,
                started_at: row.get(14)?,
                finished_at: row.get(15)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(steps)
}

/// Un job con i suoi step.
///
/// # Errors
///
/// `JOB_NOT_FOUND` se non esiste; errori del database.
pub fn load_job(conn: &Connection, job_id: &str) -> Result<JobRecord> {
    let mut job = conn
        .query_row(
            &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1"),
            [job_id],
            job_from_row,
        )
        .optional()?
        .ok_or_else(|| Error::not_found("JOB_NOT_FOUND", format!("job {job_id} non trovato")))?;
    job.steps = load_steps(conn, job_id)?;
    Ok(job)
}

/// Gli ultimi `limit` job, dal più recente.
///
/// # Errors
///
/// Errori del database.
pub fn list_jobs(conn: &Connection, limit: u32) -> Result<Vec<JobRecord>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {JOB_COLUMNS} FROM jobs ORDER BY created_at DESC, id DESC LIMIT ?1"
    ))?;
    let mut jobs = stmt
        .query_map([limit], job_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for job in &mut jobs {
        job.steps = load_steps(conn, &job.id)?;
    }
    Ok(jobs)
}

/// Step che erano in esecuzione quando l'app si è chiusa (per ripulire i lock).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterruptedStep {
    /// Job.
    pub job_id: String,
    /// Step.
    pub step_id: String,
    /// Percorso del repository.
    pub service_path: String,
    /// Inizio dello step (ms).
    pub started_at: Option<i64>,
}

/// Al riavvio: i job rimasti `running` diventano `interrupted`, e così i loro step non
/// conclusi. Restituisce gli step che erano in esecuzione.
///
/// # Errors
///
/// Errori del database.
pub fn mark_interrupted(
    conn: &mut Connection,
    now: i64,
) -> Result<(Vec<String>, Vec<InterruptedStep>)> {
    let tx = conn.transaction()?;
    let running = enum_str(&JobStatus::Running);
    let jobs: Vec<String> = tx
        .prepare("SELECT id FROM jobs WHERE status = ?1")?
        .query_map([&running], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let active: Vec<String> = [StepStatus::Running, StepStatus::Retrying]
        .iter()
        .map(enum_str)
        .collect();
    let mut steps = Vec::new();
    for job in &jobs {
        let mut stmt = tx.prepare(
            "SELECT id, service_path, started_at FROM job_steps
             WHERE job_id = ?1 AND status IN (?2, ?3)",
        )?;
        let rows = stmt.query_map(params![job, active[0], active[1]], |r| {
            Ok(InterruptedStep {
                job_id: job.clone(),
                step_id: r.get(0)?,
                service_path: r.get(1)?,
                started_at: r.get(2)?,
            })
        })?;
        for row in rows {
            steps.push(row?);
        }
        drop(stmt);
        let unfinished: Vec<String> = [
            StepStatus::Pending,
            StepStatus::Queued,
            StepStatus::Running,
            StepStatus::Retrying,
        ]
        .iter()
        .map(enum_str)
        .collect();
        tx.execute(
            "UPDATE job_steps SET status = ?2, finished_at = ?3
             WHERE job_id = ?1 AND status IN (?4, ?5, ?6, ?7)",
            params![
                job,
                enum_str(&StepStatus::Interrupted),
                now,
                unfinished[0],
                unfinished[1],
                unfinished[2],
                unfinished[3]
            ],
        )?;
        tx.execute(
            "UPDATE jobs SET status = ?2, finished_at = ?3 WHERE id = ?1",
            params![job, enum_str(&JobStatus::Interrupted), now],
        )?;
    }
    tx.commit()?;
    Ok((jobs, steps))
}

/// Registra i job i cui log sono stati eliminati.
///
/// # Errors
///
/// Errori del database.
pub fn mark_logs_purged(conn: &Connection, job_ids: &[String]) -> Result<()> {
    for id in job_ids {
        conn.execute("UPDATE jobs SET logs_purged = 1 WHERE id = ?1", [id])?;
    }
    Ok(())
}

/// Apre (o sostituisce) un errore su un servizio.
///
/// # Errors
///
/// Errori del database.
pub fn set_open_error(conn: &Connection, error: &OpenError) -> Result<()> {
    #[allow(clippy::cast_possible_truncation)]
    let created = error.created_at as i64;
    conn.execute(
        "INSERT INTO open_errors (service_id, slot, job_id, step_id, code, message, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (service_id, slot) DO UPDATE SET
            job_id = excluded.job_id, step_id = excluded.step_id, code = excluded.code,
            message = excluded.message, created_at = excluded.created_at",
        params![
            error.service_id,
            error.slot,
            error.job_id,
            error.step_id,
            error.code,
            error.message,
            created,
        ],
    )?;
    Ok(())
}

/// Chiude gli errori di un servizio per i tipi indicati. Restituisce quanti ne ha chiusi.
///
/// # Errors
///
/// Errori del database.
pub fn clear_open_errors(conn: &Connection, service_id: &str, slots: &[&str]) -> Result<usize> {
    let mut n = 0;
    for slot in slots {
        n += conn.execute(
            "DELETE FROM open_errors WHERE service_id = ?1 AND slot = ?2",
            params![service_id, slot],
        )?;
    }
    Ok(n)
}

/// Il fallimento della CI con questa chiave è già stato importato.
///
/// # Errors
///
/// Errori del database.
pub fn ci_import_exists(conn: &Connection, key: &str) -> Result<bool> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM github_ci_imports WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

/// Registra l'import di un fallimento della CI.
///
/// # Errors
///
/// Errori del database.
pub fn record_ci_import(
    conn: &Connection,
    key: &str,
    service_id: &str,
    job_id: &str,
    created_at: i64,
) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO github_ci_imports (key, service_id, job_id, created_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![key, service_id, job_id, created_at],
    )?;
    Ok(())
}

/// Archivia tutti gli errori dei servizi indicati.
///
/// # Errors
///
/// Errori del database.
pub fn archive_open_errors(conn: &Connection, service_ids: &[String]) -> Result<usize> {
    let mut n = 0;
    for id in service_ids {
        n += conn.execute("DELETE FROM open_errors WHERE service_id = ?1", [id])?;
    }
    Ok(n)
}

/// Tutti gli errori aperti.
///
/// # Errors
///
/// Errori del database.
pub fn load_open_errors(conn: &Connection) -> Result<Vec<OpenError>> {
    let mut stmt = conn.prepare(
        "SELECT service_id, slot, job_id, step_id, code, message, created_at
         FROM open_errors ORDER BY created_at",
    )?;
    let errors = stmt
        .query_map([], |r| {
            Ok(OpenError {
                service_id: r.get(0)?,
                slot: r.get(1)?,
                job_id: r.get(2)?,
                step_id: r.get(3)?,
                code: r.get(4)?,
                message: r.get(5)?,
                #[allow(clippy::cast_precision_loss)]
                created_at: r.get::<_, i64>(6)? as f64,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use crate::engine::model::{DirtyPolicy, ExecutionPolicy, Followups, Operation, StepData};
    use crate::engine::steps::StepAction;
    use crate::errors::{OpError, codes};

    fn job(id: &str, status: JobStatus) -> JobRecord {
        let step = |n: u32, status| StepRecord {
            id: format!("s{n}"),
            seq: n,
            service: ServiceRef {
                id: format!("c:/p/s{n}"),
                name: format!("s{n}"),
                path: format!("C:\\p\\s{n}"),
                project: "P".into(),
            },
            label: "Pull".into(),
            action: StepAction::GitPull { stash: None },
            depends_on: vec![],
            status,
            attempts: 0,
            note: None,
            error: None,
            data: StepData::default(),
            started_at: None,
            finished_at: None,
        };
        JobRecord {
            id: id.into(),
            title: "Pull · P".into(),
            node_id: Some("c:/p".into()),
            operation: Operation::Pull {
                dirty: DirtyPolicy::Block,
            },
            policy: ExecutionPolicy::ContinueOnError,
            status,
            parent_id: None,
            followups: Followups::default(),
            created_at: 1000,
            started_at: Some(1000),
            finished_at: None,
            logs_purged: false,
            steps: vec![
                step(1, StepStatus::Succeeded),
                step(2, StepStatus::Running),
                step(3, StepStatus::Pending),
            ],
        }
    }

    #[test]
    fn jobs_round_trip() {
        let mut db = Database::open_in_memory().unwrap();
        let mut original = job("j1", JobStatus::Running);
        insert_job(db.connection_mut(), &original).unwrap();
        assert_eq!(load_job(db.connection(), "j1").unwrap(), original);

        let step = original.step_mut("s2").unwrap();
        step.status = StepStatus::Failed;
        step.attempts = 2;
        step.error = Some(OpError::new(codes::GIT_NETWORK));
        step.data.start_branch = Some("main".into());
        let step = step.clone();
        update_step(db.connection(), "j1", &step).unwrap();
        original.status = JobStatus::PartiallyFailed;
        original.finished_at = Some(2000);
        original.followups.rollback = Some("j2".into());
        update_job(db.connection(), &original).unwrap();
        assert_eq!(load_job(db.connection(), "j1").unwrap(), original);

        let err = load_job(db.connection(), "nessuno").unwrap_err();
        assert_eq!(err.code(), "JOB_NOT_FOUND");
    }

    #[test]
    fn running_jobs_become_interrupted() {
        let mut db = Database::open_in_memory().unwrap();
        insert_job(db.connection_mut(), &job("j1", JobStatus::Running)).unwrap();
        let mut done = job("j0", JobStatus::Succeeded);
        done.created_at = 500;
        insert_job(db.connection_mut(), &done).unwrap();

        let (jobs, steps) = mark_interrupted(db.connection_mut(), 5000).unwrap();
        assert_eq!(jobs, vec!["j1"]);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].step_id, "s2");

        let j1 = load_job(db.connection(), "j1").unwrap();
        assert_eq!(j1.status, JobStatus::Interrupted);
        assert_eq!(j1.finished_at, Some(5000));
        let statuses: Vec<StepStatus> = j1.steps.iter().map(|s| s.status).collect();
        assert_eq!(
            statuses,
            vec![
                StepStatus::Succeeded,
                StepStatus::Interrupted,
                StepStatus::Interrupted
            ]
        );
        // I job conclusi non si toccano.
        assert_eq!(
            load_job(db.connection(), "j0").unwrap().status,
            JobStatus::Succeeded
        );
        let listed = list_jobs(db.connection(), 10).unwrap();
        assert_eq!(
            listed.iter().map(|j| j.id.as_str()).collect::<Vec<_>>(),
            vec!["j1", "j0"]
        );
    }

    #[test]
    fn open_errors_are_replaced_cleared_and_archived() {
        let db = Database::open_in_memory().unwrap();
        let err = |slot: &str, code: &str| OpenError {
            service_id: "svc".into(),
            slot: slot.into(),
            job_id: "j1".into(),
            step_id: "s1".into(),
            code: code.into(),
            message: "m".into(),
            created_at: 10.0,
        };
        set_open_error(db.connection(), &err("git_pull", codes::GIT_NETWORK)).unwrap();
        set_open_error(
            db.connection(),
            &err("git_pull", codes::GIT_NOT_FAST_FORWARD),
        )
        .unwrap();
        set_open_error(db.connection(), &err("git_branch", codes::GIT_UNKNOWN)).unwrap();
        let open = load_open_errors(db.connection()).unwrap();
        assert_eq!(open.len(), 2);
        assert!(open.iter().any(|e| e.code == codes::GIT_NOT_FAST_FORWARD));

        assert_eq!(
            clear_open_errors(db.connection(), "svc", &["git_fetch", "git_pull"]).unwrap(),
            1
        );
        assert_eq!(
            archive_open_errors(db.connection(), &["svc".to_owned()]).unwrap(),
            1
        );
        assert!(load_open_errors(db.connection()).unwrap().is_empty());
    }
}
