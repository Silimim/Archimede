//! Shell desktop di Archimede: finestra, comandi IPC e collegamento con `archimede-core`.
//!
//! Questo strato resta sottile: la logica vive nel core, qui si espongono solo comandi
//! tipizzati (tauri-specta) e si gestisce il ciclo di vita dell'app.

mod commands;
mod state;

use tauri_specta::{Builder, ErrorHandlingMode, collect_commands};

pub use commands::{AppInfo, CommandError};

/// Percorso dei binding TypeScript generati, relativo al manifest di questo crate.
pub const BINDINGS_PATH: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/src/lib/bindings.ts");

const BINDINGS_HEADER: &str = "// Per rigenerare questo file: `npm run bindings`.";

/// Builder di tauri-specta con tutti i comandi esposti alla UI.
///
/// Gli errori dei comandi arrivano alla UI come risultato tipizzato
/// (`{ status: "error", error: CommandError }`) invece che come promessa rifiutata.
pub fn specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .error_handling(ErrorHandlingMode::Result)
        .commands(collect_commands![commands::app_info])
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
        .manage(core)
        .invoke_handler(builder.invoke_handler())
        .build(tauri::generate_context!())
        .expect("errore durante l'avvio di Archimede");

    app.run(move |_handle, event| {
        if let tauri::RunEvent::Exit = event {
            tracing::info!("chiusura di Archimede");
            // Il loop di eventi termina il processo senza eseguire i distruttori:
            // rilasciare qui la guardia svuota il buffer dei log su file.
            drop(log_guard.take());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rigenera `ui/src/lib/bindings.ts`. In CI, un `git diff` dopo i test verifica che
    /// il file committato sia allineato ai comandi Rust.
    #[test]
    fn export_bindings_to_ui() {
        export_bindings(&specta_builder()).expect("export dei binding fallito");
        let content = std::fs::read_to_string(BINDINGS_PATH).unwrap();
        assert!(
            content.contains("appInfo"),
            "il comando app_info manca nei binding"
        );
    }
}
