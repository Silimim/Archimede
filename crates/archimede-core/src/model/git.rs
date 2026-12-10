//! Stato git di un servizio (sola lettura) e riferimenti GitHub (§5.1, §10).

use serde::{Deserialize, Serialize};
use specta::Type;

use super::health::{Health, HealthReason, HealthSummary};

/// Stato git di un repository, letto con gix senza processi esterni e senza fetch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    /// Branch corrente (nome breve), assente se HEAD è staccato.
    pub branch: Option<String>,
    /// Commit di HEAD (esadecimale completo), assente in un repo senza commit.
    pub head: Option<String>,
    /// HEAD punta direttamente a un commit.
    pub detached: bool,
    /// Il branch corrente non ha ancora commit.
    pub unborn: bool,
    /// Modifiche non committate su file tracciati (i file non tracciati non contano).
    pub dirty: bool,
    /// Branch upstream (es. `origin/main`), se configurato e presente in locale.
    pub upstream: Option<String>,
    /// Commit locali non presenti sull'upstream (dati locali, senza fetch).
    pub ahead: Option<u32>,
    /// Commit dell'upstream non presenti in locale (dati locali, senza fetch).
    pub behind: Option<u32>,
    /// URL del remote `origin`, senza eventuali credenziali.
    pub remote_url: Option<String>,
    /// Repository GitHub ricavato dal remote.
    pub github: Option<GithubRepo>,
    /// Il servizio è un worktree collegato (`.git` è un file).
    pub linked_worktree: bool,
    /// Letture parziali fallite (es. dirty non calcolabile): lo stato resta utilizzabile.
    pub warnings: Vec<String>,
}

/// Repository GitHub con i link "apri su GitHub".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GithubRepo {
    /// Proprietario (utente o organizzazione).
    pub owner: String,
    /// Nome del repository.
    pub repo: String,
    /// Pagina del repository.
    pub url: String,
    /// Pagina del branch corrente, se c'è un branch.
    pub branch_url: Option<String>,
}

/// Stato di salute di un servizio a partire dalla lettura git.
///
/// - lettura fallita → `warning` con il motivo;
/// - mai letto → `unknown`;
/// - modifiche non committate o branch indietro rispetto all'upstream → `warning`;
/// - altrimenti → `idle`.
pub fn service_health(git: Option<&GitStatus>, git_error: Option<&str>) -> HealthSummary {
    if let Some(message) = git_error {
        return HealthSummary::single(
            Health::Warning,
            vec![HealthReason::GitUnreadable {
                message: message.to_owned(),
            }],
        );
    }
    let Some(git) = git else {
        return HealthSummary::single(Health::Unknown, vec![]);
    };
    let mut reasons = Vec::new();
    if git.dirty {
        reasons.push(HealthReason::Dirty);
    }
    if let Some(commits) = git.behind.filter(|b| *b > 0) {
        reasons.push(HealthReason::Behind { commits });
    }
    let state = if reasons.is_empty() {
        Health::Idle
    } else {
        Health::Warning
    };
    HealthSummary::single(state, reasons)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_repo_is_idle() {
        let git = GitStatus {
            branch: Some("main".into()),
            ahead: Some(3),
            behind: Some(0),
            ..GitStatus::default()
        };
        let health = service_health(Some(&git), None);
        assert_eq!(health.state, Health::Idle);
        assert!(health.reasons.is_empty(), "essere avanti non è un problema");
    }

    #[test]
    fn dirty_and_behind_are_warnings() {
        let git = GitStatus {
            dirty: true,
            behind: Some(2),
            ..GitStatus::default()
        };
        let health = service_health(Some(&git), None);
        assert_eq!(health.state, Health::Warning);
        assert_eq!(
            health.reasons,
            vec![HealthReason::Dirty, HealthReason::Behind { commits: 2 }]
        );
    }

    #[test]
    fn unreadable_and_unknown() {
        let health = service_health(None, Some("repo corrotto"));
        assert_eq!(health.state, Health::Warning);
        assert!(matches!(
            health.reasons.as_slice(),
            [HealthReason::GitUnreadable { .. }]
        ));
        assert_eq!(service_health(None, None).state, Health::Unknown);
    }
}
