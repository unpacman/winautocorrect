//! Replays every word from john's real typing-sim runs (tests/typing_sim/pairs.tsv) through the
//! engine with all default packs, as the live pipeline sees them (previous intended word as
//! context). Prints fix / miss / false-change rates by kind and language and the reasons for
//! misses, and fails if the rates fall below the floors. `AC_SIM_DUMP=1` prints every miss.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use ac_core::extensions::{ExternalDictProvider, PackValidity};
use ac_core::{CorrectionEngine, DecisionKind, WordContext};
use ac_dictpack::MultiPackManager;

fn engine() -> (CorrectionEngine, Arc<MultiPackManager>) {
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
    (
        CorrectionEngine::default().with_external_packs(mgr.clone()),
        mgr,
    )
}

/// What kind of mistake a typed word is, for an honest fix rate: only `non-word` and `joined`
/// mistakes always have one right answer an autocorrect can find from the word alone.
/// - `joined`: two words typed without the space between them.
/// - `unfinished`: the tester stopped typing the word part-way (`beca` for because).
/// - `shorthand`: Hinglish written without its vowels on purpose (`krna` for karna).
/// - `unknown-target`: the intended word is in none of our dictionaries (a name, a rare word,
///   the tester's own made-up word), so no dictionary fix can produce it.
/// - `real-word`: the typo is itself a real word (`of` for off): needs context to fix.
/// - `non-word`: everything else, a typo that is no word at all.
fn category(
    eng: &CorrectionEngine,
    mgr: &MultiPackManager,
    kinds: &str,
    typed: &str,
    target: &str,
) -> &'static str {
    let known = |w: &str| {
        eng.dictionary.is_valid_word(w)
            || matches!(
                mgr.validity(w),
                PackValidity::Strong | PackValidity::Weak { noisy: false, .. }
            )
    };
    let (typed, target) = (strip(typed), strip(target));
    if kinds.contains("joined") {
        "joined"
    } else if kinds.contains("truncated") {
        "unfinished"
    } else if kinds.contains("vowels") {
        "shorthand"
    } else if !known(&target) && !matches!(mgr.validity(&target), PackValidity::Weak { .. }) {
        "unknown-target"
    } else if known(&typed) {
        "real-word"
    } else {
        "non-word"
    }
}

fn strip(s: &str) -> String {
    s.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
        .to_lowercase()
}

#[test]
fn typing_sim_real_runs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = std::fs::read_to_string(root.join("tests/typing_sim/pairs.tsv")).unwrap();
    let (eng, mgr) = engine();
    let dump = std::env::var("AC_SIM_DUMP").is_ok();
    // (lang, kind) -> [mistakes, fixed, wrong]
    let mut by: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    let (mut ok_words, mut false_changes) = (0usize, 0usize);
    // The tester's deliberate made-up words and numbers: never right to change, reported apart.
    let (mut other_words, mut other_changes) = (0usize, 0usize);
    // Debug builds (the Windows debug CI step has a 25-minute budget) check every 8th word for
    // gross regressions only; release runs and gates the full set.
    let step = if cfg!(debug_assertions) { 8 } else { 1 };
    for line in data.lines().filter(|l| !l.starts_with('#')).step_by(step) {
        let c: Vec<&str> = line.split('\t').collect();
        if c.len() != 5 {
            continue;
        }
        let (lang, kinds, prev, typed, target) = (c[0], c[1], c[2], c[3], c[4]);
        let ctx = WordContext {
            at_sentence_start: prev.is_empty() || prev.ends_with(['.', '!', '?']),
            previous_word: (!prev.is_empty()).then(|| prev.to_string()),
            app_exe: Some("notepad++.exe".into()),
            delimiter: Some(' '),
        };
        let d = eng.evaluate_word(typed, &ctx);
        let out = if d.kind == DecisionKind::AutoCorrect {
            d.replacement.clone().unwrap_or_else(|| typed.to_string())
        } else {
            typed.to_string()
        };
        let typo = strip(typed) != strip(target);
        if !typo {
            if lang == "en" || lang == "hi" {
                ok_words += 1;
                if strip(&out) != strip(typed) {
                    false_changes += 1;
                    println!("FALSE {lang} {typed} -> {out}");
                }
            } else {
                other_words += 1;
                if strip(&out) != strip(typed) {
                    other_changes += 1;
                    println!("FALSE {lang} {typed} -> {out}");
                }
            }
            continue;
        }
        let kind = kinds.split(',').next().unwrap_or("").to_string();
        let cat = category(&eng, &mgr, kinds, typed, target);
        for key in [
            format!("{lang}/{kind}"),
            format!("{lang}/ALL"),
            format!("{lang}/cat:{cat}"),
        ] {
            let e = by.entry(key).or_default();
            e[0] += 1;
            if strip(&out) == strip(target) {
                e[1] += 1;
            } else if strip(&out) != strip(typed) {
                e[2] += 1;
            }
        }
        if strip(&out) == strip(typed) {
            let r = format!("{lang} {:?}", d.ignore_reason);
            *reasons.entry(r).or_default() += 1;
            if dump {
                let w = strip(typed);
                let v = if eng.dictionary.is_valid_word(&w) {
                    "builtin".to_string()
                } else {
                    format!("{:?}", mgr.validity(&w))
                };
                let tf = mgr.english_frequency(&strip(target));
                println!("MISS {lang} {kind} {cat} {typed} -> {target} | {:?} | {v} | tgt_en_freq={tf:?} | {} | {:?}", d.ignore_reason, d.explanation, d.candidates.iter().take(3).map(|c| format!("{}:{:.2}:{}:{}", c.replacement, c.score, c.frequency, c.rationale.chars().take(12).collect::<String>())).collect::<Vec<_>>());
            }
        }
    }
    println!("lang/kind                 mistakes  fixed  wrong");
    for (k, v) in &by {
        println!(
            "{k:<26}{:>6}{:>7.1}%{:>6.1}%",
            v[0],
            100.0 * v[1] as f64 / v[0] as f64,
            100.0 * v[2] as f64 / v[0] as f64
        );
    }
    println!("miss reasons: {reasons:?}");
    let fp = 100.0 * false_changes as f64 / ok_words.max(1) as f64;
    println!("false changes {false_changes}/{ok_words} ({fp:.2}%)");
    println!("made-up words and numbers changed {other_changes}/{other_words}");
    let rate = |k: &str| by.get(k).map(|v| v[1] as f64 / v[0] as f64).unwrap_or(0.0);
    let floor_en: f64 = std::env::var("AC_SIM_FLOOR_EN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.38);
    let floor_hi: f64 = std::env::var("AC_SIM_FLOOR_HI")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.24);
    let (floor_en, floor_hi) = if cfg!(debug_assertions) {
        (floor_en - 0.08, floor_hi - 0.08)
    } else {
        (floor_en, floor_hi)
    };
    assert!(rate("en/ALL") >= floor_en, "English fix rate below floor");
    assert!(rate("hi/ALL") >= floor_hi, "Hinglish fix rate below floor");
    assert!(fp <= 1.0, "false-change rate above 1%");
}

/// Words john typed without the space between them (tests/typing_sim/joined.tsv). A plain
/// joined pair of everyday words is split; a joined pair that also has a typo, or rarer
/// halves, is left alone. Never a wrong one-word "fix" of a joined pair of known words.
#[test]
fn typing_sim_joined_words() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = std::fs::read_to_string(root.join("tests/typing_sim/joined.tsv")).unwrap();
    let (eng, _) = engine();
    let (mut total, mut split, mut wrong) = (0, 0, 0);
    // lang -> [mistakes, fixed, wrong], printed in the same layout as the category table
    let mut by: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    for line in data
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
    {
        let f: Vec<&str> = line.split('\t').collect();
        let (lang, prev, typed, target) = (f[0], f[1], f[2], f[3]);
        let e = by.entry(format!("{lang}/cat:joined")).or_default();
        e[0] += 1;
        let ctx = WordContext {
            previous_word: (!prev.is_empty()).then(|| prev.to_string()),
            ..WordContext::default()
        };
        let d = eng.evaluate_word(typed, &ctx);
        total += 1;
        if std::env::var("AC_SIM_DUMP").is_ok() && d.kind != DecisionKind::AutoCorrect {
            println!(
                "JOINED KEPT {typed} (want {target}) | {:?}",
                d.ignore_reason
            );
        }
        if d.kind == DecisionKind::AutoCorrect {
            let out = d.replacement.unwrap_or_default();
            if out == target {
                split += 1;
                e[1] += 1;
            } else {
                e[2] += 1;
                wrong += 1;
                println!("JOINED WRONG {typed} -> {out} (want {target})");
            }
        }
    }
    println!("joined words: {total}, split right {split}, wrong {wrong}");
    for (k, v) in &by {
        println!(
            "{k:<26}{:>6}{:>7.1}%{:>6.1}%",
            v[0],
            100.0 * v[1] as f64 / v[0] as f64,
            100.0 * v[2] as f64 / v[0] as f64
        );
    }
    // Most of the rest also carry a typo or a capital (`tehother`, `theAb`): left alone. A few
    // Hindi ones (`vagalat`) lose to a sure one-letter fix, which keeps Hindi typos such as
    // `todar` from being split into `to dar` (measured 12/52 split, 2 wrong, both not splits).
    assert!(
        split * 100 >= total * 20,
        "too few joined words split: {split}/{total}"
    );
    assert!(wrong <= 2, "too many wrong fixes of joined words: {wrong}");
}
