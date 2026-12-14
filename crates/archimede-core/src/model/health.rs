//! Stato di salute dei nodi (§4) e sua aggregazione verso l'alto.
//!
//! Ogni servizio ha uno stato calcolato; progetti e gruppi mostrano il **peggiore** stato
//! dei loro discendenti e la **proporzione** di ciascuno stato (per l'anello segmentato).

use serde::{Deserialize, Serialize};
use specta::Type;

/// Stato di salute di un nodo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    /// Mai verificato (es. appena scoperto, letto dalla cache senza stato git).
    #[default]
    Unknown,
    /// Nessun problema noto.
    Idle,
    /// Operazione in corso.
    Running,
    /// Attenzione, non bloccante (modifiche non committate, branch indietro…).
    Warning,
    /// Ultima operazione fallita.
    Error,
    /// AI al lavoro sull'errore.
    Analyzing,
}

impl Health {
    /// Tutti gli stati, in ordine di dichiarazione.
    pub const ALL: [Self; 6] = [
        Self::Unknown,
        Self::Idle,
        Self::Running,
        Self::Warning,
        Self::Error,
        Self::Analyzing,
    ];

    /// Gravità usata per scegliere il "peggiore" stato tra più nodi.
    ///
    /// Ordine: `idle` < `unknown` < `warning` < `running` < `analyzing` < `error`.
    /// Un'operazione in corso o un'analisi AI sono più rilevanti di un avviso, ma un
    /// errore aperto resta sempre in primo piano.
    pub const fn severity(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Unknown => 1,
            Self::Warning => 2,
            Self::Running => 3,
            Self::Analyzing => 4,
            Self::Error => 5,
        }
    }

    /// Il più grave tra `self` e `other`.
    #[must_use]
    pub const fn worst(self, other: Self) -> Self {
        if other.severity() > self.severity() {
            other
        } else {
            self
        }
    }
}

/// Numero di servizi per ciascuno stato (per l'anello segmentato di progetti e gruppi).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HealthCounts {
    /// Servizi in stato `unknown`.
    pub unknown: u32,
    /// Servizi in stato `idle`.
    pub idle: u32,
    /// Servizi in stato `running`.
    pub running: u32,
    /// Servizi in stato `warning`.
    pub warning: u32,
    /// Servizi in stato `error`.
    pub error: u32,
    /// Servizi in stato `analyzing`.
    pub analyzing: u32,
}

impl HealthCounts {
    /// Conteggio con un solo servizio nello stato indicato.
    pub fn of(state: Health) -> Self {
        let mut counts = Self::default();
        counts.add(state);
        counts
    }

    fn slot(&mut self, state: Health) -> &mut u32 {
        match state {
            Health::Unknown => &mut self.unknown,
            Health::Idle => &mut self.idle,
            Health::Running => &mut self.running,
            Health::Warning => &mut self.warning,
            Health::Error => &mut self.error,
            Health::Analyzing => &mut self.analyzing,
        }
    }

    /// Aggiunge un servizio nello stato indicato.
    pub fn add(&mut self, state: Health) {
        *self.slot(state) += 1;
    }

    /// Somma i conteggi di `other`.
    pub fn merge(&mut self, other: &Self) {
        for state in Health::ALL {
            *self.slot(state) += other.get(state);
        }
    }

    /// Numero di servizi nello stato indicato.
    pub fn get(&self, state: Health) -> u32 {
        match state {
            Health::Unknown => self.unknown,
            Health::Idle => self.idle,
            Health::Running => self.running,
            Health::Warning => self.warning,
            Health::Error => self.error,
            Health::Analyzing => self.analyzing,
        }
    }

    /// Numero totale di servizi.
    pub fn total(&self) -> u32 {
        Health::ALL.iter().map(|s| self.get(*s)).sum()
    }

    /// Lo stato più grave presente (almeno un servizio), se ce n'è uno.
    pub fn worst(&self) -> Option<Health> {
        Health::ALL
            .into_iter()
            .filter(|s| self.get(*s) > 0)
            .max_by_key(|s| s.severity())
    }
}

/// Motivo di uno stato diverso da `idle`, mostrato nell'inspector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HealthReason {
    /// Modifiche non committate su file tracciati.
    Dirty,
    /// Il branch è indietro rispetto all'upstream (dati locali, senza fetch).
    Behind {
        /// Numero di commit mancanti.
        commits: u32,
    },
    /// Lo stato git non è leggibile.
    GitUnreadable {
        /// Dettaglio dell'errore.
        message: String,
    },
    /// Servizi dello stesso progetto su branch diversi.
    BranchMismatch {
        /// Branch presenti, in ordine alfabetico.
        branches: Vec<String>,
    },
    /// Il file `archimede.toml` non è valido ed è stato ignorato.
    ConfigInvalid {
        /// Percorso del file.
        path: String,
        /// Dettaglio dell'errore.
        message: String,
    },
    /// Un'operazione è in corso sul servizio.
    OperationRunning,
    /// Una sessione AI sta analizzando o correggendo il servizio.
    AiAnalyzing,
    /// Un'operazione è fallita e l'errore è ancora aperto (§8.7).
    OperationFailed {
        /// Codice stabile (§8.3).
        code: String,
        /// Messaggio.
        message: String,
        /// Job.
        #[serde(rename = "jobId")]
        job_id: String,
        /// Step.
        #[serde(rename = "stepId")]
        step_id: String,
    },
}

/// Stato di salute di un nodo con il dettaglio per l'aggregazione.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HealthSummary {
    /// Stato complessivo (il peggiore tra i discendenti e i motivi propri del nodo).
    pub state: Health,
    /// Servizi discendenti per stato (per un servizio: sé stesso).
    pub counts: HealthCounts,
    /// Motivi propri del nodo (non quelli dei discendenti).
    pub reasons: Vec<HealthReason>,
    /// Errori aperti nei servizi discendenti (per il badge, §8.7).
    pub open_errors: u32,
}

impl HealthSummary {
    /// Stato di un singolo servizio.
    pub fn single(state: Health, reasons: Vec<HealthReason>) -> Self {
        Self {
            state,
            counts: HealthCounts::of(state),
            reasons,
            open_errors: 0,
        }
    }

    /// Aggrega i figli: il nodo mostra il peggiore stato dei figli e la somma dei loro
    /// conteggi. I motivi propri (`own_reasons`) sono avvisi: se presenti, lo stato è
    /// almeno `warning`.
    ///
    /// Un nodo senza figli e senza motivi è `idle` (non c'è nulla di sbagliato da
    /// segnalare).
    pub fn aggregate<'a>(
        children: impl IntoIterator<Item = &'a Self>,
        own_reasons: Vec<HealthReason>,
    ) -> Self {
        let mut counts = HealthCounts::default();
        let mut state = Health::Idle;
        let mut open_errors = 0u32;
        for child in children {
            counts.merge(&child.counts);
            state = state.worst(child.state);
            open_errors = open_errors.saturating_add(child.open_errors);
        }
        if !own_reasons.is_empty() {
            state = state.worst(Health::Warning);
        }
        Self {
            state,
            counts,
            reasons: own_reasons,
            open_errors,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worst_follows_severity() {
        assert_eq!(Health::Idle.worst(Health::Warning), Health::Warning);
        assert_eq!(Health::Error.worst(Health::Running), Health::Error);
        assert_eq!(Health::Unknown.worst(Health::Idle), Health::Unknown);
        assert_eq!(Health::Running.worst(Health::Warning), Health::Running);
        assert_eq!(Health::Analyzing.worst(Health::Error), Health::Error);
        for a in Health::ALL {
            for b in Health::ALL {
                assert_eq!(a.worst(b), b.worst(a), "{a:?} / {b:?}");
            }
        }
    }

    #[test]
    fn counts_track_every_state() {
        let mut counts = HealthCounts::default();
        for state in Health::ALL {
            counts.add(state);
            counts.add(state);
        }
        for state in Health::ALL {
            assert_eq!(counts.get(state), 2);
        }
        assert_eq!(counts.total(), 12);
        assert_eq!(counts.worst(), Some(Health::Error));
        assert_eq!(HealthCounts::default().worst(), None);
    }

    #[test]
    fn aggregation_propagates_worst_state_and_proportion() {
        let services = [
            HealthSummary::single(Health::Idle, vec![]),
            HealthSummary::single(Health::Error, vec![]),
            HealthSummary::single(Health::Warning, vec![HealthReason::Dirty]),
            HealthSummary::single(Health::Error, vec![]),
        ];
        let project = HealthSummary::aggregate(&services, vec![]);
        assert_eq!(project.state, Health::Error);
        assert_eq!(project.counts.error, 2);
        assert_eq!(project.counts.total(), 4);
        assert!(
            project.reasons.is_empty(),
            "i motivi dei figli non risalgono"
        );

        // Due livelli: il gruppo somma i conteggi dei progetti.
        let other =
            HealthSummary::aggregate(&[HealthSummary::single(Health::Running, vec![])], vec![]);
        let group = HealthSummary::aggregate([&project, &other], vec![]);
        assert_eq!(group.state, Health::Error);
        assert_eq!(group.counts.total(), 5);
        assert_eq!(group.counts.running, 1);
    }

    #[test]
    fn own_reasons_raise_to_warning_but_not_above() {
        let idle = [HealthSummary::single(Health::Idle, vec![])];
        let mismatch = HealthReason::BranchMismatch {
            branches: vec!["develop".into(), "main".into()],
        };
        let project = HealthSummary::aggregate(&idle, vec![mismatch.clone()]);
        assert_eq!(project.state, Health::Warning);
        assert_eq!(project.counts.idle, 1);

        let failing = [HealthSummary::single(Health::Error, vec![])];
        let project = HealthSummary::aggregate(&failing, vec![mismatch]);
        assert_eq!(project.state, Health::Error);
    }

    #[test]
    fn empty_node_is_idle() {
        let empty = HealthSummary::aggregate(std::iter::empty(), vec![]);
        assert_eq!(empty.state, Health::Idle);
        assert_eq!(empty.counts.total(), 0);
    }
}
