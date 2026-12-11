//! Override dell'utente sul raggruppamento automatico (§5.3) ed eventi verso la UI.
//!
//! Gli override sono regole indipendenti dal risultato della scansione, indicizzate per
//! path normalizzato (del repository per i servizi, della cartella/repo di ancoraggio per
//! i progetti automatici). Vengono riapplicati a ogni scansione; se un path sparisce
//! l'override resta "orfano" e viene segnalato, mai cancellato in silenzio.

use serde::{Deserialize, Serialize};
use specta::Type;

use super::git::GitStatus;
use super::health::HealthSummary;
use super::tree::WorkspaceTree;

/// Prefisso degli id dei progetti creati dall'utente.
pub const MANUAL_PROJECT_PREFIX: &str = "manual:";

/// Prefisso degli id dei gruppi.
pub const GROUP_PREFIX: &str = "group:";

/// Id di un progetto manuale.
pub fn manual_project_id(id: u32) -> String {
    format!("{MANUAL_PROJECT_PREFIX}{id}")
}

/// Id di un gruppo.
pub fn group_id(id: u32) -> String {
    format!("{GROUP_PREFIX}{id}")
}

/// Estrae il numero da un id `manual:<n>`.
pub fn parse_manual_project_id(id: &str) -> Option<u32> {
    id.strip_prefix(MANUAL_PROJECT_PREFIX)?.parse().ok()
}

/// Estrae il numero da un id `group:<n>`.
pub fn parse_group_id(id: &str) -> Option<u32> {
    id.strip_prefix(GROUP_PREFIX)?.parse().ok()
}

/// Gruppo salvato.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRecord {
    /// Identificativo.
    pub id: u32,
    /// Nome.
    pub name: String,
    /// Colore.
    pub color: Option<String>,
    /// Ordine.
    pub sort_order: i32,
}

/// Progetto creato dall'utente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualProjectRecord {
    /// Identificativo.
    pub id: u32,
    /// Nome di base (sovrascrivibile come ogni progetto).
    pub name: String,
}

/// Override di un progetto (automatico o manuale).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectOverride {
    /// Id del progetto (path normalizzato o `manual:<n>`).
    pub project_key: String,
    /// Nome scelto dall'utente.
    pub name: Option<String>,
    /// Colore.
    pub color: Option<String>,
    /// Icona.
    pub icon: Option<String>,
    /// Gruppo.
    pub group_id: Option<u32>,
    /// Progetto in cui questo è stato unito.
    pub merged_into: Option<String>,
}

impl ProjectOverride {
    /// L'override non contiene più nulla e può essere rimosso.
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.color.is_none()
            && self.icon.is_none()
            && self.group_id.is_none()
            && self.merged_into.is_none()
    }
}

/// Override di un servizio, indicizzato per path normalizzato del repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceOverride {
    /// Path normalizzato del repository.
    pub repo_key: String,
    /// Progetto di destinazione.
    pub project_key: Option<String>,
    /// Nome scelto dall'utente.
    pub name: Option<String>,
}

impl ServiceOverride {
    /// L'override non contiene più nulla e può essere rimosso.
    pub fn is_empty(&self) -> bool {
        self.project_key.is_none() && self.name.is_none()
    }
}

/// Cartella o repository escluso dalla scansione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exclusion {
    /// Path normalizzato.
    pub path_key: String,
    /// Percorso come indicato dall'utente.
    pub path: String,
}

/// Tutti gli override salvati.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OverrideSet {
    /// Gruppi.
    pub groups: Vec<GroupRecord>,
    /// Progetti manuali.
    pub manual_projects: Vec<ManualProjectRecord>,
    /// Override dei progetti.
    pub projects: Vec<ProjectOverride>,
    /// Override dei servizi.
    pub services: Vec<ServiceOverride>,
    /// Esclusioni.
    pub exclusions: Vec<Exclusion>,
}

/// Un'azione dell'utente sul raggruppamento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum OverrideAction {
    /// Rinomina un progetto (`None` ripristina il nome automatico).
    RenameProject {
        /// Progetto.
        project_id: String,
        /// Nuovo nome.
        name: Option<String>,
    },
    /// Imposta colore e icona di un progetto (`None` li rimuove).
    SetProjectAppearance {
        /// Progetto.
        project_id: String,
        /// Colore `#rrggbb`.
        color: Option<String>,
        /// Icona (minuscole, cifre e `-`).
        icon: Option<String>,
    },
    /// Rinomina un servizio (`None` ripristina il nome automatico).
    RenameService {
        /// Servizio.
        service_id: String,
        /// Nuovo nome.
        name: Option<String>,
    },
    /// Unisce `source` dentro `target`: i servizi di `source` passano a `target`.
    MergeProjects {
        /// Progetto da unire.
        source_id: String,
        /// Progetto che riceve i servizi.
        target_id: String,
    },
    /// Divide un progetto: i servizi indicati passano a un nuovo progetto manuale.
    SplitProject {
        /// Progetto da dividere.
        project_id: String,
        /// Servizi da spostare.
        service_ids: Vec<String>,
        /// Nome del nuovo progetto.
        name: String,
    },
    /// Sposta un servizio in un altro progetto (`None` lo riporta al progetto automatico).
    MoveService {
        /// Servizio.
        service_id: String,
        /// Progetto di destinazione.
        target_project_id: Option<String>,
    },
    /// Esclude una cartella o un repository dalla scansione.
    ExcludePath {
        /// Percorso (dentro una radice del workspace).
        path: String,
    },
    /// Annulla un'esclusione.
    IncludePath {
        /// Percorso escluso in precedenza.
        path: String,
    },
    /// Crea un progetto manuale vuoto.
    CreateProject {
        /// Nome.
        name: String,
    },
    /// Elimina un progetto manuale: i suoi servizi tornano ai progetti automatici.
    DeleteProject {
        /// Progetto manuale.
        project_id: String,
    },
    /// Crea un gruppo di progetti.
    CreateGroup {
        /// Nome.
        name: String,
        /// Colore `#rrggbb`.
        color: Option<String>,
    },
    /// Modifica un gruppo.
    UpdateGroup {
        /// Gruppo.
        group_id: String,
        /// Nome.
        name: String,
        /// Colore `#rrggbb`.
        color: Option<String>,
        /// Ordine.
        order: i32,
    },
    /// Elimina un gruppo (i progetti restano, senza gruppo).
    DeleteGroup {
        /// Gruppo.
        group_id: String,
    },
    /// Assegna un progetto a un gruppo (`None` lo toglie dal gruppo).
    SetProjectGroup {
        /// Progetto.
        project_id: String,
        /// Gruppo.
        group_id: Option<String>,
    },
}

/// Esito di un'azione di override.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OverrideOutcome {
    /// Albero aggiornato.
    pub tree: WorkspaceTree,
    /// Id del nodo creato dall'azione (progetto o gruppo), se ce n'è uno.
    pub created_id: Option<String>,
}

/// Perché un override non si applica più.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum OrphanReason {
    /// Il repository, la cartella o il progetto indicato non esiste più.
    PathMissing,
    /// Il progetto di destinazione non esiste più.
    TargetMissing,
}

/// Override di un progetto, come mostrato in Impostazioni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectOverrideView {
    /// Id del progetto.
    pub project_key: String,
    /// Nome scelto.
    pub name: Option<String>,
    /// Colore.
    pub color: Option<String>,
    /// Icona.
    pub icon: Option<String>,
    /// Gruppo.
    pub group_id: Option<String>,
    /// Progetto in cui è unito.
    pub merged_into: Option<String>,
    /// Motivo per cui l'override è orfano.
    pub orphan: Option<OrphanReason>,
}

/// Override di un servizio, come mostrato in Impostazioni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceOverrideView {
    /// Path normalizzato del repository.
    pub repo_key: String,
    /// Progetto di destinazione.
    pub project_key: Option<String>,
    /// Nome scelto.
    pub name: Option<String>,
    /// Motivo per cui l'override è orfano.
    pub orphan: Option<OrphanReason>,
}

/// Esclusione, come mostrata in Impostazioni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExclusionView {
    /// Percorso.
    pub path: String,
    /// Path normalizzato.
    pub path_key: String,
    /// Motivo per cui l'esclusione è orfana.
    pub orphan: Option<OrphanReason>,
}

/// Tutti gli override, con lo stato di ciascuno.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OverridesView {
    /// Override dei progetti.
    pub projects: Vec<ProjectOverrideView>,
    /// Override dei servizi.
    pub services: Vec<ServiceOverrideView>,
    /// Esclusioni.
    pub exclusions: Vec<ExclusionView>,
}

/// Override da rimuovere (pulizia degli orfani o annullamento).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum OverrideTarget {
    /// Tutti gli override di un progetto (nome, colore, gruppo, unione).
    Project {
        /// Id del progetto.
        project_key: String,
    },
    /// Tutti gli override di un servizio (nome, spostamento).
    Service {
        /// Path normalizzato del repository.
        repo_key: String,
    },
    /// Un'esclusione.
    Exclusion {
        /// Path normalizzato.
        path_key: String,
    },
}

/// Causa di un cambiamento della struttura dell'albero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TreeChangeReason {
    /// Scansione completa.
    Scan,
    /// Modifiche rilevate dal watcher.
    Watcher,
    /// Override dell'utente.
    Override,
    /// Radici del workspace modificate.
    Roots,
}

/// La struttura dell'albero è cambiata: la UI rilegge l'albero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TreeChange {
    /// Nuova revisione.
    pub revision: u32,
    /// Causa.
    pub reason: TreeChangeReason,
}

/// Nuovo stato di un servizio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceHealthUpdate {
    /// Servizio.
    pub id: String,
    /// Stato git.
    pub git: Option<GitStatus>,
    /// Errore di lettura git.
    pub git_error: Option<String>,
    /// Stato di salute.
    pub health: HealthSummary,
}

/// Nuovo stato di un progetto o gruppo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NodeHealthUpdate {
    /// Nodo.
    pub id: String,
    /// Stato di salute aggregato.
    pub health: HealthSummary,
}

/// Solo lo stato di alcuni nodi è cambiato (la struttura è invariata).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HealthChange {
    /// Nuova revisione.
    pub revision: u32,
    /// Servizi aggiornati.
    pub services: Vec<ServiceHealthUpdate>,
    /// Progetti aggiornati.
    pub projects: Vec<NodeHealthUpdate>,
    /// Gruppi aggiornati.
    pub groups: Vec<NodeHealthUpdate>,
}

/// Evento del workspace verso la shell (che lo inoltra alla UI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceEvent {
    /// `tree_changed`.
    TreeChanged(TreeChange),
    /// `node_health_changed`.
    NodeHealthChanged(HealthChange),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        assert_eq!(parse_manual_project_id(&manual_project_id(7)), Some(7));
        assert_eq!(parse_group_id(&group_id(3)), Some(3));
        assert_eq!(parse_manual_project_id("c:/projects/shop"), None);
        assert_eq!(parse_group_id("group:x"), None);
    }

    #[test]
    fn action_json_is_tagged_and_camel_case() {
        let action = OverrideAction::MoveService {
            service_id: "c:/p/a".into(),
            target_project_id: None,
        };
        let json = serde_json::to_string(&action).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"moveService","serviceId":"c:/p/a","targetProjectId":null}"#
        );
        let back: OverrideAction = serde_json::from_str(&json).unwrap();
        assert_eq!(back, action);
    }
}
