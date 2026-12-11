//! Whole sentences, typed the way people type: English, Hinglish and both mixed, with
//! intentional misspellings of different kinds (swapped, missing, doubled, neighbouring-key
//! letters, dropped vowels) next to correct words that must stay. Every shipped pack is mounted
//! as in a default install, and each word sees the previous word as the live engine does.
//!
//! The owner's request (2026-12-11): fix words nobody hand-picked, in both languages, across all
//! the packs. `AC_SENTENCE_DUMP=1` prints every sentence with the engine's output.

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

/// Runs a sentence through the engine word by word, like the keyboard pipeline: the word before
/// is the corrected one, and a word after `.`, `!` or `?` starts a sentence.
pub fn correct_sentence(eng: &CorrectionEngine, typed: &str) -> String {
    let mut out = Vec::new();
    let mut previous: Option<String> = None;
    let mut at_start = true;
    for token in typed.split(' ') {
        let ctx = WordContext {
            at_sentence_start: at_start,
            previous_word: previous.clone(),
            app_exe: Some("notepad.exe".into()),
            delimiter: Some(' '),
        };
        let d = eng.evaluate_word(token, &ctx);
        let word = if d.kind == DecisionKind::AutoCorrect {
            d.replacement.unwrap_or_else(|| token.to_string())
        } else {
            token.to_string()
        };
        at_start = word.ends_with(['.', '!', '?']);
        previous = Some(word.clone());
        out.push(word);
    }
    out.join(" ")
}

fn corpus() -> Vec<(String, String, String)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(root.join("tests/sentences/mixed_typing.tsv"))
        .expect("sentence corpus")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            assert_eq!(c.len(), 3, "bad line: {l}");
            (c[0].to_string(), c[1].to_string(), c[2].to_string())
        })
        .collect()
}

#[derive(Default, Debug)]
struct Words {
    fixed: usize,
    missed: Vec<String>,
    wrong: Vec<String>,
    kept: usize,
    broken: Vec<String>,
}

/// Scores every word: a misspelt word is fixed, missed (left as typed) or wrong (changed to
/// something else); a right word is kept or broken. Wrong and broken are the costly failures.
fn score(group: Option<&str>) -> (Words, Vec<String>) {
    let eng = engine();
    let dump = std::env::var("AC_SENTENCE_DUMP").is_ok();
    let mut w = Words::default();
    let mut sentences_wrong = Vec::new();
    for (g, typed, want) in corpus() {
        if group.is_some_and(|x| x != g) {
            continue;
        }
        let got = correct_sentence(&eng, &typed);
        if dump {
            eprintln!("{g}: [{typed}] -> [{got}]");
        }
        if got != want {
            sentences_wrong.push(format!(
                "\n  typed: {typed}\n  want:  {want}\n  got:   {got}"
            ));
        }
        let (t, x, o): (Vec<&str>, Vec<&str>, Vec<&str>) = (
            typed.split(' ').collect(),
            want.split(' ').collect(),
            got.split(' ').collect(),
        );
        assert_eq!(t.len(), x.len(), "word count differs: {typed}");
        for i in 0..t.len() {
            let tag = format!("{} -> {} (want {})", t[i], o[i], x[i]);
            match (t[i] == x[i], o[i] == x[i]) {
                (true, true) => w.kept += 1,
                (true, false) => w.broken.push(tag),
                (false, true) => w.fixed += 1,
                (false, false) if o[i] == t[i] => w.missed.push(tag),
                (false, false) => w.wrong.push(tag),
            }
        }
    }
    (w, sentences_wrong)
}

#[test]
fn mixed_sentences_are_corrected_word_by_word() {
    let (w, sentences) = score(None);
    let misspelt = w.fixed + w.missed.len() + w.wrong.len();
    let right = w.kept + w.broken.len();
    eprintln!(
        "misspelt words: {misspelt}, fixed {} ({:.1}%), missed {}, wrong {}; right words: {right}, broken {}",
        w.fixed,
        100.0 * w.fixed as f64 / misspelt as f64,
        w.missed.len(),
        w.wrong.len(),
        w.broken.len()
    );
    eprintln!("missed: {:?}", w.missed);
    eprintln!("wrong: {:?}", w.wrong);
    eprintln!("broken: {:?}", w.broken);
    eprintln!(
        "sentences not exactly right: {}{}",
        sentences.len(),
        sentences.concat()
    );
    assert!(w.broken.is_empty(), "right words changed: {:?}", w.broken);
    assert!(
        w.wrong.is_empty(),
        "misspelt words changed to the wrong word: {:?}",
        w.wrong
    );
    assert!(
        w.fixed * 100 >= misspelt * 95,
        "only {} of {misspelt} misspelt words fixed; missed {:?}",
        w.fixed,
        w.missed
    );
}

#[test]
fn the_owners_sentence_comes_out_exactly_right() {
    let eng = engine();
    assert_eq!(
        correct_sentence(&eng, "teh bronw fxo jumpded ovre abih diwra k upr see."),
        "the brown fox jumped over abhi diwar ke upar se."
    );
}

const QWERTY: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];

fn neighbour(c: char, pick: usize) -> Option<char> {
    for row in QWERTY {
        if let Some(i) = row.find(c) {
            let row: Vec<char> = row.chars().collect();
            let n: Vec<char> = [i.checked_sub(1), Some(i + 1)]
                .into_iter()
                .flatten()
                .filter_map(|j| row.get(j).copied())
                .collect();
            return n.get(pick % n.len().max(1)).copied();
        }
    }
    None
}

/// Every slip of kind `kind` at every inner position of `w` (first letter kept).
fn slips(w: &str, kind: usize) -> Vec<String> {
    let c: Vec<char> = w.chars().collect();
    let mut out = Vec::new();
    for i in 1..c.len().saturating_sub(1) {
        let mut t = c.clone();
        match kind {
            0 if t[i] != t[i + 1] => t.swap(i, i + 1),
            1 => match neighbour(t[i], i) {
                Some(n) => t[i] = n,
                None => continue,
            },
            2 => {
                t.remove(i);
            }
            3 => t.insert(i, t[i]),
            _ => continue,
        }
        let s: String = t.into_iter().collect();
        if s != w {
            out.push(s);
        }
    }
    out
}

/// Many more variations: every correct sentence of the corpus, with ONE word (5+ letters)
/// misspelt in each of the four slip kinds at one position, still read in its sentence. The
/// rest of the sentence must come out unchanged, and the slip should be fixed or left alone,
/// rarely turned into another word.
#[test]
fn generated_variations_of_every_sentence() {
    let eng = engine();
    let dump = std::env::var("AC_SENTENCE_DUMP").is_ok();
    let (mut fixed, mut missed, mut wrong, mut broken, mut total) = (0, 0, 0, 0, 0);
    let mut wrong_examples = Vec::new();
    let mut broken_examples = Vec::new();
    for (_, _, want) in corpus() {
        let base = correct_sentence(&eng, &want);
        if base != want {
            continue; // a sentence the engine changes even when typed right is reported elsewhere
        }
        let words: Vec<&str> = want.split(' ').collect();
        for (wi, w) in words.iter().enumerate() {
            let bare = w.trim_end_matches(['.', '?', '!', ',']);
            if bare.chars().count() < 5 || !bare.chars().all(|c| c.is_ascii_lowercase()) {
                continue;
            }
            for kind in 0..4 {
                // one position per kind, chosen by the word index, keeps the run short
                let all = slips(bare, kind);
                let Some(typo) = all.get(wi % all.len().max(1)) else {
                    continue;
                };
                let typo_w = w.replacen(bare, typo, 1);
                let mut typed: Vec<String> = words.iter().map(|s| s.to_string()).collect();
                typed[wi] = typo_w.clone();
                let got = correct_sentence(&eng, &typed.join(" "));
                let g: Vec<&str> = got.split(' ').collect();
                total += 1;
                if g.iter().enumerate().any(|(j, x)| j != wi && *x != words[j]) {
                    broken += 1;
                    broken_examples.push(format!("{} -> {got}", typed.join(" ")));
                }
                if g[wi] == *w {
                    fixed += 1;
                } else if g[wi] == typo_w {
                    missed += 1;
                } else {
                    wrong += 1;
                    wrong_examples.push(format!("{typo_w} -> {} (want {w})", g[wi]));
                }
                if dump {
                    eprintln!("VAR [{}] -> [{got}]", typed.join(" "));
                }
            }
        }
    }
    let pct = |n: usize| 100.0 * n as f64 / total.max(1) as f64;
    eprintln!(
        "variations: {total}; fixed {:.1}%, left as typed {:.1}%, wrong {:.1}%, other words broken {broken}",
        pct(fixed),
        pct(missed),
        pct(wrong)
    );
    eprintln!("wrong: {wrong_examples:?}");
    assert!(total > 400, "{total}");
    assert_eq!(broken, 0, "{broken_examples:?}");
    assert!(pct(wrong) < 3.0, "too many wrong fixes: {wrong_examples:?}");
    assert!(pct(fixed) > 70.0, "only {:.1}% fixed", pct(fixed));
}

/// Developer aid, not run by default: real Hinglish chat text must come through nearly
/// unchanged. `AC_HINGLISH_CHAT=path/to/hinglishNorm.json` (the hinglishNorm corpus, CC BY-NC-SA,
/// is used only for this local measurement and never shipped or committed). Prints every
/// change by kind; written-out shorthand (nhi -> nahi) is intended, anything else is suspect.
#[test]
#[ignore]
fn real_hinglish_chat_is_left_nearly_unchanged() {
    let path = std::env::var("AC_HINGLISH_CHAT").expect("AC_HINGLISH_CHAT");
    let data: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("json");
    let eng = engine();
    let mut words = 0usize;
    let mut changes: std::collections::BTreeMap<String, usize> = Default::default();
    for item in &data {
        let typed = item["inputText"].as_str().unwrap_or_default();
        let got = correct_sentence(&eng, typed);
        for (a, b) in typed.split(' ').zip(got.split(' ')) {
            words += 1;
            if a != b {
                *changes.entry(format!("{a} -> {b}")).or_default() += 1;
            }
        }
    }
    let changed: usize = changes.values().sum();
    eprintln!(
        "sentences {}, words {words}, changed {changed} ({:.2}%)",
        data.len(),
        100.0 * changed as f64 / words as f64
    );
    let mut v: Vec<_> = changes.into_iter().collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.1));
    for (k, n) in v.iter().take(150) {
        eprintln!("{n:5} {k}");
    }
}
