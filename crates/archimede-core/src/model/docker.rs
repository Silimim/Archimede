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
    /// Servizi compose da costruire prima di questo (`depends_on`), per l'ordine delle
    /// build (§7.3).
    #[serde(default)]
    pub depends_on: Vec<String>,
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

/// Impostazioni Docker di un progetto scelte nella UI (§5.4: la precedenza è **override
/// UI > `archimede.toml` > rilevamento automatico**). Un campo assente lascia decidere al
/// livello successivo. I valori dei build arg segreti non stanno qui: vanno nel keyring
/// di sistema (§13) e qui resta solo il nome.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DockerSettings {
    /// Registry (es. `ghcr.io/acme`, `localhost:5000`). Nessun default globale (D1).
    pub registry: Option<String>,
    /// Aggiunge il tag `latest` (D2).
    pub tag_latest: Option<bool>,
    /// Tag aggiuntivi fissi (es. `stable`).
    pub extra_tags: Option<Vec<String>>,
    /// Piattaforme di build per tutti i target del progetto (es. `linux/amd64`).
    pub platforms: Option<Vec<String>>,
    /// Build arg aggiunti o sovrascritti (per nome).
    pub build_args: Vec<BuildArgSetting>,
    /// Nome dell'immagine per target.
    pub images: Vec<ImageOverride>,
}

/// Build arg impostato nella UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BuildArgSetting {
    /// Nome (`[A-Za-z_][A-Za-z0-9_]*`).
    pub name: String,
    /// Valore in chiaro (sempre assente per i segreti).
    pub value: Option<String>,
    /// Segreto: valore nel keyring, passato a docker via ambiente e redatto nei log.
    pub secret: bool,
}

/// Nome dell'immagine scelto per un target di un servizio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImageOverride {
    /// Servizio.
    pub service_id: String,
    /// Nome del target.
    pub target: String,
    /// Nome dell'immagine (senza registry né tag, oppure un riferimento completo).
    pub image: String,
}

/// Impostazioni Docker dichiarate in `archimede.toml` (sezione `[project]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DockerDefaults {
    /// `tag_latest`.
    pub tag_latest: Option<bool>,
    /// `tags`: tag aggiuntivi.
    pub tags: Vec<String>,
    /// `platforms`.
    pub platforms: Vec<String>,
    /// `[project.build_args]`.
    pub build_args: Vec<BuildArg>,
    /// `secret_build_args`: nomi dei build arg segreti (valore dal keyring o
    /// dall'ambiente).
    pub secret_build_args: Vec<String>,
}

/// Da dove viene un valore effettivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    /// Impostato nella UI.
    Ui,
    /// `archimede.toml`.
    Config,
    /// Rilevato (compose, nome della cartella).
    Auto,
    /// Valore predefinito.
    Default,
}

/// Build arg effettivo di un target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveBuildArg {
    /// Nome.
    pub name: String,
    /// Valore in chiaro (assente per i segreti e per quelli ereditati dall'ambiente).
    pub value: Option<String>,
    /// Segreto.
    pub secret: bool,
    /// Origine.
    pub source: SettingSource,
}

/// Un target Docker con le impostazioni effettive del progetto applicate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedTarget {
    /// Target rilevato.
    pub target: DockerTarget,
    /// Repository dell'immagine, senza tag (`ghcr.io/acme/shop-api` o `shop-api`).
    pub repository: String,
    /// Origine del nome dell'immagine.
    pub image_source: SettingSource,
    /// Registry effettivo (assente: l'immagine resta locale e il push non è possibile).
    pub registry: Option<String>,
    /// Origine del registry.
    pub registry_source: SettingSource,
    /// Aggiunge `latest`.
    pub tag_latest: bool,
    /// Tag aggiuntivi.
    pub extra_tags: Vec<String>,
    /// Piattaforme.
    pub platforms: Vec<String>,
    /// Build arg.
    pub build_args: Vec<EffectiveBuildArg>,
}

/// Target Docker di un servizio, per l'engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerServiceInfo {
    /// Servizio.
    pub service_id: String,
    /// Progetto (chiave dei segreti).
    pub project_id: String,
    /// Target con le impostazioni effettive.
    pub targets: Vec<ResolvedTarget>,
}

/// Anteprima di un target nella configurazione Docker del progetto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TargetPreview {
    /// Servizio.
    pub service_id: String,
    /// Nome del servizio.
    pub service_name: String,
    /// Target con le impostazioni effettive.
    pub resolved: ResolvedTarget,
    /// Tag che verrebbero prodotti ora (dallo stato git letto dall'ultima scansione).
    pub tags: Vec<String>,
    /// Problema della configurazione (nome dell'immagine non valido…).
    pub problem: Option<String>,
}

/// Configurazione Docker di un progetto per il dialog delle impostazioni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DockerConfigView {
    /// Progetto.
    pub project_id: String,
    /// Nome del progetto.
    pub project_name: String,
    /// Impostazioni scelte nella UI (senza valori segreti).
    pub settings: DockerSettings,
    /// Build arg segreti con un valore salvato nel keyring.
    pub stored_secrets: Vec<String>,
    /// Il keyring di sistema non è disponibile (motivo).
    pub keyring_error: Option<String>,
    /// Registry di `archimede.toml`.
    pub config_registry: Option<String>,
    /// Altre impostazioni di `archimede.toml`.
    pub config_defaults: DockerDefaults,
    /// Target dei servizi con le impostazioni effettive.
    pub targets: Vec<TargetPreview>,
}
