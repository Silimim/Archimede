//! Classificazione degli errori di Docker (§8.3, §8.6).
//!
//! - **Build** (`docker buildx build --progress=plain`): BuildKit numera gli step (`#7 …`);
//!   quello fallito ha una riga `#7 ERROR: …`, la sua intestazione `#7 [stage 4/5] RUN …`
//!   indica l'istruzione e il riquadro `Dockerfile:14` la riga. Il parser ricava step,
//!   istruzione, file e riga, e distingue l'immagine base non scaricabile, la memoria
//!   esaurita (exit 137), il Dockerfile mancante o non valido, il disco pieno.
//! - **Push** (`docker push`): permessi, credenziali, rete, rate limit (con l'attesa di
//!   `Retry-After` quando il registry la indica) ed errori 5xx.
//!
//! Ogni codice ha almeno una fixture di log reale in `tests/fixtures/docker/` (generate da
//! `genera.sh`); un caso non riconosciuto diventa `DOCKER_BUILD_UNKNOWN` o
//! `DOCKER_PUSH_UNKNOWN` ed è comunque catturato con il suo log.

use std::sync::LazyLock;

use regex::Regex;

use super::{ErrorLocation, OpError, codes};

/// Comando docker che ha prodotto l'output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockerOp {
    /// `docker buildx build`.
    Build,
    /// `docker push`.
    Push,
}

/// Lo step di BuildKit fallito, ricavato dall'output `--progress=plain`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildFailure {
    /// Numero dello step (`#7`).
    pub step: Option<u32>,
    /// Intestazione dello step (`[build 4/5] RUN npm ci`, `[internal] load metadata …`).
    pub header: Option<String>,
    /// Messaggio della riga `#N ERROR: …`.
    pub step_error: Option<String>,
    /// File indicato nel riquadro del sorgente (`Dockerfile`).
    pub file: Option<String>,
    /// Riga del file.
    pub line: Option<u32>,
    /// Ultima riga `ERROR: …` (riepilogo della CLI), senza i prefissi ripetuti.
    pub summary: Option<String>,
}

impl BuildFailure {
    /// Step leggibile: `#7 [4/5] RUN npm ci`.
    pub fn step_label(&self) -> Option<String> {
        match (self.step, &self.header) {
            (Some(n), Some(h)) => Some(format!("#{n} {h}")),
            (None, Some(h)) => Some(h.clone()),
            (Some(n), None) => Some(format!("#{n}")),
            (None, None) => None,
        }
    }

    /// Lo step fallito è interno (caricamento del Dockerfile o dei metadati).
    fn is_internal(&self) -> bool {
        self.header
            .as_deref()
            .is_some_and(|h| h.starts_with("[internal]"))
    }
}

static STEP_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^#(\d+) (\[[^\]]+\].*)$").unwrap_or_else(|_| unreachable!("regex valida"))
});
static STEP_ERROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^#(\d+) ERROR: (.*)$").unwrap_or_else(|_| unreachable!("regex valida"))
});
/// Riepilogo finale di BuildKit: ` > [4/5] RUN npm ci:` (resta nelle ultime righe anche
/// quando l'intestazione `#N [...]` è uscita dalla coda dell'output).
static SUMMARY_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*> (\[[^\]]+\].*):$").unwrap_or_else(|_| unreachable!("regex valida"))
});
static FILE_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([^\s:][^\s]*?):(\d+)$").unwrap_or_else(|_| unreachable!("regex valida"))
});
static PARSE_ERROR_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)parse error on line (\d+)").unwrap_or_else(|_| unreachable!("regex valida"))
});
static EXIT_CODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"did not complete successfully: exit code: (\d+)")
        .unwrap_or_else(|_| unreachable!("regex valida"))
});
static RETRY_AFTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)retry[- ]after[:=]?\s*([0-9][0-9a-zµ.]*)")
        .unwrap_or_else(|_| unreachable!("regex valida"))
});
static HTTP_5XX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b5\d\d (internal server error|not implemented|bad gateway|service unavailable|gateway time-?out)|unexpected (http )?status( code)?:? 5\d\d|status code 5\d\d",
    )
    .unwrap_or_else(|_| unreachable!("regex valida"))
});

/// Ricava lo step fallito dall'output di BuildKit.
pub fn parse_buildkit(lines: &[String]) -> BuildFailure {
    let mut failure = BuildFailure::default();
    let mut headers: Vec<(u32, String)> = Vec::new();
    for line in lines {
        let line = line.trim_end();
        if let Some(c) = STEP_ERROR.captures(line) {
            if failure.step.is_none() {
                failure.step = c[1].parse().ok();
                failure.step_error = Some(c[2].trim().to_owned());
            }
        } else if let Some(c) = STEP_HEADER.captures(line)
            && let Ok(n) = c[1].parse::<u32>()
            && !headers.iter().any(|(m, _)| *m == n)
        {
            headers.push((n, c[2].trim().to_owned()));
        }
    }
    if let Some(step) = failure.step {
        failure.header = headers
            .iter()
            .find(|(n, _)| *n == step)
            .map(|(_, h)| h.clone());
    }
    if failure.header.is_none() {
        failure.header = lines
            .iter()
            .find_map(|l| SUMMARY_HEADER.captures(l.trim_end()))
            .map(|c| c[1].trim().to_owned());
    }
    // Riquadro del sorgente: una riga `Dockerfile:14` seguita da `--------------------`.
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim();
        if let Some(c) = FILE_LINE.captures(line)
            && lines
                .get(i + 1)
                .is_some_and(|next| next.trim_start().starts_with("-----"))
        {
            failure.file = Some(c[1].to_owned());
            failure.line = c[2].parse().ok();
            break;
        }
    }
    if failure.line.is_none()
        && let Some(c) = lines.iter().find_map(|l| PARSE_ERROR_LINE.captures(l))
    {
        failure.line = c[1].parse().ok();
    }
    failure.summary = lines
        .iter()
        .rev()
        .map(|l| l.trim())
        .find(|l| l.starts_with("ERROR:") || l.starts_with("error:"))
        .map(clean_summary);
    failure
}

/// `ERROR: failed to build: failed to solve: X` → `X`.
fn clean_summary(line: &str) -> String {
    let mut text = line;
    for prefix in [
        "ERROR:",
        "error:",
        " failed to build:",
        " failed to solve:",
        " failed to compute cache key:",
    ] {
        text = text.strip_prefix(prefix).unwrap_or(text);
    }
    text.trim().to_owned()
}

fn has_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

const DAEMON_DOWN: &[&str] = &[
    "cannot connect to the docker daemon",
    "failed to connect to the docker api",
    "is the docker daemon running",
    "error during connect",
    "docker daemon is not running",
];

const NETWORK: &[&str] = &[
    "dial tcp",
    "connection refused",
    "connection reset",
    "no such host",
    "i/o timeout",
    "tls handshake timeout",
    "network is unreachable",
    "temporary failure in name resolution",
    "context deadline exceeded",
    "unexpected eof",
    "server misbehaving",
];

/// Classifica l'output di un comando docker fallito. `lines` sono le ultime righe
/// (stdout e stderr nell'ordine di arrivo, già redatte).
pub fn classify(op: DockerOp, exit_code: Option<i32>, lines: &[String]) -> OpError {
    let mut err = match op {
        DockerOp::Build => classify_build(exit_code, lines),
        DockerOp::Push => classify_push(lines),
    };
    err.exit_code = exit_code;
    err
}

fn classify_build(exit_code: Option<i32>, lines: &[String]) -> OpError {
    let text = lines.join("\n").to_lowercase();
    let failure = parse_buildkit(lines);
    let location = || ErrorLocation {
        step: failure.step_label(),
        file: failure.file.clone(),
        line: failure.line,
    };
    let detail = || {
        failure
            .step_error
            .clone()
            .or_else(|| failure.summary.clone())
            .or_else(|| last_meaningful(lines))
            .unwrap_or_default()
    };
    let with_location = |err: OpError| {
        if failure.step.is_some() || failure.line.is_some() {
            err.with_location(location())
        } else {
            err
        }
    };

    if has_any(&text, DAEMON_DOWN) {
        return OpError::new(codes::DOCKER_DAEMON_UNAVAILABLE).with_detail(detail());
    }
    if text.contains("unknown command: docker buildx")
        || text.contains("'buildx' is not a docker command")
        || (exit_code == Some(125) && text.contains("unknown flag: --progress"))
    {
        return OpError::new(codes::DOCKER_BUILDX_MISSING).with_detail(detail());
    }
    if text.contains("no space left on device") {
        let line = lines
            .iter()
            .find(|l| l.to_lowercase().contains("no space left on device"))
            .map(|l| strip_step_prefix(l));
        return with_location(
            OpError::new(codes::ENV_DISK_LOW).with_detail(line.unwrap_or_else(detail)),
        );
    }
    if has_any(
        &text,
        &[
            "failed to read dockerfile",
            "unable to prepare context",
            "dockerfile: no such file",
            "cannot locate specified dockerfile",
        ],
    ) {
        return OpError::new(codes::DOCKER_DOCKERFILE_NOT_FOUND).with_detail(detail());
    }
    if text.contains("dockerfile parse error") {
        let mut loc = location();
        loc.step = None;
        let err = OpError::new(codes::DOCKER_DOCKERFILE_INVALID).with_detail(detail());
        return if loc.line.is_some() {
            err.with_location(loc)
        } else {
            err
        };
    }
    let base_pull = failure.is_internal()
        && failure
            .header
            .as_deref()
            .is_some_and(|h| h.contains("load metadata for"))
        || text.contains("failed to resolve source metadata")
        || text.contains("pull access denied");
    if base_pull {
        let mut err =
            with_location(OpError::new(codes::DOCKER_BUILD_BASE_IMAGE_PULL).with_detail(detail()));
        // Un'immagine inesistente o senza accesso non si sistema ritentando.
        let transient =
            has_any(&text, NETWORK) || text.contains("toomanyrequests") || HTTP_5XX.is_match(&text);
        err.retryable = transient;
        if !transient {
            err.suggestion = "L'immagine base non esiste o non è accessibile: controlla nome e tag nella riga FROM indicata (e `docker login` se è privata).".to_owned();
        }
        return err;
    }
    let exit_137 = EXIT_CODE.captures_iter(&text).any(|c| &c[1] == "137");
    if exit_137
        || has_any(
            &text,
            &["oomkilled", "out of memory", "cannot allocate memory"],
        )
    {
        return with_location(OpError::new(codes::DOCKER_BUILD_OOM).with_detail(detail()));
    }
    if failure.step.is_some() && !failure.is_internal()
        || text.contains("did not complete successfully")
    {
        let mut err = OpError::new(codes::DOCKER_BUILD_STEP_FAILED).with_detail(detail());
        if let Some(step) = failure.step_label() {
            err = err.with_message(format!("lo step {step} del Dockerfile è fallito"));
        }
        return with_location(err);
    }
    with_location(OpError::new(codes::DOCKER_BUILD_UNKNOWN).with_detail(detail()))
}

fn classify_push(lines: &[String]) -> OpError {
    let text = lines.join("\n").to_lowercase();
    let detail = last_meaningful(lines).unwrap_or_default();
    if has_any(&text, DAEMON_DOWN) {
        return OpError::new(codes::DOCKER_DAEMON_UNAVAILABLE).with_detail(detail);
    }
    if has_any(
        &text,
        &[
            "tag does not exist",
            "an image does not exist locally",
            "no such image",
            "reference does not exist",
        ],
    ) {
        return OpError::new(codes::DOCKER_IMAGE_NOT_FOUND).with_detail(detail);
    }
    if has_any(
        &text,
        &[
            "toomanyrequests",
            "too many requests",
            "rate limit",
            "retry-after:",
        ],
    ) {
        let mut err = OpError::new(codes::DOCKER_REGISTRY_RATE_LIMIT).with_detail(detail);
        err.retry_after_ms = lines.iter().find_map(|l| retry_after_ms(l));
        return err;
    }
    if has_any(
        &text,
        &[
            "no basic auth credentials",
            "unauthorized",
            "authentication required",
            "may require authorization",
            "incorrect username or password",
        ],
    ) {
        return OpError::new(codes::DOCKER_REGISTRY_NO_AUTH).with_detail(detail);
    }
    if has_any(
        &text,
        &[
            "denied",
            "forbidden",
            "insufficient_scope",
            "not authorized",
        ],
    ) {
        return OpError::new(codes::DOCKER_PUSH_DENIED).with_detail(detail);
    }
    if HTTP_5XX.is_match(&text) {
        return OpError::new(codes::DOCKER_REGISTRY_5XX).with_detail(detail);
    }
    if has_any(&text, NETWORK) {
        return OpError::new(codes::DOCKER_PUSH_NETWORK).with_detail(detail);
    }
    OpError::new(codes::DOCKER_PUSH_UNKNOWN).with_detail(detail)
}

/// `#7 0.124 dd: error…` → `dd: error…`.
fn strip_step_prefix(line: &str) -> String {
    let line = line.trim();
    let rest = line
        .strip_prefix('#')
        .and_then(|r| r.split_once(' '))
        .map_or(line, |(_, r)| r);
    let rest = rest
        .split_once(' ')
        .filter(|(t, _)| t.parse::<f64>().is_ok())
        .map_or(rest, |(_, r)| r);
    rest.trim().to_owned()
}

/// L'ultima riga con un contenuto utile (non vuota, non l'aiuto della CLI).
fn last_meaningful(lines: &[String]) -> Option<String> {
    lines
        .iter()
        .rev()
        .map(|l| l.trim())
        .find(|l| {
            !l.is_empty()
                && !l.starts_with("Run 'docker")
                && !l.starts_with("Usage:")
                && !l.starts_with("See 'docker")
        })
        .map(clean_summary)
}

/// Attesa indicata dal registry (`retry-after: 7s`, `Retry-After: 30`,
/// `retry after 1m30s`), in millisecondi.
pub fn retry_after_ms(line: &str) -> Option<u32> {
    let caps = RETRY_AFTER.captures(line)?;
    let value = caps[1].trim_end_matches(['.', ',']);
    let ms = if value.chars().all(|c| c.is_ascii_digit()) {
        value.parse::<f64>().ok()? * 1000.0
    } else {
        parse_go_duration(value)?
    };
    // Valori piccoli e positivi: la conversione non perde nulla di significativo.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let ms = ms.ceil().clamp(0.0, f64::from(u32::MAX)) as u32;
    Some(ms)
}

/// Durata in formato Go (`1m30s`, `7s`, `250ms`, `172.143µs`) in millisecondi.
fn parse_go_duration(text: &str) -> Option<f64> {
    let mut total = 0.0;
    let mut rest = text;
    let mut parsed = false;
    while !rest.is_empty() {
        let num_len = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        if num_len == 0 {
            return None;
        }
        let value: f64 = rest[..num_len].parse().ok()?;
        rest = &rest[num_len..];
        let unit_len = rest
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(rest.len());
        let factor = match &rest[..unit_len] {
            "ns" => 1e-6,
            "us" | "µs" | "μs" => 1e-3,
            "ms" => 1.0,
            "s" | "" => 1000.0,
            "m" => 60_000.0,
            "h" => 3_600_000.0,
            _ => return None,
        };
        rest = &rest[unit_len..];
        total += value * factor;
        parsed = true;
    }
    parsed.then_some(total)
}

#[cfg(test)]
mod tests {
    #[test]
    fn header_from_the_final_summary_when_the_tail_is_short() {
        let lines: Vec<String> = [
            "#7 ERROR: process \"/bin/sh -c exit 3\" did not complete successfully: exit code: 3",
            "------",
            " > [4/5] RUN echo compila && exit 3:",
            "------",
            "Dockerfile:4",
            "--------------------",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let failure = super::parse_buildkit(&lines);
        assert_eq!(
            failure.step_label().as_deref(),
            Some("#7 [4/5] RUN echo compila && exit 3")
        );
        assert_eq!(failure.line, Some(4));
    }

    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn go_durations() {
        assert_eq!(parse_go_duration("7s"), Some(7000.0));
        assert_eq!(parse_go_duration("1m30s"), Some(90_000.0));
        assert_eq!(parse_go_duration("250ms"), Some(250.0));
        assert!(parse_go_duration("172.143µs").unwrap() < 1.0);
        assert_eq!(parse_go_duration("abc"), None);
        assert_eq!(
            retry_after_ms("error from registry: retry-after: 7s, allowed"),
            Some(7000)
        );
        assert_eq!(retry_after_ms("Retry-After: 30"), Some(30_000));
        assert_eq!(
            retry_after_ms("retry-after: 172.143µs, allowed: 44000/minute"),
            Some(1)
        );
        assert_eq!(retry_after_ms("nessuna attesa"), None);
    }

    #[test]
    fn buildkit_step_and_line() {
        let out = lines(
            "#6 [3/5] RUN echo a\n#6 DONE 0.2s\n\n#7 [build 4/5] RUN npm ci\n#7 0.19 x\n\
             #7 ERROR: process \"/bin/sh -c npm ci\" did not complete successfully: exit code: 1\n\
             ------\n > [build 4/5] RUN npm ci:\n------\nDockerfile:14\n--------------------\n\
               14 | >>> RUN npm ci\n--------------------\n\
             ERROR: failed to build: failed to solve: process \"/bin/sh -c npm ci\" did not complete successfully: exit code: 1",
        );
        let f = parse_buildkit(&out);
        assert_eq!(f.step, Some(7));
        assert_eq!(f.header.as_deref(), Some("[build 4/5] RUN npm ci"));
        assert_eq!((f.file.as_deref(), f.line), (Some("Dockerfile"), Some(14)));
        assert!(f.summary.unwrap().starts_with("process"));
        let err = classify(DockerOp::Build, Some(1), &out);
        assert_eq!(err.code, codes::DOCKER_BUILD_STEP_FAILED);
        let loc = err.location.unwrap();
        assert_eq!(loc.step.as_deref(), Some("#7 [build 4/5] RUN npm ci"));
        assert_eq!(loc.file_line().as_deref(), Some("Dockerfile:14"));
    }

    #[test]
    fn hub_style_push_errors() {
        for (text, code) in [
            (
                "denied: requested access to the resource is denied",
                codes::DOCKER_PUSH_DENIED,
            ),
            (
                "unauthorized: authentication required",
                codes::DOCKER_REGISTRY_NO_AUTH,
            ),
            (
                "toomanyrequests: You have reached your pull rate limit.",
                codes::DOCKER_REGISTRY_RATE_LIMIT,
            ),
            (
                "received unexpected HTTP status: 502 Bad Gateway",
                codes::DOCKER_REGISTRY_5XX,
            ),
            (
                "An image does not exist locally with the tag: x/y",
                codes::DOCKER_IMAGE_NOT_FOUND,
            ),
            (
                "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?",
                codes::DOCKER_DAEMON_UNAVAILABLE,
            ),
            ("qualcosa di strano", codes::DOCKER_PUSH_UNKNOWN),
        ] {
            assert_eq!(
                classify(DockerOp::Push, Some(1), &lines(text)).code,
                code,
                "{text}"
            );
        }
    }

    #[test]
    fn base_image_not_found_is_not_retried() {
        let out = lines(
            "#2 [internal] load metadata for docker.io/library/alpine:9\n#2 ERROR: docker.io/library/alpine:9: not found",
        );
        let err = classify(DockerOp::Build, Some(1), &out);
        assert_eq!(err.code, codes::DOCKER_BUILD_BASE_IMAGE_PULL);
        assert!(!err.retryable);
        let out = lines(
            "#2 [internal] load metadata for r.io/a:1\n#2 ERROR: failed to do request: dial tcp 1.2.3.4:443: i/o timeout",
        );
        assert!(classify(DockerOp::Build, Some(1), &out).retryable);
    }
}
