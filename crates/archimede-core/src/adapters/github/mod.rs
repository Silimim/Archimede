//! Adapter GitHub (§10).
//!
//! - Fase 1: riconoscimento dei remote GitHub (HTTPS e SSH) → owner/repo e link "apri su
//!   GitHub", senza rete.
//! - Fase 6: autenticazione ([`auth`]: `gh auth token` o keyring), client in sola lettura
//!   con richieste condizionali e rate limit ([`api`], su `octocrab`), stato di GitHub
//!   Actions e pull request del branch corrente con polling adattivo ([`monitor`]).

pub mod api;
pub mod auth;
pub mod model;
pub mod monitor;

use crate::model::GithubRepo;

const GITHUB_HOSTS: &[&str] = &["github.com", "www.github.com", "ssh.github.com"];

/// Ricava owner/repo da un URL di remote GitHub.
///
/// Forme riconosciute: `https://github.com/owner/repo(.git)`, `http://…`, `git://…`,
/// `ssh://git@github.com[:porta]/owner/repo.git`, `git@github.com:owner/repo.git` e
/// `github.com:owner/repo`. Altri host restituiscono `None`.
pub fn parse_remote(url: &str) -> Option<(String, String)> {
    let url = url.trim();
    let (host, path) = if let Some((scheme, rest)) = url.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(
            scheme.as_str(),
            "https" | "http" | "ssh" | "git" | "git+ssh" | "ssh+git"
        ) {
            return None;
        }
        let (authority, path) = rest.split_once('/')?;
        let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        let host = host_port.split_once(':').map_or(host_port, |(h, _)| h);
        (host, path)
    } else {
        // Forma scp: [utente@]host:percorso
        let (authority, path) = url.split_once(':')?;
        if authority.contains('/') || path.starts_with("//") {
            return None;
        }
        let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        (host, path)
    };

    if !GITHUB_HOSTS.iter().any(|h| h.eq_ignore_ascii_case(host)) {
        return None;
    }

    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    if parts.next().is_some() || !valid_owner(owner) || !valid_repo(repo) {
        return None;
    }
    Some((owner.to_owned(), repo.to_owned()))
}

fn valid_owner(owner: &str) -> bool {
    !owner.is_empty()
        && owner.len() <= 39
        && owner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_repo(repo: &str) -> bool {
    !repo.is_empty()
        && repo != "."
        && repo != ".."
        && repo.len() <= 100
        && repo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Repository GitHub con i link, se il remote è su GitHub.
pub fn github_repo(remote_url: &str, branch: Option<&str>) -> Option<GithubRepo> {
    let (owner, repo) = parse_remote(remote_url)?;
    let url = format!("https://github.com/{owner}/{repo}");
    let branch_url = branch.map(|b| format!("{url}/tree/{}", encode_branch(b)));
    Some(GithubRepo {
        owner,
        repo,
        url,
        branch_url,
    })
}

/// Codifica un nome di branch per un URL, lasciando intatte le `/`.
fn encode_branch(branch: &str) -> String {
    let mut out = String::with_capacity(branch.len());
    for byte in branch.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Rimuove le credenziali (`https://utente:token@host/…`) da un URL di remote, così che
/// non finiscano mai nella UI o nei log (§13). L'utente delle forme SSH (`git@`) resta.
pub fn sanitize_remote_url(url: &str) -> String {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
    let Some((userinfo, host)) = authority.rsplit_once('@') else {
        return url.to_owned();
    };
    let is_http = scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http");
    let authority = if is_http || userinfo.contains(':') {
        host.to_owned()
    } else {
        format!("{userinfo}@{host}")
    };
    if path.is_empty() && !rest.contains('/') {
        format!("{scheme}://{authority}")
    } else {
        format!("{scheme}://{authority}/{path}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(owner: &str, repo: &str) -> Option<(String, String)> {
        Some((owner.to_owned(), repo.to_owned()))
    }

    #[test]
    fn https_remotes() {
        assert_eq!(
            parse_remote("https://github.com/Silimim/Archimede.git"),
            pair("Silimim", "Archimede")
        );
        assert_eq!(
            parse_remote("https://github.com/acme/shop-api"),
            pair("acme", "shop-api")
        );
        assert_eq!(
            parse_remote("https://github.com/acme/shop-api/"),
            pair("acme", "shop-api")
        );
        assert_eq!(
            parse_remote("https://user:ghp_secret@github.com/acme/api.js.git"),
            pair("acme", "api.js")
        );
        assert_eq!(parse_remote("HTTP://GitHub.com/acme/x"), pair("acme", "x"));
        assert_eq!(
            parse_remote("git://github.com/acme/x.git"),
            pair("acme", "x")
        );
    }

    #[test]
    fn ssh_remotes() {
        assert_eq!(
            parse_remote("git@github.com:acme/shop.git"),
            pair("acme", "shop")
        );
        assert_eq!(parse_remote("github.com:acme/shop"), pair("acme", "shop"));
        assert_eq!(
            parse_remote("ssh://git@github.com/acme/shop.git"),
            pair("acme", "shop")
        );
        assert_eq!(
            parse_remote("ssh://git@ssh.github.com:443/acme/shop.git"),
            pair("acme", "shop")
        );
    }

    #[test]
    fn non_github_or_malformed_remotes() {
        assert_eq!(parse_remote("https://gitlab.com/acme/shop.git"), None);
        assert_eq!(parse_remote("git@bitbucket.org:acme/shop.git"), None);
        assert_eq!(parse_remote("https://github.com/acme"), None);
        assert_eq!(parse_remote("https://github.com/acme/shop/tree/main"), None);
        assert_eq!(parse_remote("https://evil.com/github.com/acme/shop"), None);
        assert_eq!(parse_remote(r"C:\repos\shop"), None);
        assert_eq!(parse_remote("/srv/git/shop.git"), None);
        assert_eq!(parse_remote("file:///srv/git/shop.git"), None);
    }

    #[test]
    fn links_encode_branch_names() {
        let repo = github_repo("git@github.com:acme/shop.git", Some("feature/cart #2")).unwrap();
        assert_eq!(repo.url, "https://github.com/acme/shop");
        assert_eq!(
            repo.branch_url.as_deref(),
            Some("https://github.com/acme/shop/tree/feature/cart%20%232")
        );
        assert_eq!(
            github_repo("git@github.com:acme/shop.git", None)
                .unwrap()
                .branch_url,
            None
        );
    }

    #[test]
    fn credentials_are_removed() {
        assert_eq!(
            sanitize_remote_url("https://user:ghp_token@github.com/acme/shop.git"),
            "https://github.com/acme/shop.git"
        );
        assert_eq!(
            sanitize_remote_url("https://x-access-token@github.com/acme/shop"),
            "https://github.com/acme/shop"
        );
        assert_eq!(
            sanitize_remote_url("ssh://git@github.com/acme/shop.git"),
            "ssh://git@github.com/acme/shop.git"
        );
        assert_eq!(
            sanitize_remote_url("ssh://git:secret@host/acme/shop.git"),
            "ssh://host/acme/shop.git"
        );
        assert_eq!(
            sanitize_remote_url("git@github.com:acme/shop.git"),
            "git@github.com:acme/shop.git"
        );
        assert_eq!(
            sanitize_remote_url("https://github.com/a/b"),
            "https://github.com/a/b"
        );
    }
}
