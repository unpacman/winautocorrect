//! Additive, validating merge of an UNTRUSTED new pack into the installed pack.
//!
//! Guarantees (all tested):
//! * every installed word survives unless the signed manifest explicitly retires it;
//! * every entry of the incoming pack is syntax-checked and size-limited; bad entries are
//!   dropped and counted, never installed;
//! * a rule whose source is a valid word is dropped (never shadow valid words);
//! * frequencies merge by maximum, rules by source (newer pack wins), bigrams/guards by union.

use std::collections::{HashMap, HashSet};

use ac_core::CorrectionRule;
use ac_dictpack::PackContents;

pub const MAX_WORDS: usize = 2_000_000;
pub const MAX_RULES: usize = 300_000;
pub const MAX_BIGRAMS: usize = 500_000;
pub const MAX_GUARDS: usize = 50_000;
const MAX_WORD_CHARS: usize = 40;
const MAX_RULE_CHARS: usize = 64;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeReport {
    pub words_added: usize,
    pub words_removed: usize,
    pub rules_added: usize,
    pub rules_replaced: usize,
    pub bigrams_added: usize,
    pub guards_added: usize,
    pub rejected_entries: usize,
    pub rules_dropped_as_valid_words: usize,
}

/// A vocabulary word: letters (any script), inner apostrophe/hyphen only, no controls.
pub fn valid_word(w: &str) -> bool {
    let n = w.chars().count();
    if n == 0 || n > MAX_WORD_CHARS {
        return false;
    }
    let first_ok = w.chars().next().is_some_and(char::is_alphabetic);
    let last_ok = w.chars().last().is_some_and(char::is_alphabetic);
    first_ok
        && last_ok
        && w.chars()
            .all(|c| c.is_alphabetic() || c == '\'' || c == '\u{2019}' || c == '-')
}

fn clean_rule_text(s: &str) -> bool {
    let n = s.chars().count();
    n > 0 && n <= MAX_RULE_CHARS && !s.chars().any(|c| c.is_control())
}

/// Merges `incoming` into `installed`. `removed` are lowercase words the signed manifest retires.
pub fn merge_additive(
    installed: &PackContents,
    incoming: &PackContents,
    removed: &[String],
) -> (PackContents, MergeReport) {
    let mut rep = MergeReport::default();
    let removed: HashSet<String> = removed.iter().map(|w| w.to_lowercase()).collect();

    // --- vocabulary: union by max frequency ---
    let mut vocab: HashMap<String, u32> = HashMap::new();
    for (w, f) in &installed.vocab {
        vocab.insert(w.to_lowercase(), *f);
    }
    let installed_words: HashSet<String> = vocab.keys().cloned().collect();
    for (w, f) in &incoming.vocab {
        let wl = w.to_lowercase();
        if !valid_word(&wl) {
            rep.rejected_entries += 1;
            continue;
        }
        if vocab.len() >= MAX_WORDS && !vocab.contains_key(&wl) {
            rep.rejected_entries += 1;
            continue;
        }
        let e = vocab.entry(wl).or_insert(0);
        *e = (*e).max(*f);
    }
    for r in &removed {
        if vocab.remove(r).is_some() {
            rep.words_removed += 1;
        }
    }
    rep.words_added = vocab
        .keys()
        .filter(|w| !installed_words.contains(*w))
        .count();

    // --- rules: by source, incoming wins; invalid / shadowing rules dropped ---
    let mut rules: HashMap<String, CorrectionRule> = HashMap::new();
    for r in &installed.rules {
        rules.insert(r.source.to_lowercase(), r.clone());
    }
    for r in &incoming.rules {
        let src = r.source.to_lowercase();
        if !clean_rule_text(&r.source)
            || !clean_rule_text(&r.replacement)
            || src == r.replacement.to_lowercase()
        {
            rep.rejected_entries += 1;
            continue;
        }
        if r.replacement
            .split_whitespace()
            .any(|w| !valid_word(&w.to_lowercase()))
        {
            rep.rejected_entries += 1;
            continue;
        }
        if vocab.contains_key(&src) {
            rep.rules_dropped_as_valid_words += 1;
            continue;
        }
        if rules.len() >= MAX_RULES && !rules.contains_key(&src) {
            rep.rejected_entries += 1;
            continue;
        }
        match rules.insert(src, r.clone()) {
            Some(old) if old.replacement != r.replacement => rep.rules_replaced += 1,
            Some(_) => {}
            None => rep.rules_added += 1,
        }
    }
    // an installed rule may now shadow a word the incoming pack added: the valid word wins
    rules.retain(|src, _| !vocab.contains_key(src));
    // retired words also retire rules that produced them
    rules.retain(|_, r| {
        !r.replacement
            .split_whitespace()
            .any(|w| removed.contains(&w.to_lowercase()))
    });

    // --- bigrams: union by max ---
    let mut bigrams: HashMap<(String, String), u32> = HashMap::new();
    for (a, b, f) in &installed.bigrams {
        bigrams.insert((a.to_lowercase(), b.to_lowercase()), *f);
    }
    let before = bigrams.len();
    for (a, b, f) in &incoming.bigrams {
        let (a, b) = (a.to_lowercase(), b.to_lowercase());
        if !valid_word(&a) || !valid_word(&b) || bigrams.len() >= MAX_BIGRAMS {
            rep.rejected_entries += 1;
            continue;
        }
        let e = bigrams.entry((a, b)).or_insert(0);
        *e = (*e).max(*f);
    }
    rep.bigrams_added = bigrams.len().saturating_sub(before);

    // --- homograph guards: union ---
    let mut guards: HashSet<String> = installed
        .homograph_guards
        .iter()
        .map(|g| g.to_lowercase())
        .collect();
    let gb = guards.len();
    for g in &incoming.homograph_guards {
        let g = g.to_lowercase();
        if valid_word(&g) && guards.len() < MAX_GUARDS {
            guards.insert(g);
        } else {
            rep.rejected_entries += 1;
        }
    }
    rep.guards_added = guards.len().saturating_sub(gb);

    let mut out = PackContents {
        metadata: incoming.metadata.clone(),
        vocab: vocab.into_iter().collect(),
        rules: rules.into_values().collect(),
        bigrams: bigrams.into_iter().map(|((a, b), f)| (a, b, f)).collect(),
        homograph_guards: guards.into_iter().collect(),
    };
    // deterministic output (reproducible packs)
    out.vocab.sort();
    out.rules.sort_by(|a, b| a.source.cmp(&b.source));
    out.bigrams.sort();
    out.homograph_guards.sort();
    out.metadata.total_vocab_words = out.vocab.len();
    out.metadata.total_rules = out.rules.len();
    out.metadata.total_bigrams = out.bigrams.len();
    out.metadata.total_homograph_guards = out.homograph_guards.len();
    (out, rep)
}
