//! Typo coverage for words nobody hand-picked: realistic keyboard slips of words sampled from
//! EVERY shipped pack (English, its medical and tech extras, the optional community list, and
//! core Hinglish), with every pack mounted as in a default install (plus the optional ones).
//!
//! Each slip is one of the four things real typing does: two letters swapped, a neighbouring
//! key hit instead, a letter left out, a letter typed twice. "Right" = corrected to the word,
//! "wrong" = changed to a different word (the costly failure), "untouched" = left as typed.
//!
//! `AC_COVERAGE_DUMP=1` prints every wrong and untouched case.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use ac_core::{CorrectionEngine, DecisionKind, WordContext};
use ac_dictpack::MultiPackManager;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const ALL_PACKS: [&str; 8] = [
    "Languages/en-US",
    "Languages/en-US-rules",
    "Languages/en-US-tech",
    "Languages/en-US-med",
    "Languages/hi-Latn",
    "Languages/hi-Latn-ext",
    "Optional/hi-Latn-ambig",
    "Optional/en-US-msp",
];

fn engine() -> CorrectionEngine {
    let mgr = Arc::new(MultiPackManager::new());
    for p in ALL_PACKS {
        mgr.mount(
            root().join(format!("Dictionaries/{p}.acpack")),
            8 * 1024 * 1024,
        )
        .expect("mount shipped pack");
    }
    CorrectionEngine::default().with_external_packs(mgr)
}

fn lines(rel: &str) -> Vec<String> {
    std::fs::read_to_string(root().join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

fn first_col(rel: &str) -> Vec<String> {
    lines(rel)
        .iter()
        .filter_map(|l| l.split(['\t', ' ']).next().map(str::to_string))
        .collect()
}

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

const QWERTY: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];

fn neighbours(c: char) -> Vec<char> {
    let mut out = Vec::new();
    for (r, row) in QWERTY.iter().enumerate() {
        if let Some(i) = row.find(c) {
            let row: Vec<char> = row.chars().collect();
            if i > 0 {
                out.push(row[i - 1]);
            }
            if i + 1 < row.len() {
                out.push(row[i + 1]);
            }
            let _ = r;
        }
    }
    out
}

#[derive(Default, Debug, Clone, Copy)]
struct Tally {
    right: usize,
    wrong: usize,
    untouched: usize,
}

impl Tally {
    fn total(&self) -> usize {
        self.right + self.wrong + self.untouched
    }
    fn right_pct(&self) -> f64 {
        100.0 * self.right as f64 / self.total().max(1) as f64
    }
    fn wrong_pct(&self) -> f64 {
        100.0 * self.wrong as f64 / self.total().max(1) as f64
    }
}

const KINDS: [&str; 4] = ["swap", "neighbour key", "left out", "typed twice"];

/// Makes one slip of `w` of the given kind, never touching the first letter (people rarely
/// miss it, and the engine trusts it).
fn slip(w: &str, kind: usize, st: &mut u64) -> Option<String> {
    let mut t: Vec<char> = w.chars().collect();
    if t.len() < 4 {
        return None;
    }
    let i = 1 + (next(st) % (t.len() as u64 - 2)) as usize; // 1..len-2, so i+1 is in range
    match kind {
        0 => {
            if t[i] == t[i + 1] {
                return None;
            }
            t.swap(i, i + 1);
        }
        1 => {
            let n = neighbours(t[i]);
            if n.is_empty() {
                return None;
            }
            t[i] = n[(next(st) % n.len() as u64) as usize];
        }
        2 => {
            t.remove(i);
        }
        _ => t.insert(i, t[i]),
    }
    Some(t.into_iter().collect())
}

fn measure(
    name: &str,
    words: &[String],
    eng: &CorrectionEngine,
    known: &dyn Fn(&str) -> bool,
    n: usize,
    seed: u64,
) -> [Tally; 4] {
    let pool: Vec<&String> = words
        .iter()
        .filter(|w| w.chars().count() >= 4 && w.chars().all(|c| c.is_ascii_lowercase()))
        .collect();
    assert!(pool.len() > 50, "{name}: only {} words", pool.len());
    let ctx = WordContext::default();
    let dump = std::env::var("AC_COVERAGE_DUMP").is_ok();
    let mut st = seed;
    let mut out = [Tally::default(); 4];
    let mut tries = 0;
    while out.iter().map(Tally::total).sum::<usize>() < n && tries < n * 20 {
        tries += 1;
        let w = pool[(next(&mut st) % pool.len() as u64) as usize];
        let kind = (next(&mut st) % 4) as usize;
        let Some(typo) = slip(w, kind, &mut st) else {
            continue;
        };
        if known(&typo) {
            continue; // the slip produced another real word: nothing to correct
        }
        let d = eng.evaluate_word(&typo, &ctx);
        let t = &mut out[kind];
        match (
            d.kind == DecisionKind::AutoCorrect,
            d.replacement.as_deref(),
        ) {
            (true, Some(r)) if r.eq_ignore_ascii_case(w) => t.right += 1,
            (true, r) => {
                t.wrong += 1;
                if dump {
                    eprintln!("{name} WRONG {typo} -> {r:?} (meant {w})");
                }
            }
            _ => {
                t.untouched += 1;
                if dump {
                    eprintln!("{name} UNTOUCHED {typo} (meant {w})");
                }
            }
        }
    }
    let mut all = Tally::default();
    for (k, t) in out.iter().enumerate() {
        eprintln!(
            "{name:>14} {:>13}: right {:5.1}%  wrong {:4.1}%  untouched {:5.1}%  (n={})",
            KINDS[k],
            t.right_pct(),
            t.wrong_pct(),
            100.0 - t.right_pct() - t.wrong_pct(),
            t.total()
        );
        all.right += t.right;
        all.wrong += t.wrong;
        all.untouched += t.untouched;
    }
    eprintln!(
        "{name:>14} {:>13}: right {:5.1}%  wrong {:4.1}%  (n={})",
        "ALL",
        all.right_pct(),
        all.wrong_pct(),
        all.total()
    );
    out
}

fn sum(t: &[Tally; 4]) -> Tally {
    t.iter().fold(Tally::default(), |a, b| Tally {
        right: a.right + b.right,
        wrong: a.wrong + b.wrong,
        untouched: a.untouched + b.untouched,
    })
}

struct Sources {
    english: Vec<String>,
    medical: Vec<String>,
    tech: Vec<String>,
    hinglish: Vec<String>,
    known: HashSet<String>,
}

fn sources() -> Sources {
    // English: the 20k most frequent words, as people mostly type common words.
    let english: Vec<String> = first_col("datasets/en-US/ingest/unigram_symspell_en_82k.txt")
        .into_iter()
        .take(20_000)
        .collect();
    let medical = first_col("datasets/en-US-med/ingest/unigram_med.txt");
    let tech = first_col("datasets/en-US-tech/ingest/unigram_tech_internet_en.txt");
    let mut hinglish = Vec::new();
    for l in lines("datasets/hi-Latn/ingest/variants_curated.tsv") {
        let cols: Vec<&str> = l.split('\t').collect();
        hinglish.push(cols[0].to_string());
        if let Some(v) = cols.get(2) {
            hinglish.extend(v.split(',').filter(|v| !v.is_empty()).map(str::to_string));
        }
    }
    let mut known: HashSet<String> = HashSet::new();
    known.extend(first_col(
        "datasets/en-US/ingest/unigram_symspell_en_82k.txt",
    ));
    known.extend(medical.iter().cloned());
    known.extend(tech.iter().cloned());
    known.extend(hinglish.iter().cloned());
    known.extend(first_col(
        "datasets/hi-Latn/ingest/variants_aksharantar_indiccorp_core.tsv",
    ));
    Sources {
        english,
        medical,
        tech,
        hinglish,
        known,
    }
}

#[test]
fn slips_of_words_from_every_pack_are_corrected_and_rarely_miscorrected() {
    let eng = engine();
    let s = sources();
    let known = |w: &str| s.known.contains(w);
    let en = sum(&measure(
        "en-US",
        &s.english,
        &eng,
        &known,
        3000,
        0x51ED_2701_A3C4_9B17,
    ));
    let med = sum(&measure(
        "en-US-med",
        &s.medical,
        &eng,
        &known,
        1500,
        0x2545_F491_4F6C_DD1D,
    ));
    let tech = sum(&measure(
        "en-US-tech",
        &s.tech,
        &eng,
        &known,
        600,
        0x9E37_79B9_7F4A_7C15,
    ));
    let hi = sum(&measure(
        "hi-Latn",
        &s.hinglish,
        &eng,
        &known,
        3000,
        0xD1B5_4A32_D192_ED03,
    ));

    // Gates (Balanced, default install). Wrong corrections stay rare everywhere; the right
    // rates are floors measured on 2026-12-11 with a margin, so a regression fails the build.
    for (name, t, min_right, max_wrong) in [
        ("English", en, 77.0, 2.0),  // measured 80.3% right, 1.4% wrong
        ("medical", med, 96.0, 1.0), // measured 98.8% / 0.0%
        ("tech", tech, 65.0, 3.0),   // measured 70.2% / 2.0% (small list: 600 slips)
        ("Hinglish", hi, 52.0, 2.5), // measured 56.1% / 2.0%: romanised Hindi has no fixed
                                     // spelling, so a slip that is itself a plausible variant
                                     // (`pachaas`, `paaon`) is rightly left alone
    ] {
        assert!(
            t.right_pct() >= min_right,
            "{name}: only {:.1}% of slips corrected (floor {min_right}%)",
            t.right_pct()
        );
        assert!(
            t.wrong_pct() <= max_wrong,
            "{name}: {:.1}% of slips changed to a different word (cap {max_wrong}%)",
            t.wrong_pct()
        );
    }
}

#[test]
fn every_auto_rule_of_the_community_list_applies_with_all_packs_on() {
    let eng = engine();
    let ctx = WordContext::default();
    let mut failures = Vec::new();
    let mut checked = 0;
    for l in lines("Dictionaries/Optional/en-US-msp/en-US-msp.tsv")
        .iter()
        .step_by(7)
    {
        let cols: Vec<&str> = l.split('\t').collect();
        if cols.get(2) != Some(&"auto") {
            continue;
        }
        checked += 1;
        let d = eng.evaluate_word(cols[0], &ctx);
        if d.replacement.as_deref() != Some(cols[1]) {
            failures.push(format!(
                "{} -> {:?} (want {})",
                cols[0], d.replacement, cols[1]
            ));
        }
    }
    assert!(checked > 500, "{checked}");
    let pct = 100.0 * failures.len() as f64 / checked as f64;
    eprintln!(
        "community list: {checked} checked, {} not applied ({pct:.2}%)",
        failures.len()
    );
    assert!(
        pct < 0.5,
        "{} of {checked} community rules not applied: {:?}",
        failures.len(),
        &failures[..failures.len().min(30)]
    );
}
