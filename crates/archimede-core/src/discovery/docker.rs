//! Rilevamento dei target Docker (§5.1 punto 4, R3, R4).
//!
//! Sono target: `Dockerfile`, `*.Dockerfile`, `Dockerfile.*` (nomi senza distinzione di
//! maiuscole, esclusi i `*.dockerignore`) e i servizi con `build:` dei file
//! `docker-compose*.yml` / `compose*.yaml`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use yaml_rust2::{Yaml, YamlLoader};

use super::pathkey;
use crate::model::{BuildArg, DockerTarget, DockerTargetSource};

/// Il nome di file indica un Dockerfile.
pub fn is_dockerfile_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".dockerignore") {
        return false;
    }
    lower == "dockerfile"
        || (lower.starts_with("dockerfile.") && lower.len() > "dockerfile.".len())
        || (lower.ends_with(".dockerfile") && lower.len() > ".dockerfile".len())
}

/// Il nome di file indica un file compose.
pub fn is_compose_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (lower.starts_with("docker-compose") || lower.starts_with("compose"))
        && (lower.ends_with(".yml") || lower.ends_with(".yaml"))
}

/// Target per un Dockerfile trovato nel repository: il contesto è la sua cartella.
pub fn dockerfile_target(repo: &Path, file: &Path) -> Option<DockerTarget> {
    let dockerfile = pathkey::relative(repo, file)?;
    let dir = file.parent().unwrap_or(repo);
    let context = pathkey::relative(repo, dir)?;
    let file_name = pathkey::file_name(file);
    let lower = file_name.to_ascii_lowercase();
    let name = if lower == "dockerfile" {
        if context == "." {
            pathkey::file_name(repo)
        } else {
            pathkey::file_name(dir)
        }
    } else if let Some(suffix) = lower.strip_prefix("dockerfile.") {
        file_name[file_name.len() - suffix.len()..].to_owned()
    } else {
        file_name[..file_name.len() - ".dockerfile".len()].to_owned()
    };
    Some(DockerTarget {
        name,
        dockerfile,
        context,
        image: None,
        build_args: Vec::new(),
        platforms: Vec::new(),
        source: DockerTargetSource::Dockerfile,
        depends_on: Vec::new(),
    })
}

/// Un file compose con i soli servizi che hanno `build:` locale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposeFile {
    /// Percorso del file.
    pub path: PathBuf,
    /// Servizi con `build:`.
    pub services: Vec<ComposeService>,
}

/// Servizio compose con `build:`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposeService {
    /// Nome del servizio.
    pub name: String,
    /// `image:`, se presente.
    pub image: Option<String>,
    /// Contesto di build (assoluto).
    pub context: PathBuf,
    /// Dockerfile (assoluto).
    pub dockerfile: PathBuf,
    /// `build.args`.
    pub args: Vec<BuildArg>,
    /// `build.platforms`.
    pub platforms: Vec<String>,
    /// `depends_on` (nomi dei servizi).
    #[serde(default)]
    pub depends_on: Vec<String>,
}

/// Legge e interpreta un file compose.
///
/// # Errors
///
/// Un messaggio se il file non è leggibile o non è YAML valido.
pub fn read_compose(path: &Path) -> Result<ComposeFile, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("file non leggibile: {e}"))?;
    parse_compose(path, &text)
}

/// Interpreta il contenuto di un file compose che si trova in `path`.
///
/// # Errors
///
/// Un messaggio se il contenuto non è YAML valido.
pub fn parse_compose(path: &Path, text: &str) -> Result<ComposeFile, String> {
    let docs = YamlLoader::load_from_str(text).map_err(|e| e.to_string())?;
    let base = path.parent().unwrap_or(Path::new("."));
    let mut services = Vec::new();
    if let Some(Yaml::Hash(entries)) = docs.first().map(|d| &d["services"]) {
        for (key, service) in entries {
            let Some(name) = key.as_str() else { continue };
            if let Some(parsed) = parse_service(base, name, service) {
                services.push(parsed);
            }
        }
    }
    Ok(ComposeFile {
        path: path.to_path_buf(),
        services,
    })
}

fn parse_service(base: &Path, name: &str, service: &Yaml) -> Option<ComposeService> {
    let build = &service["build"];
    let (context, dockerfile, args, platforms) = match build {
        Yaml::String(context) => (context.as_str(), None, Vec::new(), Vec::new()),
        Yaml::Hash(_) => {
            if !matches!(build["dockerfile_inline"], Yaml::BadValue | Yaml::Null) {
                return None;
            }
            (
                build["context"].as_str().unwrap_or("."),
                build["dockerfile"].as_str(),
                parse_args(&build["args"]),
                parse_strings(&build["platforms"]),
            )
        }
        _ => return None,
    };
    if is_remote_context(context) {
        return None;
    }
    let context = pathkey::absolute(&base.join(context));
    let dockerfile = pathkey::absolute(&context.join(dockerfile.unwrap_or("Dockerfile")));
    Some(ComposeService {
        name: name.to_owned(),
        image: service["image"].as_str().map(ToOwned::to_owned),
        context,
        dockerfile,
        args,
        platforms,
        depends_on: parse_depends_on(&service["depends_on"]),
    })
}

/// `depends_on` in forma breve (lista) o estesa (mappa con le condizioni).
fn parse_depends_on(value: &Yaml) -> Vec<String> {
    match value {
        Yaml::Array(items) => items.iter().filter_map(scalar).collect(),
        Yaml::Hash(entries) => entries.keys().filter_map(scalar).collect(),
        _ => Vec::new(),
    }
}

fn is_remote_context(context: &str) -> bool {
    let lower = context.to_ascii_lowercase();
    lower.contains("://") || lower.starts_with("git@") || lower.starts_with("github.com/")
}

fn scalar(value: &Yaml) -> Option<String> {
    match value {
        Yaml::String(s) | Yaml::Real(s) => Some(s.clone()),
        Yaml::Integer(i) => Some(i.to_string()),
        Yaml::Boolean(b) => Some(b.to_string()),
        _ => None,
    }
}

fn parse_args(args: &Yaml) -> Vec<BuildArg> {
    match args {
        Yaml::Hash(entries) => entries
            .iter()
            .filter_map(|(k, v)| {
                Some(BuildArg {
                    name: scalar(k)?,
                    value: scalar(v),
                })
            })
            .collect(),
        Yaml::Array(items) => items
            .iter()
            .filter_map(|item| {
                let item = scalar(item)?;
                Some(match item.split_once('=') {
                    Some((k, v)) => BuildArg {
                        name: k.to_owned(),
                        value: Some(v.to_owned()),
                    },
                    None => BuildArg {
                        name: item,
                        value: None,
                    },
                })
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn parse_strings(value: &Yaml) -> Vec<String> {
    match value {
        Yaml::Array(items) => items.iter().filter_map(scalar).collect(),
        other => scalar(other).into_iter().collect(),
    }
}

/// Target di un servizio compose relativi al repository `repo`, se il contesto di build
/// è dentro il repository.
pub fn compose_target(
    repo: &Path,
    file: &ComposeFile,
    service: &ComposeService,
) -> Option<DockerTarget> {
    Some(DockerTarget {
        name: service.name.clone(),
        dockerfile: pathkey::relative(repo, &service.dockerfile)?,
        context: pathkey::relative(repo, &service.context)?,
        image: service.image.clone(),
        build_args: service.args.clone(),
        platforms: service.platforms.clone(),
        source: DockerTargetSource::Compose {
            file: file.path.display().to_string(),
            service: service.name.clone(),
        },
        depends_on: service.depends_on.clone(),
    })
}

/// Unisce i target trovati. Un Dockerfile già descritto da un servizio compose o da
/// `archimede.toml` compare una volta sola, nella forma dichiarata: per un Dockerfile
/// trovato nel repository il contesto (la sua cartella) è solo una stima.
pub fn merge_targets(targets: Vec<DockerTarget>) -> Vec<DockerTarget> {
    let (plain, declared): (Vec<_>, Vec<_>) = targets
        .into_iter()
        .partition(|t| matches!(t.source, DockerTargetSource::Dockerfile));
    let mut out: Vec<DockerTarget> = Vec::with_capacity(plain.len() + declared.len());
    for target in declared {
        if !out.contains(&target) {
            out.push(target);
        }
    }
    for target in plain {
        if !out
            .iter()
            .any(|t| pathkey::names_equal(&t.dockerfile, &target.dockerfile))
        {
            out.push(target);
        }
    }
    out.sort_by(|a, b| a.dockerfile.cmp(&b.dockerfile).then(a.name.cmp(&b.name)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dockerfile_names() {
        for yes in [
            "Dockerfile",
            "dockerfile",
            "Dockerfile.prod",
            "dockerfile.manager",
            "api.Dockerfile",
            "web.dockerfile",
        ] {
            assert!(is_dockerfile_name(yes), "{yes}");
        }
        for no in [
            "Dockerfile.dockerignore",
            ".dockerignore",
            "Dockerfile.",
            ".Dockerfile",
            "Dockerfiles",
            "README.md",
        ] {
            assert!(!is_dockerfile_name(no), "{no}");
        }
    }

    #[test]
    fn compose_names() {
        for yes in [
            "docker-compose.yml",
            "docker-compose.prod.yaml",
            "compose.yaml",
            "compose.override.yml",
            "Docker-Compose.YML",
        ] {
            assert!(is_compose_name(yes), "{yes}");
        }
        for no in [
            "compose.json",
            "my-compose.yml",
            "docker-compose",
            "composer.json",
        ] {
            assert!(!is_compose_name(no), "{no}");
        }
    }

    #[test]
    fn dockerfile_target_names_and_context() {
        let repo = Path::new("/w/shop");
        let root = dockerfile_target(repo, &repo.join("Dockerfile")).unwrap();
        assert_eq!(
            (
                root.name.as_str(),
                root.dockerfile.as_str(),
                root.context.as_str()
            ),
            ("shop", "Dockerfile", ".")
        );
        let nested = dockerfile_target(repo, &repo.join("services/api/Dockerfile")).unwrap();
        assert_eq!(
            (nested.name.as_str(), nested.context.as_str()),
            ("api", "services/api")
        );
        let variant = dockerfile_target(repo, &repo.join("Dockerfile.Prod")).unwrap();
        assert_eq!(variant.name, "Prod");
        let prefixed = dockerfile_target(repo, &repo.join("docker/worker.Dockerfile")).unwrap();
        assert_eq!(
            (prefixed.name.as_str(), prefixed.context.as_str()),
            ("worker", "docker")
        );
    }

    #[test]
    fn compose_services_with_build() {
        let path = Path::new("/w/shop/docker-compose.yml");
        let compose = parse_compose(
            path,
            r#"
services:
  api:
    build: ./api
    image: ghcr.io/acme/shop-api
  web:
    build:
      context: web
      dockerfile: docker/Dockerfile.prod
      args:
        NODE_ENV: production
        VERSION: 3
      platforms: ["linux/amd64", "linux/arm64"]
  worker:
    depends_on: [api]
    build:
      context: ./api
      args:
        - MODE=worker
        - TOKEN
  db:
    image: postgres:17
  remote:
    build: https://github.com/acme/remote.git#main
  inline:
    build:
      dockerfile_inline: "FROM alpine"
"#,
        )
        .unwrap();
        let names: Vec<_> = compose.services.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["api", "web", "worker"]);
        assert_eq!(compose.services[2].depends_on, ["api"]);
        let long = parse_compose(
            path,
            "services:\n  a:\n    build: .\n    depends_on:\n      b:\n        condition: service_healthy\n",
        )
        .unwrap();
        assert_eq!(long.services[0].depends_on, ["b"]);

        let web = &compose.services[1];
        assert_eq!(web.context, pathkey::absolute(Path::new("/w/shop/web")));
        assert_eq!(
            web.dockerfile,
            pathkey::absolute(Path::new("/w/shop/web/docker/Dockerfile.prod"))
        );
        assert_eq!(web.platforms, ["linux/amd64", "linux/arm64"]);
        assert_eq!(
            web.args[1],
            BuildArg {
                name: "VERSION".into(),
                value: Some("3".into())
            }
        );
        assert_eq!(
            compose.services[2].args[1],
            BuildArg {
                name: "TOKEN".into(),
                value: None
            }
        );

        let target = compose_target(Path::new("/w/shop/web"), &compose, web).unwrap();
        assert_eq!(
            (target.dockerfile.as_str(), target.context.as_str()),
            ("docker/Dockerfile.prod", ".")
        );
        assert!(compose_target(Path::new("/w/blog"), &compose, web).is_none());
    }

    #[test]
    fn invalid_or_empty_compose() {
        let path = Path::new("/w/x/compose.yaml");
        assert!(parse_compose(path, "services: [unclosed").is_err());
        assert!(parse_compose(path, "").unwrap().services.is_empty());
        assert!(
            parse_compose(path, "version: '3'")
                .unwrap()
                .services
                .is_empty()
        );
    }

    #[test]
    fn compose_wins_over_plain_dockerfile() {
        let repo = Path::new("/w/api");
        let plain = dockerfile_target(repo, &repo.join("Dockerfile")).unwrap();
        let compose = DockerTarget {
            name: "api".into(),
            image: Some("acme/api".into()),
            source: DockerTargetSource::Compose {
                file: "/w/docker-compose.yml".into(),
                service: "api".into(),
            },
            ..plain.clone()
        };
        let other = dockerfile_target(repo, &repo.join("Dockerfile.dev")).unwrap();
        let merged = merge_targets(vec![plain, other.clone(), compose.clone()]);
        assert_eq!(merged, vec![compose, other]);
    }
}
