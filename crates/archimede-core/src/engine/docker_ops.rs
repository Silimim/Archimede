//! Esecuzione degli step Docker (§7.3, §7.4) con la CLI `docker`.
//!
//! - build: `docker buildx build --progress=plain -f <Dockerfile> -t <rif>… [--platform …]
//!   [--build-arg …] --load <contesto>`, nella cartella del repository;
//! - push: `docker push <rif>` per ogni tag, registrando i riferimenti pubblicati e il
//!   digest.
//!
//! I build arg segreti non compaiono mai negli argomenti: si passa `--build-arg NOME` e il
//! valore arriva a docker come variabile d'ambiente del solo processo figlio (dal keyring,
//! o ereditato dall'ambiente di Archimede). I valori sono aggiunti alla redazione dei log
//! dello step. Le credenziali dei registry restano a docker (docker config o credential
//! store): Archimede non le legge.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::runner::{Inner, StepContext};
use super::steps::{StepAction, StepBuildArg};
use crate::adapters::docker::settings::secret_key;
use crate::adapters::docker::{self, DockerCli};
use crate::errors::docker::{DockerOp, classify};
use crate::errors::{OpError, codes};
use crate::process::ProcessOutput;

static DIGEST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"digest: (sha256:[0-9a-f]{64})").unwrap_or_else(|_| unreachable!("regex valida"))
});

/// Valori dei build arg segreti: dal keyring, altrimenti dall'ambiente di Archimede.
/// Restituisce le coppie `(nome, valore)` da passare al processo (e da redigere).
pub(crate) async fn secret_values(
    inner: &Inner,
    project_id: &str,
    args: &[StepBuildArg],
) -> Vec<(String, String)> {
    let names: Vec<String> = args
        .iter()
        .filter(|a| a.secret)
        .map(|a| a.name.clone())
        .collect();
    if names.is_empty() {
        return Vec::new();
    }
    let secrets = std::sync::Arc::clone(&inner.secrets);
    let project = project_id.to_owned();
    tokio::task::spawn_blocking(move || {
        names
            .into_iter()
            .filter_map(|name| {
                let stored = secrets
                    .get(&secret_key(&project, &name))
                    .unwrap_or_else(|err| {
                        tracing::warn!(%err, %name, "segreto non letto dal keyring");
                        None
                    });
                stored
                    .or_else(|| std::env::var(&name).ok())
                    .filter(|v| !v.is_empty())
                    .map(|v| (name, v))
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// Versioni di docker e buildx per i report.
pub(crate) async fn describe_tools() -> Vec<String> {
    let status = docker::status().await;
    let mut out = Vec::new();
    match (&status.cli, &status.daemon.version) {
        (Some(_), Some(v)) => out.push(format!(
            "docker {v} ({})",
            status.daemon.platform.as_deref().unwrap_or("?")
        )),
        (Some(_), None) => out.push("docker (daemon non raggiungibile)".to_owned()),
        (None, _) => out.push("docker non trovato".to_owned()),
    }
    if let Some(buildx) = &status.buildx {
        out.push(format!("buildx {buildx}"));
    }
    out
}

/// Argomenti di `docker buildx build`.
fn build_args(
    repo: &Path,
    dockerfile: &str,
    context: &str,
    references: &[String],
    platforms: &[String],
    args: &[StepBuildArg],
) -> Vec<String> {
    let mut out: Vec<String> = vec![
        "buildx".into(),
        "build".into(),
        "--progress=plain".into(),
        "-f".into(),
        repo.join(dockerfile).display().to_string(),
    ];
    for reference in references {
        out.push("-t".into());
        out.push(reference.clone());
    }
    if !platforms.is_empty() {
        out.push("--platform".into());
        out.push(platforms.join(","));
    }
    for arg in args {
        out.push("--build-arg".into());
        match (&arg.value, arg.secret) {
            (Some(value), false) => out.push(format!("{}={value}", arg.name)),
            // Segreto o ereditato: il valore arriva dall'ambiente del processo.
            _ => out.push(arg.name.clone()),
        }
    }
    out.push("--load".into());
    out.push(repo.join(context).display().to_string());
    out
}

fn cli() -> Result<DockerCli, OpError> {
    DockerCli::detect().ok_or_else(|| OpError::new(codes::ENV_DOCKER_MISSING))
}

fn failure(op: DockerOp, out: &ProcessOutput) -> OpError {
    let mut err = classify(op, out.exit_code(), &out.tail);
    err.command = Some(out.command.clone());
    err
}

/// Esegue uno step Docker. `Ok` porta un'eventuale nota sull'esito.
pub(crate) async fn execute(
    ctx: &StepContext,
    action: &StepAction,
    secret_env: &[(String, String)],
) -> Result<Option<String>, OpError> {
    let repo = Path::new(&ctx.service.path);
    match action {
        StepAction::DockerBuild {
            dockerfile,
            context,
            references,
            platforms,
            build_args: args,
            ..
        } => {
            let docker = cli()?;
            let argv = build_args(repo, dockerfile, context, references, platforms, args);
            let mut spec = docker.command(argv, ctx.timeout).cwd(repo);
            for (name, value) in secret_env {
                spec = spec.env(name, value);
            }
            let out = ctx.run(spec).await?;
            if !out.success() {
                return Err(failure(DockerOp::Build, &out));
            }
            Ok(Some(match references.as_slice() {
                [one] => format!("immagine {one}"),
                [first, rest @ ..] => format!("immagine {first} (+{} tag)", rest.len()),
                [] => "immagine costruita".to_owned(),
            }))
        }
        StepAction::DockerPush { references, .. } => {
            let docker = cli()?;
            let mut pushed = Vec::new();
            let mut digest = None;
            for reference in references {
                let spec = docker.command(["push", reference.as_str()], ctx.timeout);
                let out = ctx.run(spec).await?;
                if !out.success() {
                    if !pushed.is_empty() {
                        ctx.record(|d| d.pushed.clone_from(&pushed));
                    }
                    return Err(failure(DockerOp::Push, &out));
                }
                if let Some(c) = out.tail.iter().rev().find_map(|l| DIGEST.captures(l)) {
                    digest = Some(c[1].to_owned());
                }
                pushed.push(reference.clone());
            }
            let note = match (&digest, pushed.len()) {
                (Some(d), n) => format!("{n} tag pubblicati · {}", &d[..d.len().min(19)]),
                (None, n) => format!("{n} tag pubblicati"),
            };
            ctx.record(|d| {
                d.pushed.clone_from(&pushed);
                d.digest.clone_from(&digest);
            });
            Ok(Some(note))
        }
        _ => Err(OpError::new(codes::INTERNAL_PANIC).with_detail("step non Docker")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_never_reach_the_arguments() {
        let args = build_args(
            Path::new("/repo"),
            "svc/Dockerfile",
            "svc",
            &["localhost:5000/shop-api:main-abc1234".into()],
            &["linux/amd64".into(), "linux/arm64".into()],
            &[
                StepBuildArg {
                    name: "NODE_ENV".into(),
                    value: Some("production".into()),
                    secret: false,
                },
                StepBuildArg {
                    name: "NPM_TOKEN".into(),
                    value: Some("non-deve-comparire".into()),
                    secret: true,
                },
                StepBuildArg {
                    name: "HOME_ARG".into(),
                    value: None,
                    secret: false,
                },
            ],
        );
        let joined = args.join(" ");
        assert!(!joined.contains("non-deve-comparire"));
        assert!(joined.contains("--build-arg NPM_TOKEN "));
        assert!(joined.contains("--build-arg NODE_ENV=production"));
        assert!(joined.contains("--build-arg HOME_ARG "));
        assert!(joined.contains("--platform linux/amd64,linux/arm64"));
        assert!(joined.starts_with("buildx build --progress=plain -f "));
        assert_eq!(args.last().map(|a| a.ends_with("svc")), Some(true));
    }
}
