//! Verifica in sola lettura della CI su repository reali (Fase 6): scansiona una cartella
//! (solo lettura, come l'app), prende il token da `gh auth token`, avvia il monitor vero
//! con tutti i servizi "visibili" e la finestra attiva, stampa lo stato della CI e delle
//! PR per ogni servizio e i contatori delle richieste (incluse le risposte 304).
//!
//! Nessuna scrittura sui repository né su GitHub: solo richieste `GET`.
//!
//! ```sh
//! cargo run -p archimede-core --example github_probe -- C:\Projects [secondi]
//! ```

#![allow(clippy::unwrap_used, clippy::print_stdout, missing_docs)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use archimede_core::adapters::docker::settings::MemoryStore;
use archimede_core::adapters::github::api::GithubApi;
use archimede_core::adapters::github::auth::resolve_token;
use archimede_core::adapters::github::monitor::{
    GithubEvent, GithubMonitor, MonitorConfig, targets_from_tree,
};
use archimede_core::discovery::grouping::build_tree;
use archimede_core::discovery::scan::scan_root;
use archimede_core::model::{OverrideSet, ScanOptions, WorkspaceRoot};
use archimede_core::tools::{ToolId, detect};

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let mut args = std::env::args().skip(1);
    let root_path = args.next().expect("cartella da scansionare");
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(30);

    let root = WorkspaceRoot {
        id: 1,
        path: root_path,
        options: ScanOptions::default(),
    };
    let started = Instant::now();
    let scan = scan_root(&root, &[]);
    let tree = build_tree(
        std::slice::from_ref(&root),
        &BTreeMap::from([(1, scan)]),
        &OverrideSet::default(),
        1,
    )
    .tree;
    let targets = targets_from_tree(&tree);
    println!(
        "scansione: {} progetti, {} servizi con GitHub in {:?}",
        tree.projects.len(),
        targets.len(),
        started.elapsed()
    );

    let gh = detect()
        .into_iter()
        .find(|t| t.id == ToolId::Gh)
        .and_then(|t| t.path)
        .map(PathBuf::from);
    let (token, problem) = resolve_token(gh.as_deref(), &MemoryStore::default()).await;
    let Some(token) = token else {
        println!("nessun token: {problem:?}");
        return;
    };
    let api = Arc::new(GithubApi::new(&token.value, None).unwrap());

    let monitor = GithubMonitor::start(
        Arc::new(|event| {
            if let GithubEvent::CiFailed(failure) = event {
                println!(
                    "  [evento] CI fallita: {}/{} {}",
                    failure.owner, failure.repo, failure.branch
                );
            }
        }),
        MonitorConfig::default(),
        tokio::runtime::Handle::current(),
    );
    monitor.set_api(Some(Arc::clone(&api)));
    let ids: BTreeSet<String> = targets.iter().map(|t| t.service_id.clone()).collect();
    monitor.set_targets(targets);
    monitor.set_watch(ids.clone(), BTreeSet::new(), true);

    tokio::time::sleep(Duration::from_secs(seconds)).await;
    let first = api.stats();
    // Secondo giro forzato: con le risorse invariate le risposte sono 304 (gratuite).
    for id in &ids {
        monitor.refresh(id);
    }
    tokio::time::sleep(Duration::from_secs(15)).await;
    monitor.set_watch(BTreeSet::new(), BTreeSet::new(), false);
    println!(
        "primo giro: {} richieste · secondo giro: {} richieste, di cui {} risposte 304",
        first.requests,
        api.stats().requests - first.requests,
        api.stats().not_modified - first.not_modified
    );

    let mut statuses = monitor.statuses();
    statuses.sort_by(|a, b| a.repo.cmp(&b.repo).then(a.branch.cmp(&b.branch)));
    for s in &statuses {
        let runs: Vec<String> = s
            .runs
            .iter()
            .map(|r| format!("{} #{} {:?}", r.workflow, r.number, r.state))
            .collect();
        let pulls: Vec<String> = s.pulls.iter().map(|p| format!("#{}", p.number)).collect();
        println!(
            "{:<40} {:<24} {:<9} head={:<5} runs=[{}] pr=[{}]{}",
            s.repo,
            s.branch,
            format!("{:?}", s.ci),
            s.head_matches
                .map_or_else(|| "?".to_owned(), |m| m.to_string()),
            runs.join("; "),
            pulls.join(", "),
            s.issue
                .as_ref()
                .map(|i| format!(" ISSUE {} {}", i.code, i.message))
                .unwrap_or_default()
        );
    }
    let stats = api.stats();
    println!(
        "servizi letti: {}/{} · richieste: {} (304: {}) · limite: {:?}",
        statuses.len(),
        ids.len(),
        stats.requests,
        stats.not_modified,
        api.rate()
    );
}
