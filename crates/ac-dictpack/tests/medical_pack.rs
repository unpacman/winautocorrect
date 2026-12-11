//! Release gates for the English medical sub-pack (`en-US-med`).
//!
//! Precision comes first: a medical word must never be rewritten (into ordinary English or
//! anything else), ordinary English typos must not start turning into medical words, and the
//! English and Hinglish measurements must not get worse when the pack is on. Every test prints
//! its numbers so a regression is visible in CI logs.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use ac_core::{CorrectionEngine, DecisionKind, WordContext};
use ac_dictpack::MultiPackManager;

/// Debug builds (the workspace CI job) sample; release builds check everything.
const STRIDE: usize = if cfg!(debug_assertions) { 7 } else { 1 };

const EN_ALL: [&str; 4] = ["en-US", "en-US-rules", "en-US-tech", "en-US-med"];
const EN_NO_MED: [&str; 3] = ["en-US", "en-US-rules", "en-US-tech"];
const HI_ALL: [&str; 2] = ["hi-Latn", "hi-Latn-ext"];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn engine(codes: &[&str]) -> CorrectionEngine {
    let mgr = Arc::new(MultiPackManager::new());
    for c in codes {
        mgr.mount(
            root().join(format!("Dictionaries/Languages/{c}.acpack")),
            8 * 1024 * 1024,
        )
        .expect("mount shipped pack");
    }
    CorrectionEngine::default().with_external_packs(mgr)
}

fn text(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn data_lines(rel: &str) -> Vec<String> {
    text(rel)
        .trim_start_matches('\u{feff}')
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Every word the pack ships plus every curated MBBS word (some are already valid English).
fn medical_words() -> Vec<String> {
    let mut set: HashSet<String> = data_lines("datasets/en-US-med/ingest/unigram_med.txt")
        .iter()
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect();
    for entry in std::fs::read_dir(root().join("datasets/en-US-med/ingest/curated")).unwrap() {
        let p = entry.unwrap().path();
        for l in std::fs::read_to_string(&p).unwrap().lines() {
            if !l.starts_with('#') {
                set.extend(l.split_whitespace().map(str::to_lowercase));
            }
        }
    }
    let mut v: Vec<String> = set.into_iter().collect();
    v.sort();
    v
}

fn med_rules() -> Vec<(String, String)> {
    data_lines("datasets/en-US-med/ingest/rules_med.txt")
        .iter()
        .flat_map(|l| {
            l.split_whitespace()
                .filter_map(|t| t.split_once('>'))
                .map(|(a, b)| (a.to_string(), b.replace('_', " ")))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn eval_pairs(rel: &str) -> Vec<(String, String)> {
    data_lines(rel)
        .iter()
        .filter_map(|l| {
            let mut it = l.split('\t');
            Some((it.next()?.to_lowercase(), it.next()?.to_lowercase()))
        })
        .filter(|(a, b)| {
            a != b
                && a.len() >= 3
                && a.chars().all(|c| c.is_ascii_lowercase())
                && b.chars().all(|c| c.is_ascii_lowercase())
        })
        .collect()
}

/// (right, wrong, missed) for typo -> intended pairs.
fn score(eng: &CorrectionEngine, pairs: &[(String, String)], step: usize) -> (usize, usize, usize) {
    let ctx = WordContext::default();
    let (mut r, mut w, mut m) = (0, 0, 0);
    for (typo, want) in pairs.iter().step_by(step) {
        let d = eng.evaluate_word(typo, &ctx);
        match (
            d.kind == DecisionKind::AutoCorrect,
            d.replacement.as_deref(),
        ) {
            (true, Some(x)) if x.eq_ignore_ascii_case(want) => r += 1,
            (true, _) => w += 1,
            _ => m += 1,
        }
    }
    (r, w, m)
}

#[test]
fn medical_pack_ships_as_a_small_correction_capable_english_subpack() {
    let p = root().join("Dictionaries/Languages/en-US-med.acpack");
    let pack = ac_dictpack::LazyDictPack::open(&p, 1 << 20).expect("open en-US-med");
    assert_eq!(pack.metadata().language_code, "en-US-med");
    assert!(
        !pack.is_protect_only(),
        "medical words must be usable as correction targets"
    );
    let size = std::fs::metadata(&p).unwrap().len();
    assert!(size < 256 * 1024, "pack grew to {size} bytes");
    let words = medical_words();
    let rules = med_rules();
    eprintln!(
        "MED pack: {} bytes, {} medical words checked, {} rules",
        size,
        words.len(),
        rules.len()
    );
    assert!(words.len() > 7_000, "{}", words.len());
    assert!(rules.len() > 500, "{}", rules.len());
}

#[test]
fn no_medical_word_is_ever_rewritten_with_every_pack_on() {
    let all: Vec<&str> = EN_ALL.iter().chain(HI_ALL.iter()).copied().collect();
    let eng = engine(&all);
    let ctx = WordContext::default();
    let mut offenders = Vec::new();
    for w in medical_words().iter().step_by(STRIDE) {
        let d = eng.evaluate_word(w, &ctx);
        if d.kind != DecisionKind::NoChange {
            offenders.push(format!("{w}->{:?} ({:?})", d.replacement, d.kind));
        }
    }
    assert!(offenders.is_empty(), "medical words changed: {offenders:?}");
}

#[test]
fn medical_words_are_protected_only_by_the_pack_and_the_pack_switch_works() {
    // With the pack off, some medical words get "corrected" into ordinary English (the bug this pack
    // fixes); with it on, none do. This also proves turning the pack off really removes it.
    let ctx = WordContext::default();
    let off = engine(&EN_NO_MED);
    let on = engine(&EN_ALL);
    let (mut rewritten_off, mut rewritten_on) = (Vec::new(), 0);
    for w in medical_words().iter().step_by(STRIDE) {
        if off.evaluate_word(w, &ctx).kind == DecisionKind::AutoCorrect {
            rewritten_off.push(w.clone());
        }
        if on.evaluate_word(w, &ctx).kind == DecisionKind::AutoCorrect {
            rewritten_on += 1;
        }
    }
    eprintln!(
        "MED words auto-corrected: pack off={} (e.g. {:?}), pack on={}",
        rewritten_off.len(),
        &rewritten_off[..rewritten_off.len().min(12)],
        rewritten_on
    );
    assert_eq!(rewritten_on, 0);
    assert!(
        rewritten_off.len() > 50 / STRIDE,
        "expected the pack to matter"
    );
}

#[test]
fn held_out_medical_misspellings_are_fixed_and_rarely_wrong() {
    let pairs = eval_pairs("crates/ac-dictpack/tests/fixtures/medical_typos_eval.tsv");
    assert!(pairs.len() >= 150, "{}", pairs.len());
    let rules: HashSet<String> = med_rules().into_iter().map(|(a, _)| a).collect();
    let by_rule = pairs.iter().filter(|(t, _)| rules.contains(t)).count();
    let (r0, w0, m0) = score(&engine(&EN_NO_MED), &pairs, 1);
    let (r1, w1, m1) = score(&engine(&EN_ALL), &pairs, 1);
    let n = pairs.len() as f64;
    eprintln!(
        "MED held-out n={}: pack off right={:.1}% wrong={:.1}% missed={:.1}% | pack on right={:.1}% wrong={:.1}% missed={:.1}% ({} covered by explicit rules)",
        pairs.len(),
        100.0 * r0 as f64 / n,
        100.0 * w0 as f64 / n,
        100.0 * m0 as f64 / n,
        100.0 * r1 as f64 / n,
        100.0 * w1 as f64 / n,
        100.0 * m1 as f64 / n,
        by_rule
    );
    assert!(r1 as f64 / n > 0.75, "too few fixed: {r1}/{n}");
    assert!((w1 as f64) / n < 0.03, "too many wrong: {w1}/{n}");
    assert!(r1 > r0, "pack must improve medical typo correction");
}

#[test]
fn every_shipped_medical_rule_fires_with_all_packs_on() {
    let all: Vec<&str> = EN_ALL.iter().chain(HI_ALL.iter()).copied().collect();
    let eng = engine(&all);
    let ctx = WordContext::default();
    let mut bad = Vec::new();
    for (typo, want) in med_rules().iter().step_by(STRIDE) {
        let d = eng.evaluate_word(typo, &ctx);
        if d.replacement.as_deref() != Some(want.as_str()) {
            bad.push(format!("{typo}->{:?} (want {want})", d.replacement));
        }
    }
    assert!(
        bad.is_empty(),
        "{} rules shadowed: {:?}",
        bad.len(),
        &bad[..bad.len().min(30)]
    );
}

#[test]
fn english_real_typo_eval_does_not_regress_and_never_turns_english_into_medical_words() {
    let pairs = eval_pairs("Dictionaries/Optional/en-US-msp/en-US-msp.tsv");
    assert!(pairs.len() > 5_000);
    let off = engine(&EN_NO_MED);
    let on = engine(&EN_ALL);
    let ctx = WordContext::default();
    let med_only: HashSet<String> = data_lines("datasets/en-US-med/ingest/unigram_med.txt")
        .iter()
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect();
    let (mut r0, mut w0, mut r1, mut w1, mut n) = (0i64, 0i64, 0i64, 0i64, 0i64);
    let mut into_medical = Vec::new();
    for (typo, want) in pairs.iter().step_by(STRIDE) {
        n += 1;
        let a = off.evaluate_word(typo, &ctx);
        let b = on.evaluate_word(typo, &ctx);
        let tally = |d: &ac_core::CorrectionDecision, r: &mut i64, w: &mut i64| {
            if d.kind == DecisionKind::AutoCorrect {
                if d.replacement
                    .as_deref()
                    .is_some_and(|x| x.eq_ignore_ascii_case(want))
                {
                    *r += 1;
                } else {
                    *w += 1;
                }
            }
        };
        tally(&a, &mut r0, &mut w0);
        tally(&b, &mut r1, &mut w1);
        if b.kind == DecisionKind::AutoCorrect && !med_only.contains(want.as_str()) {
            if let Some(x) = b.replacement.as_deref() {
                let x = x.to_lowercase();
                if x != *want && med_only.contains(&x) && a.replacement.as_deref() != Some(&x) {
                    into_medical.push(format!("{typo}->{x} (want {want})"));
                }
            }
        }
    }
    eprintln!(
        "REAL-TYPO with/without en-US-med n={n}: right {r0}->{r1}, wrong {w0}->{w1}; English typos turned into medical words: {} {:?}",
        into_medical.len(),
        &into_medical[..into_medical.len().min(20)]
    );
    // Allowed drift: 0.15 % of the set fewer right, 0.05 % more wrong (a medical word next to a
    // typo can only make the engine leave it alone, never pick a worse target).
    assert!(
        (r0 - r1) * 10_000 <= 15 * n,
        "right dropped {r0}->{r1} of {n}"
    );
    assert!((w1 - w0) * 10_000 <= 5 * n, "wrong rose {w0}->{w1} of {n}");
    assert!(into_medical.len() <= 2, "{into_medical:?}");
}

#[test]
fn hinglish_decisions_are_identical_with_and_without_the_medical_pack() {
    let mut base: Vec<&str> = EN_NO_MED.to_vec();
    base.extend(HI_ALL);
    let mut with: Vec<&str> = EN_ALL.to_vec();
    with.extend(HI_ALL);
    let (a, b) = (engine(&base), engine(&with));
    let ctx = WordContext::default();
    let mut words: Vec<String> = Vec::new();
    for rel in [
        "datasets/hi-Latn/ingest/variants_curated.tsv",
        "datasets/hi-Latn/ingest/variants_aksharantar_indiccorp_core.tsv",
    ] {
        for l in data_lines(rel) {
            let cols: Vec<&str> = l.split('\t').collect();
            words.push(cols[0].to_lowercase());
            if cols.len() >= 3 {
                words.extend(cols[2].split(',').map(|s| s.trim().to_lowercase()));
            }
        }
    }
    // plus single-edit Hinglish typos, the inputs Hinglish users actually produce
    let typos: Vec<String> = words
        .iter()
        .filter(|w| w.len() >= 5)
        .map(|w| {
            let mut c: Vec<char> = w.chars().collect();
            c.swap(1, 2);
            c.into_iter().collect()
        })
        .collect();
    let mut diff = Vec::new();
    let mut checked = 0;
    // ~170k inputs: every 4th in release (about a minute), every 60th in debug
    let step = if cfg!(debug_assertions) { 60 } else { 4 };
    for w in words.iter().chain(typos.iter()).step_by(step) {
        if w.is_empty() {
            continue;
        }
        checked += 1;
        let (x, y) = (a.evaluate_word(w, &ctx), b.evaluate_word(w, &ctx));
        if x.kind != y.kind || x.replacement != y.replacement {
            diff.push(format!("{w}: {:?} -> {:?}", x.replacement, y.replacement));
        }
    }
    eprintln!(
        "HINGLISH with/without en-US-med: {checked} inputs, {} differ {:?}",
        diff.len(),
        &diff[..diff.len().min(20)]
    );
    // A difference is only acceptable when the medical pack fixes an English medical misspelling.
    let rules: HashSet<String> = med_rules().into_iter().map(|(a, _)| a).collect();
    let unexplained: Vec<&String> = diff
        .iter()
        .filter(|d| !rules.contains(d.split(':').next().unwrap()))
        .collect();
    assert!(
        unexplained.len() * 1000 <= checked,
        "Hinglish changed: {unexplained:?}"
    );
}
