//! Same replay as ac-dictpack/tests/typing_sim_eval.rs, but through the real AppService
//! engine (default config, shipped packs copied into a portable root), as the live app runs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ac_core::{DecisionKind, WordContext};
use ac_service::AppService;
use ac_storage::PortablePaths;

fn open(d: &Path) -> std::sync::Arc<AppService> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for sub in ["Languages", "Optional"] {
        std::fs::create_dir_all(d.join("Dictionaries").join(sub)).unwrap();
        for e in std::fs::read_dir(root.join("Dictionaries").join(sub))
            .unwrap()
            .flatten()
        {
            if e.path().is_file() {
                std::fs::copy(
                    e.path(),
                    d.join("Dictionaries").join(sub).join(e.file_name()),
                )
                .unwrap();
            }
        }
    }
    AppService::open(PortablePaths::from_root(d)).unwrap()
}

fn strip(s: &str) -> String {
    s.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
        .to_lowercase()
}

#[test]
fn typing_sim_real_runs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = std::fs::read_to_string(root.join("tests/typing_sim/pairs.tsv")).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let svc = open(tmp.path());
    println!("packs: {:?}", svc.loaded_language_packs());
    let eng = svc.engine.read();
    let dump = std::env::var("AC_SIM_DUMP").is_ok();
    // (lang, kind) -> [mistakes, fixed, wrong]
    let mut by: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    let (mut ok_words, mut false_changes) = (0usize, 0usize);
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
            }
            continue;
        }
        let kind = kinds.split(',').next().unwrap_or("").to_string();
        for key in [format!("{lang}/{kind}"), format!("{lang}/ALL")] {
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
                println!(
                    "MISS {lang} {kind} {typed} -> {target} | {:?} | {}",
                    d.ignore_reason, d.explanation
                );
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
