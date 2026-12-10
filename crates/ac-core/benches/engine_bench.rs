//! Criterion benchmark suite targeting the specification's latency goals:
//! - Common explicit rule lookup: < 1 ms
//! - Fuzzy correction decision latency (p95): < 5 ms

use ac_core::{CorrectionEngine, WordContext};
use criterion::{criterion_group, criterion_main, Criterion};
use std::hint::black_box;

fn bench_engine(c: &mut Criterion) {
    let engine = CorrectionEngine::default();
    let ctx = WordContext::default();

    c.bench_function("explicit_rule_lookup_teh", |b| {
        b.iter(|| engine.evaluate_word(black_box("teh"), black_box(&ctx)))
    });

    c.bench_function("valid_word_fast_path", |b| {
        b.iter(|| engine.evaluate_word(black_box("development"), black_box(&ctx)))
    });

    c.bench_function("protected_url_skip", |b| {
        b.iter(|| engine.evaluate_word(black_box("https://example.com/teh"), black_box(&ctx)))
    });

    c.bench_function("fuzzy_typo_decision", |b| {
        b.iter(|| engine.evaluate_word(black_box("appilcation"), black_box(&ctx)))
    });
}

criterion_group!(benches, bench_engine);
criterion_main!(benches);
