//! Immagini costruibili da un servizio (§4, §5.1).

use serde::{Deserialize, Serialize};
use specta::Type;

/// Un'immagine Docker costruibile dal servizio.
///
/// I percorsi sono relativi alla radice del repository, con separatore `/` (`.` è la
/// radice stessa).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DockerTarget {
    /// Nome del target (servizio compose, variante del Dockerfile o cartella).
    pub name: String,
    /// Dockerfile, relativo al repository.
    pub dockerfile: String,
    /// Contesto di build, relativo al repository.
    pub context: String,
    /// Nome dell'immagine, se dichiarato (compose `image:` o `archimede.toml`).
    pub image: Option<String>,
    /// Argomenti di build dichiarati.
    pub build_args: Vec<BuildArg>,
    /// Piattaforme dichiarate (es. `linux/amd64`).
    pub platforms: Vec<String>,
    /// Da dove proviene il target.
    pub source: DockerTargetSource,
}

/// Argomento di build (`--build-arg`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BuildArg {
    /// Nome.
    pub name: String,
    /// Valore, assente se ereditato dall'ambiente.
    pub value: Option<String>,
}

/// Origine di un [`DockerTarget`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DockerTargetSource {
    /// Un Dockerfile trovato nel repository.
    Dockerfile,
    /// Un servizio di un file compose con `build:`.
    Compose {
        /// Percorso del file compose.
        file: String,
        /// Nome del servizio nel file compose.
        service: String,
    },
    /// Dichiarato in `archimede.toml`.
    Config {
        /// Percorso del file `archimede.toml`.
        file: String,
    },
}
