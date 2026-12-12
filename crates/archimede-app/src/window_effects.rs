//! Effetto di sistema dietro la finestra (Mica/Acrylic su Windows 11) per il tier "Alto"
//! del glass (§12.3). Sugli altri sistemi non fa nulla: la UI usa il proprio sfondo.

use serde::{Deserialize, Serialize};
use specta::Type;

/// Effetto richiesto dalla UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum WindowEffect {
    /// Nessun effetto: la finestra mostra solo lo sfondo disegnato dalla UI.
    None,
    /// Mica (Windows 11 22H2+): sfondo del desktop sfocato e tinto, costo trascurabile.
    Mica,
    /// Acrylic (Windows 10/11): più trasparente, ma lento durante spostamento e
    /// ridimensionamento su alcune build. Non scelto in automatico.
    Acrylic,
}

/// Esito dell'applicazione di un effetto.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WindowEffectOutcome {
    /// Effetto effettivamente attivo.
    pub applied: WindowEffect,
    /// Perché l'effetto richiesto non è stato applicato.
    pub reason: Option<String>,
}

/// Applica `effect` alla finestra, rimuovendo prima quello eventualmente attivo.
#[cfg(windows)]
pub fn apply(
    window: &tauri::WebviewWindow,
    effect: WindowEffect,
    dark: bool,
) -> WindowEffectOutcome {
    use window_vibrancy::{apply_acrylic, apply_mica, clear_acrylic, clear_mica};

    // Gli errori di rimozione indicano solo che l'effetto non era attivo.
    let _ = clear_mica(window);
    let _ = clear_acrylic(window);
    let result = match effect {
        WindowEffect::None => Ok(()),
        WindowEffect::Mica => apply_mica(window, Some(dark)),
        WindowEffect::Acrylic => {
            let tint = if dark {
                (18, 18, 28, 140)
            } else {
                (240, 240, 248, 140)
            };
            apply_acrylic(window, Some(tint))
        }
    };
    match result {
        Ok(()) => WindowEffectOutcome {
            applied: effect,
            reason: None,
        },
        Err(err) => {
            tracing::info!(?effect, %err, "effetto finestra non disponibile");
            WindowEffectOutcome {
                applied: WindowEffect::None,
                reason: Some(err.to_string()),
            }
        }
    }
}

/// Sugli altri sistemi nessun effetto è disponibile (macOS: vibrancy nella Fase 8).
#[cfg(not(windows))]
pub fn apply(
    _window: &tauri::WebviewWindow,
    effect: WindowEffect,
    _dark: bool,
) -> WindowEffectOutcome {
    WindowEffectOutcome {
        applied: WindowEffect::None,
        reason: (effect != WindowEffect::None)
            .then(|| "effetto di sistema non disponibile su questa piattaforma".to_owned()),
    }
}
