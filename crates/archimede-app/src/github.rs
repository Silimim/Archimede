//! GitHub nella shell (§10, Fase 6): autenticazione, monitor della CI e collegamento con
//! l'engine (un run fallito diventa un errore `GH_CI_FAILED`, una CI verde lo chiude).
//!
//! La UI dice quali servizi sono a schermo e se la pagina è visibile (`github_watch`); il
//! focus arriva dagli eventi nativi della finestra: solo con entrambi il monitor interroga
//! GitHub.

use std::collections::BTreeSet;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use archimede_core::adapters::docker::settings::{KeyringStore, SecretStore};
use archimede_core::adapters::github::api::GithubApi;
use archimede_core::adapters::github::auth::{self, GithubAuthStatus, KEYRING_KEY};
use archimede_core::adapters::github::monitor::{
    GithubEvent, GithubMonitor, MonitorConfig, targets_from_tree,
};
use archimede_core::discovery::Workspace;
use archimede_core::engine::Engine;
use archimede_core::errors::{OpError, codes};

use archimede_core::tools::{self, ToolId};
use tauri::AppHandle;
use tauri_specta::Event;

use crate::events::{GithubAuthChanged, GithubStatusChanged};

/// Stato GitHub della shell.
pub struct Github {
    pub monitor: GithubMonitor,
    auth: tokio::sync::Mutex<()>,
    status: Mutex<GithubAuthStatus>,
    targets: Sender<()>,
    app: Arc<OnceLock<AppHandle>>,
    watch: Mutex<Watch>,
}

/// Ciò che la UI ha a schermo e stato della finestra: il monitor interroga GitHub solo con
/// la pagina visibile **e** la finestra con il focus e non minimizzata (eventi nativi: in
/// WebView2 la visibilità della pagina non cambia quando la finestra è minimizzata).
#[derive(Debug, Default)]
struct Watch {
    visible: BTreeSet<String>,
    background: BTreeSet<String>,
    shown: bool,
    focused: bool,
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

impl Github {
    /// Avvia il monitor (fermo finché non c'è un token e la UI non indica servizi
    /// visibili) e il thread che gli passa i servizi dall'albero del workspace.
    pub fn start(
        workspace: &Workspace,
        engine: Option<Engine>,
        app: Arc<OnceLock<AppHandle>>,
    ) -> Arc<Self> {
        let sink_app = Arc::clone(&app);
        let sink_engine = engine.clone();
        let monitor = GithubMonitor::start(
            Arc::new(move |event| on_event(&sink_app, sink_engine.as_ref(), event)),
            MonitorConfig::default(),
            tauri::async_runtime::handle().inner().clone(),
        );
        let (tx, rx) = mpsc::channel::<()>();
        let worker_monitor = monitor.clone();
        let worker_workspace = workspace.clone();
        let spawned = std::thread::Builder::new()
            .name("archimede-github-targets".into())
            .spawn(move || {
                // Bloccato sul canale a riposo; più richieste in coda valgono una.
                while rx.recv().is_ok() {
                    while rx.try_recv().is_ok() {}
                    worker_monitor.set_targets(targets_from_tree(&worker_workspace.tree()));
                }
            });
        if let Err(err) = spawned {
            tracing::error!(%err, "thread dei servizi GitHub non avviato");
        }
        let github = Arc::new(Self {
            monitor,
            auth: tokio::sync::Mutex::new(()),
            status: Mutex::default(),
            targets: tx,
            app,
            watch: Mutex::new(Watch {
                focused: true,
                ..Watch::default()
            }),
        });
        github.refresh_targets();
        github
    }

    /// Servizi a schermo e pagina visibile (dalla UI, `github_watch`).
    pub fn watch(&self, visible: BTreeSet<String>, background: BTreeSet<String>, shown: bool) {
        let mut watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        watch.visible = visible;
        watch.background = background;
        watch.shown = shown;
        self.apply(&watch);
    }

    /// Focus della finestra principale (eventi nativi).
    pub fn set_focused(&self, focused: bool) {
        let mut watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        if watch.focused != focused {
            watch.focused = focused;
            self.apply(&watch);
        }
    }

    fn apply(&self, watch: &Watch) {
        tracing::debug!(
            visible = watch.visible.len(),
            background = watch.background.len(),
            shown = watch.shown,
            focused = watch.focused,
            "servizi GitHub da osservare"
        );
        self.monitor.set_watch(
            watch.visible.clone(),
            watch.background.clone(),
            watch.shown && watch.focused,
        );
    }

    /// L'albero è cambiato: i servizi da controllare vanno ricalcolati.
    pub fn refresh_targets(&self) {
        let _ = self.targets.send(());
    }

    /// Stato dell'autenticazione (con l'ultimo limite di richieste noto).
    pub fn status(&self) -> GithubAuthStatus {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(api) = self.monitor.api() {
            status.rate = api.rate().or(status.rate);
        }
        status
    }

    /// Risolve il token (`gh auth token`, poi keyring), lo verifica con `GET /user` e lo
    /// passa al monitor e all'engine. Il token non esce mai da qui.
    pub async fn authenticate(&self, engine: Option<&Engine>) -> GithubAuthStatus {
        let _serial = self.auth.lock().await;
        let gh = tauri::async_runtime::spawn_blocking(tools::detect)
            .await
            .ok()
            .and_then(|tools| tools.into_iter().find(|t| t.id == ToolId::Gh))
            .and_then(|t| t.path);
        let store = KeyringStore;
        let keyring_token = auth::token_from_keyring(&store).is_ok_and(|t| t.is_some());
        let (token, problem) =
            auth::resolve_token(gh.as_deref().map(std::path::Path::new), &store).await;
        let mut status = GithubAuthStatus {
            gh_found: gh.is_some(),
            keyring_token,
            checked_at: Some(now_ms()),
            ..GithubAuthStatus::default()
        };
        let api = match token {
            Some(token) => match GithubApi::new(&token.value, None) {
                Ok(api) => {
                    let api = Arc::new(api);
                    match auth::whoami(&api).await {
                        Ok(login) => {
                            status.authenticated = true;
                            status.source = Some(token.source);
                            status.login = Some(login);
                            status.rate = api.rate();
                            Some(api)
                        }
                        // Rete assente: il token resta in uso, il monitor riproverà.
                        Err(err) if err.code == codes::GH_NETWORK => {
                            status.authenticated = true;
                            status.source = Some(token.source);
                            status.error = Some(err);
                            Some(api)
                        }
                        Err(err) => {
                            status.source = Some(token.source);
                            status.error = Some(err);
                            None
                        }
                    }
                }
                Err(err) => {
                    status.error = Some(err);
                    None
                }
            },
            None => {
                status.error = Some(OpError::new(codes::GH_AUTH).with_detail(problem.unwrap_or_else(
                    || "nessun token: esegui `gh auth login` o inserisci un token nelle impostazioni".into(),
                )));
                None
            }
        };
        tracing::info!(
            authenticated = status.authenticated,
            source = ?status.source,
            "autenticazione GitHub"
        );
        self.monitor.set_api(api.clone());
        if let Some(engine) = engine {
            engine.set_github(api);
        }
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = status.clone();
        if let Some(handle) = self.app.get()
            && let Err(err) = GithubAuthChanged(status.clone()).emit(handle)
        {
            tracing::warn!(%err, "github_auth_changed non inviato");
        }
        status
    }

    /// Salva (o elimina, con `None`) il token nel keyring, poi rifà l'autenticazione.
    ///
    /// # Errors
    ///
    /// Token non valido o keyring non disponibile.
    #[allow(clippy::result_large_err)]
    pub async fn set_token(
        &self,
        token: Option<String>,
        engine: Option<&Engine>,
    ) -> Result<GithubAuthStatus, OpError> {
        let store = KeyringStore;
        let saved = match token {
            Some(token) => {
                let token = auth::validate_token(&token)
                    .map_err(|e| OpError::new(codes::GH_AUTH).with_detail(e))?
                    .to_owned();
                tauri::async_runtime::spawn_blocking(move || store.set(KEYRING_KEY, &token)).await
            }
            None => tauri::async_runtime::spawn_blocking(move || store.delete(KEYRING_KEY)).await,
        };
        saved
            .map_err(|e| OpError::new(codes::INTERNAL_PANIC).with_detail(e.to_string()))?
            .map_err(|e| {
                OpError::new(codes::GH_AUTH).with_detail(format!("keyring non disponibile: {e}"))
            })?;
        Ok(self.authenticate(engine).await)
    }
}

fn on_event(app: &OnceLock<AppHandle>, engine: Option<&Engine>, event: GithubEvent) {
    match event {
        GithubEvent::Status(status) => {
            if let Some(handle) = app.get()
                && let Err(err) = GithubStatusChanged(status).emit(handle)
            {
                tracing::warn!(%err, "github_status_changed non inviato");
            }
        }
        GithubEvent::CiFailed(failure) => {
            let Some(engine) = engine.cloned() else {
                return;
            };
            tauri::async_runtime::spawn(async move {
                let service = failure.service_id.clone();
                match engine.import_ci_failure(failure).await {
                    Ok(Some(job)) => {
                        tracing::info!(job = %job.id, %service, "CI fallita importata come errore");
                    }
                    Ok(None) => {}
                    Err(err) => {
                        tracing::warn!(%err, %service, "import della CI fallita non riuscito")
                    }
                }
            });
        }
        GithubEvent::CiRecovered { service_id } => {
            if let Some(engine) = engine {
                engine.resolve_ci(&service_id);
            }
        }
        GithubEvent::Rate(_) => {}
    }
}
