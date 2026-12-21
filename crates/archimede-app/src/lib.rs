//! Shell desktop di Archimede: finestra, comandi IPC e collegamento con `archimede-core`.
//!
//! Questo strato resta sottile: la logica vive nel core, qui si espongono solo comandi
//! tipizzati (tauri-specta) e si gestisce il ciclo di vita dell'app.

mod commands;
mod events;
mod github;
mod state;
mod updates;
mod window_effects;

use tauri::Manager;
use tauri_specta::{Builder, ErrorHandlingMode, collect_commands, collect_events};

pub use commands::{AppInfo, CommandError};
pub use events::{
    AiSessionChanged, GithubAuthChanged, GithubStatusChanged, JobFinished, JobUpdated,
    NodeHealthChanged, TreeChanged,
};

/// Percorso dei binding TypeScript generati, relativo al manifest di questo crate.
pub const BINDINGS_PATH: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/src/lib/bindings.ts");

const BINDINGS_HEADER: &str = "// Per rigenerare questo file: `npm run bindings`.";

/// Builder di tauri-specta con tutti i comandi e gli eventi esposti alla UI.
///
/// Gli errori dei comandi arrivano alla UI come risultato tipizzato
/// (`{ status: "error", error: CommandError }`) invece che come promessa rifiutata.
pub fn specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .error_handling(ErrorHandlingMode::Result)
        .commands(collect_commands![
            commands::app_info,
            commands::list_roots,
            commands::pick_root_folder,
            commands::add_root,
            commands::update_root,
            commands::remove_root,
            commands::get_tree,
            commands::rescan,
            commands::apply_override,
            commands::list_overrides,
            commands::remove_override,
            commands::open_on_github,
            commands::open_in_file_manager,
            commands::detect_tools,
            commands::set_window_effect,
            commands::plan_job,
            commands::start_job,
            commands::cancel_job,
            commands::list_jobs,
            commands::get_job,
            commands::subscribe_job_log,
            commands::unsubscribe_job_log,
            commands::read_step_log,
            commands::get_error_report,
            commands::archive_errors,
            commands::list_branches,
            commands::open_job_folder,
            commands::docker_status,
            commands::get_docker_config,
            commands::set_docker_config,
            commands::ai_health,
            commands::list_ai_sessions,
            commands::get_ai_session,
            commands::get_ai_diff,
            commands::accept_ai_fix,
            commands::ai_commit_message,
            commands::github_auth_status,
            commands::set_github_token,
            commands::github_watch,
            commands::github_refresh,
            commands::github_statuses,
            commands::open_github_link,
            updates::check_update,
            updates::install_update,
        ])
        .events(collect_events![
            TreeChanged,
            NodeHealthChanged,
            JobUpdated,
            JobFinished,
            AiSessionChanged,
            GithubStatusChanged,
            GithubAuthChanged
        ])
}

/// Scrive i binding TypeScript in [`BINDINGS_PATH`] (solo se sono cambiati).
///
/// # Errors
///
/// Se il file non può essere generato o scritto.
pub fn export_bindings(builder: &Builder<tauri::Wry>) -> Result<(), specta_typescript::Error> {
    builder.export(
        specta_typescript::Typescript::default().header(BINDINGS_HEADER),
        BINDINGS_PATH,
    )
}

/// Avvia l'applicazione.
///
/// # Panics
///
/// Se Tauri non riesce ad avviare il runtime (errore non recuperabile).
pub fn run() {
    let (core, mut log_guard) = state::CoreState::init();
    let builder = specta_builder();

    #[cfg(debug_assertions)]
    if let Err(err) = export_bindings(&builder) {
        tracing::warn!(%err, "impossibile aggiornare i binding TypeScript");
    }

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .manage(core)
        .invoke_handler(builder.invoke_handler())
        .on_window_event(|window, event| {
            // GitHub si interroga solo con la finestra principale attiva: focus nativo e non
            // minimizzata (minimizzare dall'esterno non sempre produce `Focused(false)`).
            let focused = match event {
                tauri::WindowEvent::Focused(focused) => *focused,
                tauri::WindowEvent::Resized(_) => window.is_focused().unwrap_or(true),
                _ => return,
            };
            if window.label() != "main" {
                return;
            }
            let minimized = window.is_minimized().unwrap_or(false);
            tracing::debug!(focused, minimized, "stato della finestra");
            if let state::CoreState::Ready(core) = window.state::<state::CoreState>().inner() {
                core.github.set_focused(focused && !minimized);
            }
        })
        .setup(move |app| {
            builder.mount_events(app)?;
            create_main_window(app)?;
            updates::register(app)?;
            if let state::CoreState::Ready(core) = app.state::<state::CoreState>().inner() {
                let _ = core.app.set(app.handle().clone());
                start_workspace(core.workspace.clone());
                // Token GitHub (`gh auth token` o keyring) in background: la finestra non
                // aspetta la rete.
                let github = std::sync::Arc::clone(&core.github);
                let engine = core.engine.as_ref().ok().cloned();
                tauri::async_runtime::spawn(async move {
                    github.authenticate(engine.as_ref()).await;
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("errore durante l'avvio di Archimede");

    app.run(move |handle, event| {
        if let tauri::RunEvent::Exit = event {
            tracing::info!("chiusura di Archimede");
            // I job in corso vengono fermati; alla prossima apertura risultano interrotti
            // e si possono riprendere.
            if let state::CoreState::Ready(core) = handle.state::<state::CoreState>().inner()
                && let Ok(engine) = &core.engine
            {
                engine.shutdown();
            }
            // Il loop di eventi termina il processo senza eseguire i distruttori:
            // rilasciare qui la guardia svuota il buffer dei log su file.
            drop(log_guard.take());
        }
    });
}

/// La webview è pilotata da un driver WebDriver (E2E): msedgedriver sceglie la cartella dati
/// di WebView2 e vi cerca `DevToolsActivePort`, quindi l'app non deve imporne un'altra.
fn driven_by_webdriver() -> bool {
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    set("WEBVIEW2_USER_DATA_FOLDER")
        || std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
            .is_ok_and(|args| args.contains("--remote-debugging"))
}

/// Argomenti di WebView2 predefiniti di wry (niente mini menu e SmartScreen, autoplay
/// libero) seguiti da `extra`.
#[cfg_attr(not(windows), allow(dead_code))]
fn webview2_args_with(extra: &str) -> String {
    const WRY_DEFAULT: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
                               --autoplay-policy=no-user-gesture-required";
    let extra = extra.trim();
    if extra.is_empty() {
        WRY_DEFAULT.to_owned()
    } else {
        format!("{WRY_DEFAULT} {extra}")
    }
}

/// Crea la finestra principale (in configurazione ha `create: false`). Con
/// `ARCHIMEDE_HOME` impostata (sviluppo, test, E2E) anche i dati della webview
/// (localStorage: preferenze, introduzione) stanno lì dentro, invece che nella cartella
/// condivisa con l'app installata; sotto un driver WebDriver la cartella la sceglie il driver.
fn create_main_window(app: &tauri::App) -> tauri::Result<()> {
    let Some(config) = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .cloned()
    else {
        return Ok(());
    };
    let mut window = tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?;
    let isolated =
        std::env::var_os(archimede_core::paths::HOME_ENV_VAR).is_some_and(|v| !v.is_empty());
    let driven = driven_by_webdriver();
    if driven {
        for name in [
            "WEBVIEW2_USER_DATA_FOLDER",
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        ] {
            let value = std::env::var(name).unwrap_or_default();
            tracing::info!(name, value, "webview pilotata da WebDriver");
        }
    }
    // msedgedriver passa i suoi argomenti (`--remote-debugging-port=0`, `--enable-automation`)
    // nella variabile d'ambiente, ma WebView2 li ignora se il processo è elevato (runner di
    // GitHub: amministratore) e allora `DevToolsActivePort` non compare mai. Passati dall'API
    // valgono sempre: si aggiungono ai default di wry, che `additional_browser_args` sostituisce.
    #[cfg(windows)]
    if driven && let Ok(extra) = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS") {
        window = window.additional_browser_args(&webview2_args_with(&extra));
    }
    if isolated
        && !driven
        && let Ok(paths) = archimede_core::AppPaths::resolve()
    {
        window = window.data_directory(paths.data_dir().join("webview"));
    }
    window.build()?;
    Ok(())
}

/// Avvio del workspace in background: l'albero dalla cache è già disponibile, qui si
/// riscansiona e si avvia il watcher senza bloccare la finestra (§12.2).
fn start_workspace(workspace: archimede_core::discovery::Workspace) {
    let spawned = std::thread::Builder::new()
        .name("archimede-startup-scan".into())
        .spawn(move || {
            if workspace.has_roots() {
                workspace.rescan();
            }
            if let Err(err) = workspace.start_watching() {
                tracing::warn!(%err, "watcher non avviato: gli aggiornamenti richiedono una riscansione manuale");
            }
        });
    if let Err(err) = spawned {
        tracing::error!(%err, "impossibile avviare la scansione iniziale");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webview2_args_keep_wry_defaults() {
        assert_eq!(
            webview2_args_with(" --remote-debugging-port=0 --enable-automation "),
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
             --autoplay-policy=no-user-gesture-required --remote-debugging-port=0 --enable-automation"
        );
        assert!(webview2_args_with("").ends_with("no-user-gesture-required"));
    }

    /// Rigenera `ui/src/lib/bindings.ts`. In CI, un `git diff` dopo i test verifica che
    /// il file committato sia allineato ai comandi Rust.
    #[test]
    fn export_bindings_to_ui() {
        export_bindings(&specta_builder()).expect("export dei binding fallito");
        let content = std::fs::read_to_string(BINDINGS_PATH).unwrap();
        for name in [
            "appInfo",
            "getTree",
            "applyOverride",
            "treeChanged",
            "nodeHealthChanged",
            "detectTools",
            "setWindowEffect",
            "openInFileManager",
            "startJob",
            "subscribeJobLog",
            "jobUpdated",
            "jobFinished",
            "githubWatch",
            "githubStatusChanged",
        ] {
            assert!(content.contains(name), "{name} manca nei binding");
        }
    }
}
