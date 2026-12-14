//! L'albero del workspace mostrato dalla UI: radici, gruppi, progetti e servizi (§4).

use serde::{Deserialize, Serialize};
use specta::Type;

use super::docker::{DockerDefaults, DockerTarget};
use super::git::GitStatus;
use super::health::HealthSummary;

/// Profondità di scansione predefinita (§5.1).
pub const DEFAULT_MAX_DEPTH: u32 = 4;

/// Profondità di scansione massima accettata.
pub const MAX_SCAN_DEPTH: u32 = 12;

/// Opzioni di scansione di una radice del workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScanOptions {
    /// Profondità massima delle cartelle visitate (la radice è a profondità 0).
    pub max_depth: u32,
    /// Pattern glob da escludere, oltre a quelli predefiniti (confrontati con il nome
    /// della cartella e con il percorso relativo alla radice, es. `archivio/*`).
    pub exclude_patterns: Vec<String>,
    /// Cerca repository annidati dentro altri repository.
    pub nested_repos: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_MAX_DEPTH,
            exclude_patterns: Vec::new(),
            nested_repos: false,
        }
    }
}

/// Una cartella radice indicata dall'utente (es. `C:\Projects`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRoot {
    /// Identificativo.
    pub id: u32,
    /// Percorso come indicato dall'utente.
    pub path: String,
    /// Opzioni di scansione.
    pub options: ScanOptions,
}

/// Una radice nell'albero, con l'esito dell'ultima scansione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RootNode {
    /// Configurazione della radice.
    pub root: WorkspaceRoot,
    /// Repository trovati.
    pub repo_count: u32,
    /// Problemi della scansione (radice mancante, cartelle illeggibili…).
    pub warnings: Vec<String>,
}

/// Gruppo creato dall'utente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GroupNode {
    /// Identificativo (`group:<n>`).
    pub id: String,
    /// Nome.
    pub name: String,
    /// Colore (`#rrggbb`).
    pub color: Option<String>,
    /// Ordine di visualizzazione.
    pub order: i32,
    /// Progetti del gruppo, in ordine di nome.
    pub project_ids: Vec<String>,
    /// Stato aggregato dei progetti.
    pub health: HealthSummary,
}

/// Come è nato un progetto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ProjectOrigin {
    /// R1: cartella con almeno due repository come figli diretti.
    AutoFolder,
    /// R2: repository da solo nella sua cartella (o direttamente nella radice).
    AutoSingle,
    /// R4: file compose che costruisce più repository della cartella.
    AutoCompose,
    /// Creato dall'utente.
    Manual,
}

/// Da dove viene il nome visualizzato di un nodo (precedenza: override > `archimede.toml`
/// > rilevamento automatico).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum NameSource {
    /// Nome della cartella.
    Folder,
    /// Nome del servizio nel file compose.
    Compose,
    /// `archimede.toml`.
    Config,
    /// Scelto dall'utente.
    Override,
}

/// Un progetto: un insieme di servizi trattati come un sistema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectNode {
    /// Identificativo stabile: path normalizzato della cartella/repo per i progetti
    /// automatici, `manual:<n>` per quelli creati dall'utente.
    pub id: String,
    /// Nome visualizzato.
    pub name: String,
    /// Origine del nome.
    pub name_source: NameSource,
    /// Origine del progetto.
    pub origin: ProjectOrigin,
    /// Cartella (o repository) da cui nasce il progetto automatico.
    pub anchor_path: Option<String>,
    /// Gruppo di appartenenza.
    pub group_id: Option<String>,
    /// Colore scelto dall'utente (`#rrggbb`).
    pub color: Option<String>,
    /// Icona scelta dall'utente.
    pub icon: Option<String>,
    /// Registry Docker dichiarato in `archimede.toml`.
    pub registry: Option<String>,
    /// Altre impostazioni Docker dichiarate in `archimede.toml` (tag, piattaforme, build
    /// arg).
    pub docker_defaults: DockerDefaults,
    /// Servizi, in ordine di nome.
    pub services: Vec<ServiceNode>,
    /// Stato aggregato.
    pub health: HealthSummary,
}

/// Un servizio: un repository git.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceNode {
    /// Identificativo stabile: path normalizzato del repository.
    pub id: String,
    /// Percorso del repository.
    pub path: String,
    /// Nome visualizzato.
    pub name: String,
    /// Origine del nome.
    pub name_source: NameSource,
    /// Radice del workspace in cui è stato trovato.
    pub root_id: u32,
    /// Progetto in cui lo metterebbe il solo rilevamento automatico.
    pub auto_project_id: String,
    /// Spostato dall'utente in un altro progetto (o arrivato con un'unione).
    pub relocated: bool,
    /// Stato git, se letto.
    pub git: Option<GitStatus>,
    /// Errore di lettura dello stato git.
    pub git_error: Option<String>,
    /// Immagini costruibili.
    pub docker_targets: Vec<DockerTarget>,
    /// Stato di salute.
    pub health: HealthSummary,
}

/// L'albero completo del workspace.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTree {
    /// Revisione, incrementata a ogni cambiamento.
    pub revision: u32,
    /// L'albero viene dalla cache e la scansione non è ancora terminata.
    pub from_cache: bool,
    /// Fine dell'ultima scansione completa (ms dall'epoca Unix).
    pub scanned_at_ms: Option<f64>,
    /// Durata dell'ultima scansione completa (ms).
    pub scan_duration_ms: Option<f64>,
    /// Radici del workspace.
    pub roots: Vec<RootNode>,
    /// Gruppi, in ordine.
    pub groups: Vec<GroupNode>,
    /// Progetti, in ordine di nome.
    pub projects: Vec<ProjectNode>,
    /// Override ed esclusioni che non corrispondono più a nulla (da rivedere in
    /// Impostazioni).
    pub orphan_overrides: u32,
}

impl WorkspaceTree {
    /// Cerca un progetto per id.
    pub fn project(&self, id: &str) -> Option<&ProjectNode> {
        self.projects.iter().find(|p| p.id == id)
    }

    /// Cerca un servizio per id, con il suo progetto.
    pub fn service(&self, id: &str) -> Option<(&ProjectNode, &ServiceNode)> {
        self.projects
            .iter()
            .find_map(|p| p.services.iter().find(|s| s.id == id).map(|s| (p, s)))
    }

    /// Tutti i servizi.
    pub fn services(&self) -> impl Iterator<Item = &ServiceNode> {
        self.projects.iter().flat_map(|p| p.services.iter())
    }
}
