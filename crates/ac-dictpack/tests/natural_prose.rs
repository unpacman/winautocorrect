//! False-change check on natural English prose (tests/sentences/natural_prose.txt, the project's
//! own docs): nearly every word there is spelt right, so a change is almost always a false one.
//! Prints every change by rule (`AC_PROSE_DUMP=1` prints each one) and caps them.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use ac_core::{CorrectionEngine, DecisionKind, WordContext};
use ac_dictpack::MultiPackManager;

fn engine() -> CorrectionEngine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mgr = Arc::new(MultiPackManager::new());
    for p in [
        "Languages/en-US",
        "Languages/en-US-rules",
        "Languages/en-US-tech",
        "Languages/en-US-med",
        "Languages/hi-Latn",
        "Languages/hi-Latn-ext",
        "Optional/hi-Latn-ambig",
        "Optional/en-US-msp",
    ] {
        mgr.mount(
            root.join(format!("Dictionaries/{p}.acpack")),
            8 * 1024 * 1024,
        )
        .expect("mount shipped pack");
    }
    CorrectionEngine::default().with_external_packs(mgr)
}

#[test]
fn natural_prose_is_left_nearly_unchanged() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/sentences/natural_prose.txt")).unwrap();
    let eng = engine();
    let dump = std::env::var("AC_PROSE_DUMP").is_ok();
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut words = 0usize;
    // Debug builds (Windows debug CI step, 25-minute budget) check every 4th line.
    let step = if cfg!(debug_assertions) { 4 } else { 1 };
    for line in text.lines().filter(|l| !l.starts_with('#')).step_by(step) {
        let mut prev: Option<String> = None;
        for tok in line.split(' ').filter(|t| !t.is_empty()) {
            if tok == "|" {
                prev = None;
                continue;
            }
            words += 1;
            let ctx = WordContext {
                at_sentence_start: prev.as_deref().is_none_or(|p| p.ends_with(['.', '!', '?'])),
                previous_word: prev.clone(),
                app_exe: Some("notepad.exe".into()),
                delimiter: Some(' '),
            };
            let d = eng.evaluate_word(tok, &ctx);
            if d.kind == DecisionKind::AutoCorrect {
                let rule = d.rule_id.clone().unwrap_or_else(|| "fuzzy".into());
                let rule = rule.split(':').take(2).collect::<Vec<_>>().join(":");
                let change = format!(
                    "{} {tok} -> {}",
                    prev.as_deref().unwrap_or("^"),
                    d.replacement.clone().unwrap_or_default()
                );
                if dump {
                    println!("CHANGE {rule}: {change}");
                }
                by.entry(rule).or_default().push(change);
            }
            prev = Some(tok.to_string());
        }
    }
    let total: usize = by.values().map(Vec::len).sum();
    println!("prose words {words}, changed {total}");
    for (k, v) in &by {
        println!("  {k}: {}", v.len());
    }
    let count = |k: &str| by.get(k).map_or(0, Vec::len);
    let possessives = by
        .values()
        .flatten()
        .filter(|c| c.contains("'s ->") || c.contains("s' ->"))
        .count();
    // Measured 2026-12-12 on the full text: 34 changes in 13,979 words, 5 of them typos the
    // docs quote on purpose (`teh`, `definately`, `dont`, `alot`, `upr`). Main had 78, most of
    // them possessives such as `the user's` -> users.
    let cap = if cfg!(debug_assertions) { 15 } else { 40 };
    assert_eq!(possessives, 0, "possessives changed: {by:?}");
    assert!(
        count("imp:joined_words") <= 2,
        "{:?}",
        by.get("imp:joined_words")
    );
    assert!(count("ctx:real_word") <= 2, "{:?}", by.get("ctx:real_word"));
    assert!(total <= cap, "too many changes to right words: {by:?}");
}
