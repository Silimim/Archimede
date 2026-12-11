//! Benchmark della scansione (§14): 100 repository in 20 progetti da 5, con stato git
//! (branch, dirty, ahead/behind, remote) e ricerca dei Dockerfile. Obiettivo (§2, O1):
//! meno di 3 s.
//!
//! ```sh
//! cargo bench -p archimede-core --bench scan
//! ```

#![allow(clippy::unwrap_used, missing_docs)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Duration;

use archimede_core::discovery::grouping::build_tree;
use archimede_core::discovery::scan::scan_root;
use archimede_core::model::{OverrideSet, ScanOptions, WorkspaceRoot};
use criterion::{Criterion, criterion_group, criterion_main};

fn bench_scan(c: &mut Criterion) {
    let tmp = tempfile::tempdir().unwrap();
    let root_path = common::many_repos(tmp.path(), 100, 5);
    let root = WorkspaceRoot {
        id: 1,
        path: root_path.display().to_string(),
        options: ScanOptions::default(),
    };
    let first = scan_root(&root, &[]);
    assert_eq!(first.repos.len(), 100);

    let mut group = c.benchmark_group("discovery");
    group
        .sample_size(10)
        .measurement_time(Duration::from_secs(20));
    group.bench_function("scan_100_repos", |b| {
        b.iter(|| black_box(scan_root(black_box(&root), &[])));
    });
    let scans = BTreeMap::from([(1, first)]);
    let overrides = OverrideSet::default();
    group.bench_function("build_tree_100_repos", |b| {
        b.iter(|| {
            black_box(build_tree(
                black_box(std::slice::from_ref(&root)),
                &scans,
                &overrides,
                1,
            ))
        });
    });
    group.finish();
}

criterion_group!(benches, bench_scan);
criterion_main!(benches);
