//! Redazione dei segreti (§8.5): applicata a ogni riga **prima** di scriverla su disco,
//! nel ring buffer o verso la UI, e quindi anche prima di classificarla e di metterla in
//! un report.
//!
//! Regole predefinite: token GitHub (`ghp_…`, `github_pat_…`), GitLab, AWS, Slack, header
//! `Authorization`, token `Bearer`, URL con credenziali (`https://user:pass@…`) e coppie
//! `chiave=valore` con nomi come `password`, `token`, `secret`, `api_key`. A queste si
//! aggiungono i pattern configurabili dall'utente e i valori segreti noti di uno step
//! (es. `--build-arg` marcati come segreti, Fase 4).

use std::borrow::Cow;

use regex::Regex;

/// Testo che sostituisce un segreto.
pub const MASK: &str = "***";

/// Lunghezza minima di un valore segreto letterale (valori più corti darebbero troppi
/// falsi positivi e non sono comunque segreti credibili).
pub const MIN_SECRET_LEN: usize = 4;

const DEFAULT_RULES: &[(&str, &str)] = &[
    // URL con credenziali: https://user:pass@host, https://token@host.
    (
        r"(?i)\b([a-z][a-z0-9+.\-]*://)[^/\s:@]+(?::[^/\s@]*)?@",
        "${1}***@",
    ),
    // Token GitHub classici e fine-grained.
    (r"\b(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}", "${1}_***"),
    (r"\bgithub_pat_[A-Za-z0-9_]{20,}", "github_pat_***"),
    // GitLab, AWS, Slack.
    (r"\bglpat-[A-Za-z0-9_\-]{20,}", "glpat-***"),
    (r"\b(AKIA|ASIA)[0-9A-Z]{16}\b", "${1}***"),
    (r"\bxox[abprs]-[A-Za-z0-9\-]{10,}", "xox*-***"),
    // Header Authorization (qualunque schema) e token Bearer sciolti.
    (
        r"(?i)\b((?:proxy-)?authorization)(\s*[:=]\s*)[^\r\n]+",
        "${1}${2}***",
    ),
    (r"(?i)\b(bearer)\s+[A-Za-z0-9\-._~+/]{8,}=*", "${1} ***"),
    // chiave=valore / chiave: valore con nomi sensibili.
    (
        r#"(?i)\b([a-z0-9_.\-]*(?:password|passwd|pwd|secret|token|api[_\-]?key|access[_\-]?key|private[_\-]?key)[a-z0-9_.\-]*)("?\s*[=:]\s*)("?)[^\s"',;]+"#,
        "${1}${2}${3}***",
    ),
];

/// Insieme di regole di redazione.
#[derive(Debug, Clone)]
pub struct Redactor {
    rules: Vec<(Regex, String)>,
    literals: Vec<String>,
}

impl Default for Redactor {
    fn default() -> Self {
        Self::new(&[]).unwrap_or_else(|_| Self {
            rules: Vec::new(),
            literals: Vec::new(),
        })
    }
}

impl Redactor {
    /// Regole predefinite più i pattern dell'utente (espressioni regolari: ogni
    /// corrispondenza diventa [`MASK`]).
    ///
    /// # Errors
    ///
    /// Il primo pattern dell'utente non valido.
    pub fn new(extra_patterns: &[String]) -> Result<Self, regex::Error> {
        let mut rules = Vec::with_capacity(DEFAULT_RULES.len() + extra_patterns.len());
        for (pattern, replacement) in DEFAULT_RULES {
            rules.push((Regex::new(pattern)?, (*replacement).to_owned()));
        }
        for pattern in extra_patterns {
            rules.push((Regex::new(pattern)?, MASK.to_owned()));
        }
        Ok(Self {
            rules,
            literals: Vec::new(),
        })
    }

    /// Copia con in più dei valori segreti noti, sostituiti letteralmente.
    #[must_use]
    pub fn with_secrets<I, S>(&self, secrets: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut out = self.clone();
        for secret in secrets {
            let secret = secret.into();
            if secret.len() >= MIN_SECRET_LEN && !out.literals.contains(&secret) {
                out.literals.push(secret);
            }
        }
        // I valori più lunghi prima: un segreto che ne contiene un altro resta coperto.
        out.literals.sort_by_key(|s| std::cmp::Reverse(s.len()));
        out
    }

    /// Il testo con i segreti sostituiti. Senza corrispondenze non alloca.
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let mut out = Cow::Borrowed(text);
        for secret in &self.literals {
            if out.contains(secret.as_str()) {
                out = Cow::Owned(out.replace(secret.as_str(), MASK));
            }
        }
        for (regex, replacement) in &self.rules {
            if let Cow::Owned(replaced) = regex.replace_all(&out, replacement.as_str()) {
                out = Cow::Owned(replaced);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(text: &str) -> String {
        Redactor::default().redact(text).into_owned()
    }

    #[test]
    fn github_tokens_are_masked() {
        let classic = format!("token ghp_{}", "a".repeat(36));
        assert_eq!(r(&classic), "token ghp_***");
        let fine = format!("x github_pat_{} y", "B1_".repeat(20));
        assert_eq!(r(&fine), "x github_pat_*** y");
        assert_eq!(
            r(&format!("gho_{}", "Z".repeat(36))),
            "gho_***",
            "token OAuth"
        );
    }

    // Le credenziali di prova sono composte a runtime: nessun valore che sembri un segreto
    // resta letterale nel sorgente (gli scanner di segreti le segnalerebbero).
    fn fake(parts: &[&str]) -> String {
        parts.concat()
    }

    #[test]
    fn credentials_in_urls_are_masked() {
        let url = fake(&[
            "https://",
            "utente",
            ":",
            "non-un-segreto",
            "@github.com/acme/x.git/",
        ]);
        assert_eq!(
            r(&format!("fatal: unable to access '{url}'")),
            "fatal: unable to access 'https://***@github.com/acme/x.git/'"
        );
        let token = fake(&[
            "https://",
            "x-access-token",
            ":",
            "valore-finto",
            "@github.com/a/b",
        ]);
        assert_eq!(
            r(&format!("remote: {token}")),
            "remote: https://***@github.com/a/b"
        );
        assert_eq!(
            r("From https://github.com/acme/x"),
            "From https://github.com/acme/x",
            "URL senza credenziali invariati"
        );
        assert_eq!(r("ssh://git@host:22/repo"), "ssh://***@host:22/repo");
    }

    #[test]
    fn authorization_headers_and_bearer_tokens_are_masked() {
        let bearer = fake(&["Bearer ", "valore", ".", "finto", ".", "x"]);
        assert_eq!(
            r(&format!("> Authorization: {bearer}")),
            "> Authorization: ***"
        );
        let basic = fake(&["basic ", "dmFsb3Jl", "LWZpbnRv"]);
        assert_eq!(
            r(&format!("http.extraheader=AUTHORIZATION: {basic}")),
            "http.extraheader=AUTHORIZATION: ***"
        );
        assert_eq!(
            r(&fake(&["curl -H 'x' bearer ", "valorefinto"])),
            "curl -H 'x' bearer ***"
        );
    }

    #[test]
    fn sensitive_key_values_are_masked() {
        assert_eq!(
            r("--build-arg NPM_TOKEN=abc123 --build-arg MODE=prod"),
            "--build-arg NPM_TOKEN=*** --build-arg MODE=prod"
        );
        assert_eq!(r(&fake(&["password", ": ", "finta"])), "password: ***");
        assert_eq!(r(r#"{"api_key":"k-123"}"#), r#"{"api_key":"***"}"#);
        // Formato di un id di chiave AWS, composto per non sembrarne una vera.
        let aws = fake(&["AWS AKIA", &"X".repeat(16)]);
        assert_eq!(r(&aws), "AWS AKIA***");
        assert_eq!(r(&format!("glpat-{}", "x".repeat(20))), "glpat-***");
    }

    #[test]
    fn ordinary_lines_are_untouched_and_not_copied() {
        let line = "Switched to branch 'develop'";
        assert!(matches!(
            Redactor::default().redact(line),
            Cow::Borrowed(_)
        ));
        assert_eq!(r("Already up to date."), "Already up to date.");
    }

    #[test]
    fn literal_secrets_and_user_patterns() {
        let red = Redactor::new(&[r"INTERNO-\d+".to_owned()])
            .unwrap()
            .with_secrets(["supersegreto", "abc", "supersegreto-lungo"]);
        assert_eq!(
            red.redact("valore supersegreto-lungo e supersegreto, abc, INTERNO-42"),
            "valore *** e ***, abc, ***"
        );
        assert!(Redactor::new(&["(".to_owned()]).is_err());
    }
}
