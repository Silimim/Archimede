//! Controllo periodico di GitHub (§10): stato di GitHub Actions e pull request aperte del
//! branch corrente di ogni servizio.
//!
//! - Si controllano **solo i servizi visibili** nella UI e **solo con la finestra attiva**:
//!   a finestra nascosta o senza focus il ciclo resta fermo su una notifica, senza timer
//!   (CPU a riposo ~0%). I servizi "di sfondo" (dentro le bolle a schermo di progetti e
//!   gruppi) si controllano solo ogni 5 minuti e senza PR: basta per accorgersi di una CI
//!   fallita, che diventa un errore e colora la bolla del progetto.
//! - **Polling adattivo** per servizio: CI in corso → ogni 20 s; stato cambiato da poco →
//!   ogni minuto; altrimenti ogni 5 minuti. Le PR si rileggono ogni 5 minuti. Errori con
//!   backoff esponenziale; con poche richieste rimaste gli intervalli si allungano, con il
//!   limite esaurito si attende la fine della finestra (`GH_RATE_LIMIT`).
//! - Tutte le richieste sono condizionali (ETag, [`GithubApi`]): uno stato invariato costa
//!   un `304`, che non consuma il limite primario.
//! - Un cambio di branch o di HEAD rilegge subito il servizio.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::runtime::Handle;
use tokio::sync::{Notify, Semaphore};

use super::api::{GithubApi, encode_component};
use super::model::{
    ApiPull, CiRun, CiState, GithubIssue, GithubServiceStatus, RateLimitInfo, RunsPage,
    latest_per_workflow, overall, pulls_view,
};
use crate::errors::{OpError, codes};
use crate::model::WorkspaceTree;

/// Un servizio da controllare: repository GitHub e branch corrente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiTarget {
    /// Servizio.
    pub service_id: String,
    /// Proprietario.
    pub owner: String,
    /// Repository.
    pub repo: String,
    /// Branch corrente.
    pub branch: String,
    /// HEAD locale.
    pub head: Option<String>,
}

/// I servizi con un remote GitHub e un branch (HEAD staccato: nessun controllo).
pub fn targets_from_tree(tree: &WorkspaceTree) -> Vec<CiTarget> {
    tree.projects
        .iter()
        .flat_map(|p| &p.services)
        .filter_map(|s| {
            let git = s.git.as_ref()?;
            let github = git.github.as_ref()?;
            let branch = git
                .branch
                .clone()
                .filter(|_| !git.detached && !git.unborn)?;
            Some(CiTarget {
                service_id: s.id.clone(),
                owner: github.owner.clone(),
                repo: github.repo.clone(),
                branch,
                head: git.head.clone(),
            })
        })
        .collect()
}

/// Un run fallito da importare come errore (`GH_CI_FAILED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiFailure {
    /// Servizio.
    pub service_id: String,
    /// Proprietario.
    pub owner: String,
    /// Repository.
    pub repo: String,
    /// Branch.
    pub branch: String,
    /// HEAD locale al momento del controllo.
    pub local_head: Option<String>,
    /// Ultimi run falliti (uno per workflow).
    pub runs: Vec<CiRun>,
}

impl CiFailure {
    /// Chiave che identifica questo fallimento (servizio, run e tentativi): lo stesso
    /// fallimento non viene importato due volte.
    pub fn key(&self) -> String {
        let mut runs: Vec<String> = self
            .runs
            .iter()
            .map(|r| format!("{}:{}", r.id, r.attempt))
            .collect();
        runs.sort();
        format!("{}|{}", self.service_id, runs.join(","))
    }
}

/// Evento del monitor verso la shell.
#[derive(Debug, Clone)]
pub enum GithubEvent {
    /// Stato aggiornato di un servizio.
    Status(GithubServiceStatus),
    /// La CI del branch è fallita: va importata come errore.
    CiFailed(CiFailure),
    /// La CI del branch è di nuovo verde: l'errore `GH_CI_FAILED` si chiude.
    CiRecovered {
        /// Servizio.
        service_id: String,
    },
    /// Nuovo stato del limite di richieste.
    Rate(RateLimitInfo),
}

/// Destinatario degli eventi (chiamato senza lock attivi).
pub type GithubSink = Arc<dyn Fn(GithubEvent) + Send + Sync>;

/// Intervalli del polling adattivo.
#[derive(Debug, Clone, Copy)]
pub struct MonitorConfig {
    /// CI in corso.
    pub active: Duration,
    /// Stato cambiato da meno di `recent_window`.
    pub recent: Duration,
    /// Finestra in cui uno stato cambiato si considera recente.
    pub recent_window: Duration,
    /// Stato stabile.
    pub idle: Duration,
    /// Pull request.
    pub pulls: Duration,
    /// Primo intervallo dopo un errore (raddoppia a ogni errore).
    pub backoff: Duration,
    /// Backoff massimo.
    pub max_backoff: Duration,
    /// Richieste contemporanee.
    pub concurrency: usize,
    /// Sotto questa frazione di richieste rimaste gli intervalli si moltiplicano per 4.
    pub low_rate_fraction: f64,
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            active: Duration::from_secs(20),
            recent: Duration::from_secs(60),
            recent_window: Duration::from_secs(600),
            idle: Duration::from_secs(300),
            pulls: Duration::from_secs(300),
            backoff: Duration::from_secs(30),
            max_backoff: Duration::from_secs(900),
            concurrency: 4,
            low_rate_fraction: 0.1,
        }
    }
}

#[derive(Debug)]
struct Entry {
    target: CiTarget,
    next_runs: Instant,
    next_pulls: Instant,
    failures: u32,
    status: Option<GithubServiceStatus>,
    changed_at: Instant,
    failure_key: Option<String>,
    in_flight: bool,
}

impl Entry {
    fn new(target: CiTarget, now: Instant) -> Self {
        Self {
            target,
            next_runs: now,
            next_pulls: now,
            failures: 0,
            status: None,
            changed_at: now,
            failure_key: None,
            in_flight: false,
        }
    }
}

#[derive(Debug, Default)]
struct State {
    entries: BTreeMap<String, Entry>,
    visible: BTreeSet<String>,
    background: BTreeSet<String>,
    forced: BTreeSet<String>,
    active: bool,
    /// Pausa globale per limite esaurito.
    paused_until: Option<Instant>,
    running: bool,
}

struct Inner {
    state: Mutex<State>,
    notify: Notify,
    api: RwLock<Option<Arc<GithubApi>>>,
    sink: GithubSink,
    config: MonitorConfig,
    rt: Handle,
    semaphore: Arc<Semaphore>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// Il monitor di GitHub. Clonabile: le copie condividono lo stato.
#[derive(Clone)]
pub struct GithubMonitor {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for GithubMonitor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GithubMonitor").finish_non_exhaustive()
    }
}

impl GithubMonitor {
    /// Crea il monitor e avvia il suo ciclo sul runtime indicato. Resta fermo finché non ci
    /// sono un client ([`GithubMonitor::set_api`]), servizi visibili e la finestra attiva.
    pub fn start(sink: GithubSink, config: MonitorConfig, rt: Handle) -> Self {
        let inner = Arc::new(Inner {
            state: Mutex::default(),
            notify: Notify::new(),
            api: RwLock::new(None),
            sink,
            config,
            rt: rt.clone(),
            semaphore: Arc::new(Semaphore::new(config.concurrency.max(1))),
        });
        let monitor = Self { inner };
        rt.spawn(run(Arc::clone(&monitor.inner)));
        monitor
    }

    /// Imposta (o toglie) il client autenticato. Gli stati vengono riletti subito.
    pub fn set_api(&self, api: Option<Arc<GithubApi>>) {
        *self
            .inner
            .api
            .write()
            .unwrap_or_else(PoisonError::into_inner) = api;
        {
            let mut state = lock(&self.inner.state);
            let now = Instant::now();
            state.paused_until = None;
            for entry in state.entries.values_mut() {
                entry.next_runs = now;
                entry.next_pulls = now;
                entry.failures = 0;
            }
        }
        self.inner.notify.notify_one();
    }

    /// Client corrente.
    pub fn api(&self) -> Option<Arc<GithubApi>> {
        self.inner
            .api
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Aggiorna i servizi controllabili (dall'albero del workspace). Un servizio con branch
    /// o HEAD cambiati viene riletto subito; quelli spariti vengono dimenticati.
    pub fn set_targets(&self, targets: Vec<CiTarget>) {
        let now = Instant::now();
        let mut wake = false;
        {
            let mut state = lock(&self.inner.state);
            let incoming: HashMap<String, CiTarget> = targets
                .into_iter()
                .map(|t| (t.service_id.clone(), t))
                .collect();
            state.entries.retain(|id, _| incoming.contains_key(id));
            for (id, target) in incoming {
                match state.entries.get_mut(&id) {
                    Some(entry) if entry.target == target => {}
                    Some(entry) => {
                        let branch_changed = entry.target.branch != target.branch
                            || entry.target.repo != target.repo
                            || entry.target.owner != target.owner;
                        entry.target = target;
                        entry.next_runs = now;
                        entry.changed_at = now;
                        if branch_changed {
                            entry.next_pulls = now;
                            entry.status = None;
                            entry.failure_key = None;
                        }
                        wake = true;
                    }
                    None => {
                        state.entries.insert(id, Entry::new(target, now));
                        wake = true;
                    }
                }
            }
        }
        if wake {
            self.inner.notify.notify_one();
        }
    }

    /// Servizi visibili nella UI (bolle dei servizi, servizio nell'inspector), servizi di
    /// sfondo (dentro le bolle di progetti e gruppi a schermo) e finestra attiva (visibile
    /// e con il focus).
    pub fn set_watch(&self, visible: BTreeSet<String>, background: BTreeSet<String>, active: bool) {
        {
            let mut state = lock(&self.inner.state);
            if state.visible == visible && state.background == background && state.active == active
            {
                return;
            }
            state.visible = visible;
            state.background = background;
            state.active = active;
        }
        self.inner.notify.notify_one();
    }

    /// Rilegge subito un servizio (richiesta esplicita, anche se non visibile).
    pub fn refresh(&self, service_id: &str) {
        {
            let mut state = lock(&self.inner.state);
            let now = Instant::now();
            if let Some(entry) = state.entries.get_mut(service_id) {
                entry.next_runs = now;
                entry.next_pulls = now;
            }
            state.forced.insert(service_id.to_owned());
        }
        self.inner.notify.notify_one();
    }

    /// Ultimi stati noti.
    pub fn statuses(&self) -> Vec<GithubServiceStatus> {
        lock(&self.inner.state)
            .entries
            .values()
            .filter_map(|e| e.status.clone())
            .collect()
    }

    /// Il ciclo sta controllando servizi (per i test e la diagnostica).
    pub fn is_polling(&self) -> bool {
        lock(&self.inner.state).running
    }
}

/// Un servizio da controllare ora.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Due {
    id: String,
    /// Rileggere anche le PR.
    pulls: bool,
    /// Visibile o richiesto: polling adattivo completo (altrimenti di sfondo).
    focused: bool,
}

/// Servizi da controllare ora e attesa fino al prossimo controllo (`None`: nessun timer).
fn due(state: &State, has_api: bool, now: Instant) -> (Vec<Due>, Option<Duration>) {
    if !has_api {
        return (Vec::new(), None);
    }
    if let Some(until) = state.paused_until
        && until > now
    {
        return (Vec::new(), Some(until - now));
    }
    let mut ready = Vec::new();
    let mut next: Option<Instant> = None;
    for (id, entry) in &state.entries {
        let forced = state.forced.contains(id);
        let focused = forced || (state.active && state.visible.contains(id));
        let wanted = focused || (state.active && state.background.contains(id));
        if !wanted || entry.in_flight {
            continue;
        }
        // Le PR servono solo nell'inspector: per lo sfondo conta solo la CI.
        let at = if focused {
            entry.next_runs.min(entry.next_pulls)
        } else {
            entry.next_runs
        };
        if at <= now {
            ready.push(Due {
                id: id.clone(),
                pulls: focused && entry.next_pulls <= now,
                focused,
            });
        } else {
            next = Some(next.map_or(at, |n| n.min(at)));
        }
    }
    (ready, next.map(|n| n - now))
}

async fn run(inner: Arc<Inner>) {
    loop {
        let has_api = inner
            .api
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some();
        let now = Instant::now();
        let (ready, wait) = {
            let mut state = lock(&inner.state);
            let (ready, wait) = due(&state, has_api, now);
            for item in &ready {
                if let Some(entry) = state.entries.get_mut(&item.id) {
                    entry.in_flight = true;
                }
                state.forced.remove(&item.id);
            }
            state.running = !ready.is_empty();
            (ready, wait)
        };
        if ready.is_empty() {
            match wait {
                Some(wait) => {
                    tokio::select! {
                        () = tokio::time::sleep(wait) => {}
                        () = inner.notify.notified() => {}
                    }
                }
                None => inner.notify.notified().await,
            }
            continue;
        }
        let mut tasks = tokio::task::JoinSet::new();
        for item in ready {
            let task_inner = Arc::clone(&inner);
            tasks.spawn_on(
                async move {
                    let Ok(_permit) = Arc::clone(&task_inner.semaphore).acquire_owned().await
                    else {
                        return;
                    };
                    poll(&task_inner, &item.id, item.pulls, item.focused).await;
                },
                &inner.rt,
            );
        }
        while tasks.join_next().await.is_some() {}
    }
}

/// Esito della lettura di un servizio.
struct PollOutcome {
    runs: Vec<CiRun>,
    pulls: Option<Vec<super::model::PullRequestInfo>>,
}

async fn fetch(
    api: &GithubApi,
    target: &CiTarget,
    with_pulls: bool,
) -> Result<PollOutcome, OpError> {
    let (owner, repo) = (&target.owner, &target.repo);
    let branch = encode_component(&target.branch);
    let runs = api
        .get_json::<RunsPage>(&format!(
            "/repos/{owner}/{repo}/actions/runs?branch={branch}&per_page=30&exclude_pull_requests=true"
        ))
        .await?;
    let pulls = if with_pulls {
        let head = encode_component(&format!("{owner}:{}", target.branch));
        let pulls = api
            .get_json::<Vec<ApiPull>>(&format!(
                "/repos/{owner}/{repo}/pulls?state=open&head={head}&per_page=10"
            ))
            .await?;
        Some(pulls_view(&pulls.value))
    } else {
        None
    };
    Ok(PollOutcome {
        runs: latest_per_workflow(&runs.value.workflow_runs),
        pulls,
    })
}

async fn poll(inner: &Arc<Inner>, id: &str, with_pulls: bool, focused: bool) {
    let api = inner
        .api
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let target = lock(&inner.state).entries.get(id).map(|e| e.target.clone());
    let (Some(api), Some(target)) = (api, target) else {
        if let Some(entry) = lock(&inner.state).entries.get_mut(id) {
            entry.in_flight = false;
        }
        return;
    };
    let result = fetch(&api, &target, with_pulls).await;
    let rate = api.rate();
    let config = inner.config;
    let now = Instant::now();
    let mut events = Vec::new();
    {
        let mut state = lock(&inner.state);
        let low_rate = rate.as_ref().is_some_and(|r| {
            r.limit > 0 && f64::from(r.remaining) < f64::from(r.limit) * config.low_rate_fraction
        });
        let Some(entry) = state.entries.get_mut(id) else {
            return;
        };
        entry.in_flight = false;
        if entry.target != target {
            // Branch cambiato durante la lettura: si rilegge subito.
            entry.next_runs = now;
            drop(state);
            inner.notify.notify_one();
            return;
        }
        let mut pause = None;
        match result {
            Ok(outcome) => {
                entry.failures = 0;
                let ci = overall(&outcome.runs);
                let previous = entry.status.clone();
                let pulls = outcome
                    .pulls
                    .or_else(|| previous.as_ref().map(|p| p.pulls.clone()))
                    .unwrap_or_default();
                let head_matches = match (outcome.runs.first(), target.head.as_deref()) {
                    (Some(run), Some(head)) => Some(run.head_sha == head),
                    _ => None,
                };
                let status = GithubServiceStatus {
                    service_id: id.to_owned(),
                    repo: format!("{}/{}", target.owner, target.repo),
                    branch: target.branch.clone(),
                    ci,
                    runs: outcome.runs.clone(),
                    head_matches,
                    pulls,
                    checked_at: Some(now_ms()),
                    issue: None,
                };
                let changed = previous
                    .as_ref()
                    .is_none_or(|p| p.runs != status.runs || p.pulls != status.pulls);
                if changed {
                    entry.changed_at = now;
                }
                let mut interval = if !focused {
                    // Sfondo: abbastanza per vedere una CI fallita, poco per il limite.
                    if ci.is_active() {
                        config.recent
                    } else {
                        config.idle
                    }
                } else if ci.is_active() {
                    config.active
                } else if now.duration_since(entry.changed_at) < config.recent_window {
                    config.recent
                } else {
                    config.idle
                };
                if low_rate {
                    interval *= 4;
                }
                entry.next_runs = now + interval;
                if with_pulls {
                    entry.next_pulls = now
                        + if low_rate {
                            config.pulls * 4
                        } else {
                            config.pulls
                        };
                }
                // Errori della CI: importati una volta per fallimento, chiusi quando torna
                // verde.
                if ci == CiState::Failure {
                    let failure = CiFailure {
                        service_id: id.to_owned(),
                        owner: target.owner.clone(),
                        repo: target.repo.clone(),
                        branch: target.branch.clone(),
                        local_head: target.head.clone(),
                        runs: outcome
                            .runs
                            .iter()
                            .filter(|r| r.state == CiState::Failure)
                            .cloned()
                            .collect(),
                    };
                    let key = failure.key();
                    if entry.failure_key.as_deref() != Some(key.as_str()) {
                        entry.failure_key = Some(key);
                        events.push(GithubEvent::CiFailed(failure));
                    }
                } else if matches!(ci, CiState::Success | CiState::Neutral | CiState::None) {
                    entry.failure_key = None;
                    if previous.as_ref().is_none_or(|p| p.ci != ci) {
                        events.push(GithubEvent::CiRecovered {
                            service_id: id.to_owned(),
                        });
                    }
                }
                entry.status = Some(status.clone());
                events.push(GithubEvent::Status(status));
            }
            Err(err) => {
                entry.failures = entry.failures.saturating_add(1);
                let wait = if err.code == codes::GH_RATE_LIMIT {
                    let wait =
                        Duration::from_millis(u64::from(err.retry_after_ms.unwrap_or(60_000)));
                    pause = Some(now + wait);
                    wait
                } else {
                    let exp = entry.failures.saturating_sub(1).min(10);
                    (config.backoff * 2u32.saturating_pow(exp)).min(config.max_backoff)
                };
                entry.next_runs = now + wait;
                entry.next_pulls = entry.next_pulls.max(now + wait);
                #[allow(clippy::cast_precision_loss)]
                let issue = GithubIssue {
                    code: err.code.clone(),
                    message: err
                        .detail
                        .clone()
                        .map_or_else(|| err.message.clone(), |d| format!("{}: {d}", err.message)),
                    retry_at: Some(now_ms() + wait.as_millis() as f64),
                };
                let mut status = entry.status.clone().unwrap_or_else(|| GithubServiceStatus {
                    service_id: id.to_owned(),
                    repo: format!("{}/{}", target.owner, target.repo),
                    branch: target.branch.clone(),
                    ci: CiState::None,
                    runs: Vec::new(),
                    head_matches: None,
                    pulls: Vec::new(),
                    checked_at: None,
                    issue: None,
                });
                status.issue = Some(issue);
                entry.status = Some(status.clone());
                events.push(GithubEvent::Status(status));
                tracing::debug!(service = %id, code = %err.code, "lettura GitHub fallita");
            }
        }
        if let Some(until) = pause {
            state.paused_until = Some(state.paused_until.map_or(until, |p| p.max(until)));
        }
    }
    if let Some(rate) = rate {
        events.push(GithubEvent::Rate(rate));
    }
    for event in events {
        (inner.sink)(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: &str, branch: &str) -> CiTarget {
        CiTarget {
            service_id: id.into(),
            owner: "acme".into(),
            repo: id.into(),
            branch: branch.into(),
            head: Some("abc".into()),
        }
    }

    fn state_with(ids: &[&str], visible: &[&str], active: bool) -> State {
        let now = Instant::now();
        State {
            entries: ids
                .iter()
                .map(|id| ((*id).to_owned(), Entry::new(target(id, "main"), now)))
                .collect(),
            visible: visible.iter().map(|s| (*s).to_owned()).collect(),
            active,
            ..State::default()
        }
    }

    #[test]
    fn nothing_is_due_without_api_window_or_visibility() {
        let now = Instant::now() + Duration::from_millis(1);
        let state = state_with(&["a", "b"], &["a"], true);
        assert_eq!(due(&state, false, now), (vec![], None));
        let (ready, _) = due(&state, true, now);
        assert_eq!(
            ready,
            vec![Due {
                id: "a".into(),
                pulls: true,
                focused: true
            }],
            "solo i visibili"
        );

        let inactive = state_with(&["a", "b"], &["a", "b"], false);
        assert_eq!(
            due(&inactive, true, now),
            (vec![], None),
            "finestra non attiva: nessun timer"
        );

        let mut forced = state_with(&["a", "b"], &[], false);
        forced.forced.insert("b".into());
        assert_eq!(
            due(&forced, true, now).0,
            vec![Due {
                id: "b".into(),
                pulls: true,
                focused: true
            }]
        );
    }

    #[test]
    fn background_services_skip_pull_requests() {
        let now = Instant::now() + Duration::from_millis(1);
        let mut state = state_with(&["a"], &[], true);
        state.background.insert("a".into());
        assert_eq!(
            due(&state, true, now).0,
            vec![Due {
                id: "a".into(),
                pulls: false,
                focused: false
            }]
        );
        // PR scadute ma CI non ancora: lo sfondo non si sveglia per le PR.
        let entry = state.entries.get_mut("a").unwrap();
        entry.next_runs = now + Duration::from_secs(60);
        let (ready, wait) = due(&state, true, now);
        assert!(ready.is_empty());
        assert_eq!(wait, Some(Duration::from_secs(60)));
    }

    #[test]
    fn rate_limit_pauses_everything() {
        let now = Instant::now();
        let mut state = state_with(&["a"], &["a"], true);
        state.paused_until = Some(now + Duration::from_secs(30));
        let (ready, wait) = due(&state, true, now);
        assert!(ready.is_empty());
        assert_eq!(wait, Some(Duration::from_secs(30)));
    }

    #[test]
    fn failure_keys_ignore_order_and_track_attempts() {
        let run = |id: &str, attempt| CiRun {
            id: id.into(),
            workflow: "ci".into(),
            path: None,
            number: 1,
            attempt,
            state: CiState::Failure,
            event: "push".into(),
            head_sha: "abc".into(),
            title: None,
            url: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        };
        let failure = |runs| CiFailure {
            service_id: "s".into(),
            owner: "o".into(),
            repo: "r".into(),
            branch: "main".into(),
            local_head: None,
            runs,
        };
        assert_eq!(
            failure(vec![run("2", 1), run("1", 1)]).key(),
            failure(vec![run("1", 1), run("2", 1)]).key()
        );
        assert_ne!(
            failure(vec![run("1", 1)]).key(),
            failure(vec![run("1", 2)]).key()
        );
    }
}
