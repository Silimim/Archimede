//! Configurazione dell'engine: semafori per risorsa (§11.4), timeout (§8.8), retry
//! (§8.4) e log (§8.5). Valori predefiniti dalla specifica, sovrascrivibili nella sezione
//! `[engine]` di `config.toml`.
//!
//! ```toml
//! [engine.concurrency]
//! git = 8
//! [engine.timeouts]
//! git_secs = 120
//! [engine.retry]
//! max_retries = 3
//! [engine.logs]
//! retention_days = 30
//! redact_patterns = ["INTERNO-[0-9]+"]
//! [engine.docker]
//! min_free_disk_mib = 2048
//! ```

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;

use super::model::Resource;

/// Configurazione completa dell'engine.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    /// Step contemporanei per risorsa.
    pub concurrency: Concurrency,
    /// Timeout per tipo di step.
    pub timeouts: Timeouts,
    /// Retry automatici.
    pub retry: RetryConfig,
    /// Log.
    pub logs: LogConfig,
    /// Build e push Docker.
    pub docker: DockerConfig,
}

/// Build e push Docker (§7.3, §8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DockerConfig {
    /// Spazio libero minimo per avviare una build, in MiB (default 2 GiB).
    pub min_free_disk_mib: u64,
}

impl Default for DockerConfig {
    fn default() -> Self {
        Self {
            min_free_disk_mib: 2048,
        }
    }
}

/// Step contemporanei per risorsa (§11.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Concurrency {
    /// Comandi git.
    pub git: usize,
    /// Build Docker.
    pub docker_build: usize,
    /// Push Docker.
    pub docker_push: usize,
    /// Analisi AI.
    pub ai: usize,
    /// Richieste a GitHub (log della CI).
    pub github: usize,
}

impl Default for Concurrency {
    fn default() -> Self {
        Self {
            git: 8,
            docker_build: 2,
            docker_push: 4,
            ai: 1,
            github: 4,
        }
    }
}

impl Concurrency {
    /// Limite per una risorsa (mai zero).
    pub fn of(&self, resource: Resource) -> usize {
        match resource {
            Resource::Git => self.git,
            Resource::DockerBuild => self.docker_build,
            Resource::DockerPush => self.docker_push,
            Resource::Ai => self.ai,
            Resource::Github => self.github,
        }
        .clamp(1, 64)
    }
}

/// Timeout per tipo di step, in secondi (§8.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Timeouts {
    /// Comandi git (default 2 min).
    pub git_secs: u64,
    /// Build (default 30 min).
    pub docker_build_secs: u64,
    /// Push (default 15 min).
    pub docker_push_secs: u64,
    /// AI (default 10 min).
    pub ai_secs: u64,
    /// Download dei log della CI da GitHub (default 2 min).
    pub github_secs: u64,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            git_secs: 120,
            docker_build_secs: 30 * 60,
            docker_push_secs: 15 * 60,
            ai_secs: 10 * 60,
            github_secs: 120,
        }
    }
}

impl Timeouts {
    /// Timeout per una risorsa.
    pub fn of(&self, resource: Resource) -> Duration {
        let secs = match resource {
            Resource::Git => self.git_secs,
            Resource::DockerBuild => self.docker_build_secs,
            Resource::DockerPush => self.docker_push_secs,
            Resource::Ai => self.ai_secs,
            Resource::Github => self.github_secs,
        };
        Duration::from_secs(secs.max(1))
    }
}

/// Retry automatici degli errori transitori (§8.4).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default)]
pub struct RetryConfig {
    /// Nuovi tentativi al massimo (default 3: attese di 1 s, 2 s, 4 s).
    pub max_retries: u32,
    /// Attesa prima del primo nuovo tentativo, in millisecondi.
    pub base_delay_ms: u64,
    /// Attesa massima, in millisecondi.
    pub max_delay_ms: u64,
    /// Variazione casuale dell'attesa (0.2 = ±20%).
    pub jitter: f64,
    /// Nuovi tentativi per `PROCESS_TIMEOUT` (default 1, §8.3).
    pub timeout_retries: u32,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            max_retries: 3,
            base_delay_ms: 1000,
            max_delay_ms: 60_000,
            jitter: 0.2,
            timeout_retries: 1,
        }
    }
}

impl RetryConfig {
    /// Attesa prima del nuovo tentativo numero `retry` (da 1): backoff esponenziale con
    /// jitter, oppure `retry_after` se il servizio l'ha indicato. `random` è in `[0, 1)`.
    pub fn delay(&self, retry: u32, retry_after_ms: Option<u32>, random: f64) -> Duration {
        if let Some(ms) = retry_after_ms {
            return Duration::from_millis(u64::from(ms).min(self.max_delay_ms));
        }
        let exp = self
            .base_delay_ms
            .saturating_mul(1u64 << retry.saturating_sub(1).min(20));
        let jitter = self.jitter.clamp(0.0, 1.0);
        let factor = 1.0 - jitter + 2.0 * jitter * random.clamp(0.0, 1.0);
        // La conversione è su valori piccoli (millisecondi entro max_delay_ms).
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss
        )]
        let ms = (exp.min(self.max_delay_ms) as f64 * factor).round() as u64;
        Duration::from_millis(ms.min(self.max_delay_ms))
    }
}

/// Log delle operazioni (§8.5).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LogConfig {
    /// Età massima dei log (giorni).
    pub retention_days: u64,
    /// Spazio massimo dei log (MiB).
    pub retention_mib: u64,
    /// Righe per step tenute in memoria.
    pub ring_lines: usize,
    /// Pattern di redazione aggiuntivi (espressioni regolari).
    pub redact_patterns: Vec<String>,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            retention_days: 30,
            retention_mib: 2048,
            ring_lines: 2000,
            redact_patterns: Vec::new(),
        }
    }
}

impl LogConfig {
    /// Età massima.
    pub fn max_age(&self) -> Duration {
        Duration::from_secs(self.retention_days.saturating_mul(24 * 3600))
    }

    /// Spazio massimo in byte.
    pub fn max_bytes(&self) -> u64 {
        self.retention_mib.saturating_mul(1024 * 1024)
    }
}

#[derive(Debug, Default, Deserialize)]
struct ConfigFile {
    #[serde(default)]
    engine: EngineConfig,
}

impl EngineConfig {
    /// Legge la sezione `[engine]` di `config.toml`. Un file assente dà i valori
    /// predefiniti; un file non valido pure, con il motivo come avviso.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<ConfigFile>(&text) {
                Ok(file) => (file.engine, None),
                Err(err) => (
                    Self::default(),
                    Some(format!("{} non valido: {err}", path.display())),
                ),
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (Self::default(), None),
            Err(err) => (
                Self::default(),
                Some(format!("{} non leggibile: {err}", path.display())),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_spec() {
        let c = EngineConfig::default();
        assert_eq!(c.concurrency.of(Resource::Git), 8);
        assert_eq!(c.concurrency.of(Resource::DockerBuild), 2);
        assert_eq!(c.concurrency.of(Resource::DockerPush), 4);
        assert_eq!(c.concurrency.of(Resource::Ai), 1);
        assert_eq!(c.timeouts.of(Resource::Git), Duration::from_secs(120));
        assert_eq!(
            c.timeouts.of(Resource::DockerBuild),
            Duration::from_secs(1800)
        );
        assert_eq!(c.logs.max_age(), Duration::from_secs(30 * 24 * 3600));
        assert_eq!(c.logs.max_bytes(), 2 * 1024 * 1024 * 1024);
    }

    #[test]
    fn backoff_is_exponential_with_jitter() {
        let r = RetryConfig::default();
        assert_eq!(r.delay(1, None, 0.5), Duration::from_secs(1));
        assert_eq!(r.delay(2, None, 0.5), Duration::from_secs(2));
        assert_eq!(r.delay(3, None, 0.5), Duration::from_secs(4));
        assert_eq!(r.delay(1, None, 0.0), Duration::from_millis(800));
        assert_eq!(r.delay(1, None, 1.0), Duration::from_millis(1200));
        assert_eq!(r.delay(40, None, 0.5), Duration::from_millis(60_000));
        assert_eq!(
            r.delay(1, Some(7000), 0.9),
            Duration::from_secs(7),
            "Retry-After vince sul backoff"
        );
    }

    #[test]
    fn config_file_overrides_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        assert_eq!(EngineConfig::load(&path), (EngineConfig::default(), None));

        std::fs::write(
            &path,
            "[engine.concurrency]\ngit = 3\n[engine.logs]\nredact_patterns = [\"X-[0-9]+\"]\n",
        )
        .unwrap();
        let (config, warning) = EngineConfig::load(&path);
        assert!(warning.is_none());
        assert_eq!(config.concurrency.git, 3);
        assert_eq!(config.concurrency.docker_build, 2);
        assert_eq!(config.logs.redact_patterns, vec!["X-[0-9]+"]);

        std::fs::write(&path, "[engine\n").unwrap();
        let (config, warning) = EngineConfig::load(&path);
        assert_eq!(config, EngineConfig::default());
        assert!(warning.unwrap().contains("non valido"));
    }
}
