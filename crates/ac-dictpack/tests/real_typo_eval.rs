//! Accuracy of the SHIPPED core English packs on REAL human misspellings (not synthetic edits).
//!
//! Corpus: `AC_TYPO_CORPUS` = TSV `typo<TAB>correct` (extra columns ignored). When unset the test
//! falls back to the Wikipedia community list shipped for the optional pack (used here purely as
//! an evaluation set - the core pack is built without it, so it is an independent measurement).
//! Prints right / wrong / missed so regressions are visible; thresholds are deliberately modest
//! and ratchet up as the dictionaries improve.

use std::path::PathBuf;
use std::sync::Arc;

use ac_core::{Aggressiveness, CorrectionEngine, DecisionKind, WordContext};
use ac_dictpack::MultiPackManager;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn engine(level: Aggressiveness, with_hinglish: bool) -> CorrectionEngine {
    let mgr = Arc::new(MultiPackManager::new());
    if with_hinglish {
        // The default install also has every Hinglish pack on; their huge spelling lists must
        // not shield English typos from correction.
        for p in [
            "Languages/hi-Latn",
            "Languages/hi-Latn-ext",
            "Optional/hi-Latn-ambig",
        ] {
            mgr.mount(
                root().join(format!("Dictionaries/{p}.acpack")),
                8 * 1024 * 1024,
            )
            .expect("mount");
        }
    }
    // The core English packs as shipped (all on by default): base + extra rules + tech + medical terms.
    for code in ["en-US", "en-US-rules", "en-US-tech", "en-US-med"] {
        mgr.mount(
            root().join(format!("Dictionaries/Languages/{code}.acpack")),
            8 * 1024 * 1024,
        )
        .expect("mount");
    }
    let mut eng = CorrectionEngine::default().with_external_packs(mgr);
    level.apply_to(&mut eng.policy);
    eng
}

fn load(path: &PathBuf) -> Vec<(String, String)> {
    std::fs::read_to_string(path)
        .expect("corpus")
        .lines()
        .filter(|l| !l.starts_with('#'))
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

fn run(
    level: Aggressiveness,
    with_hinglish: bool,
    pairs: &[(String, String)],
) -> (usize, usize, usize) {
    let eng = engine(level, with_hinglish);
    let ctx = WordContext::default();
    let (mut right, mut wrong, mut missed) = (0, 0, 0);
    for (typo, want) in pairs {
        let d = eng.evaluate_word(typo, &ctx);
        match (
            d.kind == DecisionKind::AutoCorrect,
            d.replacement.as_deref(),
        ) {
            (true, Some(r)) if r.eq_ignore_ascii_case(want) => right += 1,
            (true, _) => wrong += 1,
            _ => missed += 1,
        }
    }
    (right, wrong, missed)
}

#[test]
fn real_world_typo_accuracy_of_core_english_pack() {
    let path = std::env::var("AC_TYPO_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root().join("Dictionaries/Optional/en-US-msp/en-US-msp.tsv"));
    let pairs = load(&path);
    assert!(pairs.len() > 500, "corpus too small: {}", pairs.len());
    // A debug build is ~10x slower and the full eval took 10-15 minutes there
    // on the Windows CI runner. Debug runs measure the main level only; the
    // release pack gate (`cargo test -p ac-dictpack --release`, run by CI on
    // Linux and Windows) measures all four.
    let levels: &[(Aggressiveness, bool)] = if cfg!(debug_assertions) {
        &[(Aggressiveness::Balanced, false)]
    } else {
        &[
            (Aggressiveness::Balanced, false),
            (Aggressiveness::Aggressive, false),
            (Aggressiveness::Balanced, true),
            (Aggressiveness::Conservative, true),
        ]
    };
    for &(level, hinglish) in levels {
        let (r, w, m) = run(level, hinglish, &pairs);
        let n = pairs.len() as f64;
        eprintln!(
            "REAL-TYPO {:?}{}: n={} right={:.1}% wrong={:.2}% missed={:.1}%",
            level,
            if hinglish { " +Hinglish packs" } else { "" },
            pairs.len(),
            100.0 * r as f64 / n,
            100.0 * w as f64 / n,
            100.0 * m as f64 / n
        );
        if level == Aggressiveness::Balanced {
            // Measured 2026-12-11: 72.8 % right / 1.59 % wrong (69.9 / 1.52 with Hinglish packs:
            // a slip whose best match is a romanised word gets the stricter test).
            let floor = if hinglish { 0.68 } else { 0.70 };
            assert!((w as f64) / n < 0.02, "too many wrong corrections: {w}/{n}");
            assert!((r as f64) / n > floor, "too few right corrections: {r}/{n}");
        }
    }
}

/// Developer aid: `AC_TYPO_DUMP=path cargo test ... dump_real_typo_decisions -- --ignored`
/// writes `typo<TAB>want<TAB>got<TAB>verdict` for every pair so failures can be studied.
#[test]
#[ignore]
fn dump_real_typo_decisions() {
    let out = std::env::var("AC_TYPO_DUMP").expect("AC_TYPO_DUMP");
    let path = std::env::var("AC_TYPO_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root().join("Dictionaries/Optional/en-US-msp/en-US-msp.tsv"));
    let eng = engine(
        Aggressiveness::Balanced,
        std::env::var("AC_TYPO_HINGLISH").is_ok(),
    );
    let ctx = WordContext::default();
    let mut s = String::new();
    for (typo, want) in load(&path) {
        let d = eng.evaluate_word(&typo, &ctx);
        let verdict = match (
            d.kind == DecisionKind::AutoCorrect,
            d.replacement.as_deref(),
        ) {
            (true, Some(r)) if r.eq_ignore_ascii_case(&want) => "right",
            (true, _) => "wrong",
            _ => "missed",
        };
        s.push_str(&format!(
            "{typo}\t{want}\t{}\t{verdict}\n",
            d.replacement.unwrap_or_default()
        ));
    }
    std::fs::write(out, s).unwrap();
}
