//! Nomi delle immagini e strategia di tag (§7.3, decisione D2).
//!
//! - tag predefinito: `<branch-normalizzato>-<sha7>` (es. `feature-cart-1a2b3c4`), con
//!   `-dirty` se il working tree ha modifiche non committate (l'immagine non corrisponde
//!   esattamente al commit); su HEAD staccato `detached-<sha7>`;
//! - tag facoltativi: `latest` e tag fissi;
//! - repository: `<registry>/<immagine>`, oppure il riferimento completo se l'immagine
//!   dichiarata ha già un registry (`ghcr.io/acme/api`).
//!
//! Tutti i nomi sono validati prima di diventare argomenti di `docker` (§13): niente
//! valori che iniziano con `-`, solo i caratteri ammessi dalla specifica dei riferimenti.

use std::sync::LazyLock;

use regex::Regex;

/// Lunghezza massima di un tag (specifica OCI distribution).
pub const MAX_TAG_LEN: usize = 128;
/// Spazio riservato al branch nel tag predefinito.
const MAX_BRANCH_LEN: usize = 100;

/// Branch normalizzato per un tag: minuscole, caratteri non ammessi → `-`, separatori
/// compressi, senza `.`/`-` iniziali o finali.
pub fn normalize_branch(branch: &str) -> String {
    let mut out = String::with_capacity(branch.len());
    for c in branch.chars().flat_map(char::to_lowercase) {
        let c = if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            c
        } else {
            '-'
        };
        if c == '-' && out.ends_with('-') {
            continue;
        }
        out.push(c);
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '.');
    let mut out: String = trimmed.chars().take(MAX_BRANCH_LEN).collect();
    while out.ends_with(['-', '.']) {
        out.pop();
    }
    if out.is_empty() {
        "branch".to_owned()
    } else {
        out
    }
}

/// Tag predefinito (D2) dallo stato git del servizio.
pub fn default_tag(branch: Option<&str>, head: Option<&str>, dirty: bool) -> String {
    let sha: Option<String> = head.map(|h| h.chars().take(7).collect());
    let mut tag = match (branch, sha) {
        (Some(b), Some(sha)) => format!("{}-{sha}", normalize_branch(b)),
        (None, Some(sha)) => format!("detached-{sha}"),
        (Some(b), None) => normalize_branch(b),
        (None, None) => "unknown".to_owned(),
    };
    if dirty {
        tag.push_str("-dirty");
    }
    tag
}

/// Tag validato (`[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}`).
///
/// # Errors
///
/// Il motivo, se il tag non è valido.
pub fn validate_tag(tag: &str) -> Result<(), String> {
    let mut chars = tag.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    if !first_ok
        || tag.len() > MAX_TAG_LEN
        || !tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    {
        return Err(format!(
            "tag «{tag}» non valido: lettere, cifre, `_`, `.`, `-`, al massimo {MAX_TAG_LEN} caratteri, senza `.`/`-` iniziale"
        ));
    }
    Ok(())
}

/// Un componente del percorso di un repository (specifica OCI distribution).
static PATH_COMPONENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z0-9]+(?:(?:[._]|__|-+)[a-z0-9]+)*$")
        .unwrap_or_else(|_| unreachable!("regex valida"))
});

fn valid_path_component(part: &str) -> bool {
    PATH_COMPONENT.is_match(part)
}

/// Il primo componente è un host di registry (`ghcr.io`, `localhost:5000`).
fn is_domain(part: &str) -> bool {
    part == "localhost" || part.contains('.') || part.contains(':')
}

fn valid_domain(domain: &str) -> bool {
    let (host, port) = match domain.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => (h, Some(p)),
        _ => (domain, None),
    };
    let host_ok = if host.starts_with('[') && host.ends_with(']') {
        host.len() > 2
            && host[1..host.len() - 1]
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':')
    } else {
        !host.is_empty()
            && host.split('.').all(|label| {
                !label.is_empty()
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            })
    };
    let port_ok = port.is_none_or(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    host_ok && port_ok
}

/// Riferimento scomposto (`registry/percorso:tag`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRef {
    /// Host del registry, se presente.
    pub domain: Option<String>,
    /// Percorso (`acme/api`).
    pub path: String,
    /// Tag, se presente.
    pub tag: Option<String>,
}

impl ImageRef {
    /// Il repository senza tag.
    pub fn repository(&self) -> String {
        match &self.domain {
            Some(d) => format!("{d}/{}", self.path),
            None => self.path.clone(),
        }
    }
}

/// Scompone un riferimento (`ghcr.io/acme/api:1.2`, `api`, `localhost:5000/x@sha256:…`).
/// Il digest viene ignorato.
///
/// # Errors
///
/// Il motivo, se il riferimento non è valido.
pub fn parse_image(reference: &str) -> Result<ImageRef, String> {
    let reference = reference.trim();
    let invalid = |why: &str| Err(format!("immagine «{reference}» non valida: {why}"));
    if reference.is_empty() {
        return invalid("nome vuoto");
    }
    if reference.starts_with('-') {
        return invalid("non può iniziare con `-`");
    }
    let without_digest = reference.split('@').next().unwrap_or(reference);
    let (name, tag) = match without_digest.rsplit_once(':') {
        Some((n, t)) if !t.contains('/') => (n, Some(t.to_owned())),
        _ => (without_digest, None),
    };
    let mut parts: Vec<&str> = name.split('/').collect();
    let domain = if parts.len() > 1 && is_domain(parts[0]) {
        let d = parts.remove(0);
        if !valid_domain(d) {
            return invalid("host del registry non valido");
        }
        Some(d.to_owned())
    } else {
        None
    };
    if !parts.iter().all(|p| valid_path_component(p)) {
        return invalid("usa minuscole, cifre e i separatori `.` `_` `-` tra le parti");
    }
    if let Some(tag) = &tag {
        validate_tag(tag)?;
    }
    Ok(ImageRef {
        domain,
        path: parts.join("/"),
        tag,
    })
}

/// Registry normalizzato e validato (`https://ghcr.io/acme/` → `ghcr.io/acme`).
///
/// # Errors
///
/// Il motivo, se il registry non è valido.
pub fn normalize_registry(registry: &str) -> Result<String, String> {
    let trimmed = registry.trim();
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    let invalid = || {
        Err(format!(
            "registry «{trimmed}» non valido: usa la forma host[:porta][/percorso], es. ghcr.io/acme o localhost:5000"
        ))
    };
    if without_scheme.is_empty() || without_scheme.starts_with('-') {
        return invalid();
    }
    let mut parts = without_scheme.split('/');
    let host = parts.next().unwrap_or_default();
    // `docker.io/utente` e `utente` (Docker Hub) sono ammessi: il primo componente può
    // non essere un host.
    let host_ok = if is_domain(host) {
        valid_domain(host)
    } else {
        valid_path_component(host)
    };
    if !host_ok || !parts.all(valid_path_component) {
        return invalid();
    }
    Ok(without_scheme.to_owned())
}

/// Nome di immagine ricavato da un nome di target (`Shop API` → `shop-api`).
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "image".to_owned()
    } else {
        out
    }
}

/// Repository dell'immagine: un'immagine con registry resta com'è (senza tag), altrimenti
/// si antepone il registry del progetto, se c'è.
///
/// # Errors
///
/// Il motivo, se il nome o il registry non sono validi.
pub fn repository(registry: Option<&str>, image: &str) -> Result<String, String> {
    let parsed = parse_image(image)?;
    if parsed.domain.is_some() {
        return Ok(parsed.repository());
    }
    match registry {
        Some(r) => {
            let r = normalize_registry(r)?;
            Ok(format!("{r}/{}", parsed.path))
        }
        None => Ok(parsed.path),
    }
}

/// Host del registry a cui va un repository (`docker.io` se non è indicato).
pub fn registry_host(repository: &str) -> String {
    match repository.split_once('/') {
        Some((first, _)) if is_domain(first) => first.to_owned(),
        _ => "docker.io".to_owned(),
    }
}

/// Il repository ha un registry esplicito (si può pushare).
pub fn has_registry(repository: &str) -> bool {
    repository
        .split_once('/')
        .is_some_and(|(first, _)| is_domain(first))
}

/// Registry sulla macchina locale: non servono credenziali.
pub fn is_loopback_host(host: &str) -> bool {
    let name = host
        .strip_prefix('[')
        .and_then(|h| h.split_once(']'))
        .map_or_else(|| host.split(':').next().unwrap_or(host), |(h, _)| h);
    let name = name.to_ascii_lowercase();
    name == "localhost" || name.ends_with(".localhost") || name.starts_with("127.") || name == "::1"
}

/// Tutti i tag di un target, senza duplicati, nell'ordine: predefinito, `latest`, fissi.
pub fn tags(default: &str, latest: bool, extra: &[String]) -> Vec<String> {
    let mut out = vec![default.to_owned()];
    if latest {
        out.push("latest".to_owned());
    }
    for tag in extra {
        let tag = tag.trim();
        if !tag.is_empty() && !out.iter().any(|t| t == tag) {
            out.push(tag.to_owned());
        }
    }
    out
}

/// Nome di build arg valido (`[A-Za-z_][A-Za-z0-9_]*`): è anche il nome della variabile
/// d'ambiente con cui passa un segreto.
pub fn valid_arg_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Piattaforma valida (`os/arch[/variant]`, es. `linux/arm64/v8`).
pub fn valid_platform(platform: &str) -> bool {
    let parts: Vec<&str> = platform.split('/').collect();
    (2..=3).contains(&parts.len())
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
                && !p.starts_with('-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_are_normalized() {
        assert_eq!(normalize_branch("main"), "main");
        assert_eq!(normalize_branch("feature/Cart"), "feature-cart");
        assert_eq!(normalize_branch("fix//a b@c"), "fix-a-b-c");
        assert_eq!(normalize_branch("-.release/1.2.x-"), "release-1.2.x");
        assert_eq!(normalize_branch("ümlaut/è"), "mlaut");
        assert_eq!(normalize_branch("///"), "branch");
        assert_eq!(normalize_branch(&"a".repeat(300)).len(), 100);
        assert_eq!(
            normalize_branch(&format!("{}.-x", "a".repeat(99))),
            "a".repeat(99)
        );
    }

    #[test]
    fn default_tags_follow_d2() {
        let sha = "1a2b3c4d5e6f";
        assert_eq!(
            default_tag(Some("develop"), Some(sha), false),
            "develop-1a2b3c4"
        );
        assert_eq!(
            default_tag(Some("feature/cart"), Some(sha), true),
            "feature-cart-1a2b3c4-dirty"
        );
        assert_eq!(default_tag(None, Some(sha), false), "detached-1a2b3c4");
        assert_eq!(default_tag(Some("main"), None, false), "main");
        for tag in [
            default_tag(Some(&"x/".repeat(200)), Some(sha), true),
            default_tag(Some("Ü"), Some(sha), false),
        ] {
            validate_tag(&tag).unwrap();
        }
        assert_eq!(
            tags(
                "main-1a2b3c4",
                true,
                &["stable".into(), "latest".into(), " ".into()]
            ),
            ["main-1a2b3c4", "latest", "stable"]
        );
    }

    #[test]
    fn tags_are_validated() {
        validate_tag("v1.2.3_rc-1").unwrap();
        for bad in ["", "-x", ".x", "a b", "a:b", &"a".repeat(129)] {
            assert!(validate_tag(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn images_and_repositories() {
        let r = parse_image("ghcr.io/acme/shop-api:1.2@sha256:abc").unwrap();
        assert_eq!(
            (r.domain.as_deref(), r.path.as_str(), r.tag.as_deref()),
            (Some("ghcr.io"), "acme/shop-api", Some("1.2"))
        );
        let r = parse_image("localhost:5000/x").unwrap();
        assert_eq!((r.domain.as_deref(), r.tag), (Some("localhost:5000"), None));
        assert_eq!(parse_image("library/redis").unwrap().domain, None);
        for bad in [
            "",
            "-x",
            "Shop",
            "a//b",
            "a_-b",
            "a/",
            "a:-tag",
            "ghcr..io/a",
        ] {
            assert!(parse_image(bad).is_err(), "{bad}");
        }
        parse_image("a__b/c---d").unwrap();

        assert_eq!(
            repository(Some("ghcr.io/acme/"), "api").unwrap(),
            "ghcr.io/acme/api"
        );
        assert_eq!(
            repository(Some("https://localhost:5000"), "api:old").unwrap(),
            "localhost:5000/api"
        );
        assert_eq!(
            repository(Some("ghcr.io/acme"), "quay.io/o/api:1").unwrap(),
            "quay.io/o/api"
        );
        assert_eq!(repository(None, "api").unwrap(), "api");
        assert!(repository(Some("not a registry"), "api").is_err());
        assert_eq!(normalize_registry("acme").unwrap(), "acme");
        assert!(normalize_registry("-x").is_err());
        assert!(normalize_registry("ghcr.io/Acme").is_err());
    }

    #[test]
    fn registry_hosts() {
        assert_eq!(registry_host("ghcr.io/acme/api"), "ghcr.io");
        assert_eq!(registry_host("acme/api"), "docker.io");
        assert_eq!(registry_host("api"), "docker.io");
        assert!(has_registry("localhost:5000/api") && !has_registry("acme/api"));
        for h in [
            "localhost:5000",
            "127.0.0.1:5801",
            "[::1]:5000",
            "reg.localhost",
        ] {
            assert!(is_loopback_host(h), "{h}");
        }
        assert!(!is_loopback_host("ghcr.io") && !is_loopback_host("10.0.0.1:5000"));
    }

    #[test]
    fn slugs_args_and_platforms() {
        assert_eq!(slug("Shop API"), "shop-api");
        assert_eq!(slug("__"), "image");
        assert!(valid_arg_name("NPM_TOKEN") && valid_arg_name("_x1"));
        assert!(!valid_arg_name("1X") && !valid_arg_name("A-B") && !valid_arg_name(""));
        assert!(valid_platform("linux/amd64") && valid_platform("linux/arm64/v8"));
        assert!(!valid_platform("linux") && !valid_platform("foo/bar/baz/qux"));
        assert!(!valid_platform("linux/-x"));
    }
}
