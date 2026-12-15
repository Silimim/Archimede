//! `agy.exe` finto per gli E2E su Windows: avvia `node tests/fixtures/ai/fake-agy.mjs` con
//! gli stessi argomenti e ne restituisce il codice di uscita.
//!
//! Serve un eseguibile vero perché l'`agy` reale è un `.exe`: con uno script `.cmd` la
//! libreria standard di Rust rifiuta argomenti come il JSON di `--settings` ("batch file
//! arguments are invalid"), quindi uno shim `.cmd` non proverebbe niente dell'app.
//!
//! ```sh
//! cargo build -p archimede-core --example fake_agy
//! ```

use std::process::{Command, ExitCode};

const SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/ai/fake-agy.mjs"
);

fn main() -> ExitCode {
    let status = Command::new("node")
        .arg(SCRIPT)
        .args(std::env::args_os().skip(1))
        .status();
    match status {
        Ok(status) => ExitCode::from(status.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(error) => {
            eprintln!("agy finto: impossibile avviare node: {error}");
            ExitCode::from(127)
        }
    }
}
