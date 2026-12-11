//! Search-path benchmarks for the argus agent surface.
//!
//! The hot path is [`SearchIndex`] (tantivy, in-RAM): every observation is
//! committed on ingest and every agent query re-parses, reloads the reader,
//! and collects the top docs. Groups:
//!
//! - `search/query` — parse + reload + top-N over an index of 100 / 1000 docs
//! - `search/ingest` — add + commit for a batch of 10 docs into a fresh index
//!
//! `argus-server` is a binary-only crate, so the bench compiles the hot module
//! in by path rather than linking a library target.
//!
//! Fixtures are deterministic (no RNG): titles cycle a fixed vocabulary.
//!
//! Run everything: `cargo bench`
//! Run one group:  `cargo bench --bench search_bench -- search/query`

// Benchmarks exercise only fixed happy-path inputs; unwraps here surface
// as benchmark failures, never as production behavior.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[path = "../src/search.rs"]
mod search;

use std::hint::black_box;

use criterion::{criterion_group, criterion_main, BatchSize, BenchmarkId, Criterion, Throughput};
use search::SearchIndex;

/// Fixed vocabulary cycled by the fixture generator.
const SUBJECTS: &[&str] = &["market", "weather", "earthquake", "filing", "signal"];

/// Deterministic title for document `i`.
fn title_for(i: usize) -> String {
    format!(
        "Observation {i}: {} update for instrument SYM{:02}",
        SUBJECTS[i % SUBJECTS.len()],
        i % 50
    )
}

/// Builds an index of `docs` deterministic documents (one commit each).
fn build_index(docs: usize) -> SearchIndex {
    let index = SearchIndex::new().unwrap();
    for i in 0..docs {
        index
            .add(
                &format!("event:bench:{i}"),
                &title_for(i),
                if i % 2 == 0 { "market" } else { "world" },
                &format!("source-{}", i % 7),
            )
            .unwrap();
    }
    index
}

fn bench_query(c: &mut Criterion) {
    let mut group = c.benchmark_group("search/query");
    for docs in [100usize, 1000] {
        let index = build_index(docs);
        for limit in [10usize, 100] {
            group.throughput(Throughput::Elements(docs as u64));
            group.bench_with_input(
                BenchmarkId::new(format!("top{limit}"), docs),
                &index,
                |b, index| {
                    b.iter(|| black_box(index.search("market", limit).unwrap()));
                },
            );
        }
    }
    group.finish();
}

fn bench_ingest(c: &mut Criterion) {
    let mut group = c.benchmark_group("search/ingest");
    group.sample_size(10);
    group.bench_function("add_commit_10", |b| {
        b.iter_batched(
            || SearchIndex::new().unwrap(),
            |index| {
                for i in 0..10 {
                    index
                        .add(
                            &format!("event:bench:{i}"),
                            &title_for(i),
                            "market",
                            "bench",
                        )
                        .unwrap();
                }
                black_box(index);
            },
            BatchSize::SmallInput,
        );
    });
    group.finish();
}

criterion_group!(benches, bench_query, bench_ingest);
criterion_main!(benches);
