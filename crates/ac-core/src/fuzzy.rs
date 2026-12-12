//! Lightweight fuzzy typo detection and conservative candidate ranking.
//!
//! Combines Optimal String Alignment (Damerau-Levenshtein) distance with
//! QWERTY keyboard adjacency weighting and normalized frequency ranking.
//! Strictly enforces ambiguity rejection: if two candidates are close in score,
//! the engine refuses to auto-correct.

use std::collections::HashMap;

use crate::dictionary::VocabularyIndex;
use crate::extensions::ExternalDictProvider;
use crate::types::{Candidate, EnginePolicy, MatchSource};

/// Computes Optimal String Alignment (restricted Damerau-Levenshtein) distance
/// between two Unicode strings, returning `None` if distance exceeds `max_dist`.
pub fn damerau_levenshtein_bounded(a: &str, b: &str, max_dist: usize) -> Option<usize> {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let len_a = a_chars.len();
    let len_b = b_chars.len();

    if len_a.abs_diff(len_b) > max_dist {
        return None;
    }
    if len_a == 0 {
        return (len_b <= max_dist).then_some(len_b);
    }
    if len_b == 0 {
        return (len_a <= max_dist).then_some(len_a);
    }

    let mut prev2 = vec![0usize; len_b + 1];
    let mut prev1: Vec<usize> = (0..=len_b).collect();
    let mut curr = vec![0usize; len_b + 1];

    for i in 1..=len_a {
        curr[0] = i;
        let mut row_min = i;
        for j in 1..=len_b {
            let cost = usize::from(a_chars[i - 1] != b_chars[j - 1]);
            let mut val = (prev1[j] + 1).min(curr[j - 1] + 1).min(prev1[j - 1] + cost);

            if i > 1
                && j > 1
                && a_chars[i - 1] == b_chars[j - 2]
                && a_chars[i - 2] == b_chars[j - 1]
            {
                val = val.min(prev2[j - 2] + 1);
            }

            curr[j] = val;
            if val < row_min {
                row_min = val;
            }
        }
        if row_min > max_dist {
            return None;
        }
        std::mem::swap(&mut prev2, &mut prev1);
        std::mem::swap(&mut prev1, &mut curr);
    }

    let dist = prev1[len_b];
    (dist <= max_dist).then_some(dist)
}

/// Returns QWERTY physical key coordinates `(row, col)` for ASCII letters.
fn qwerty_pos(c: char) -> Option<(f32, f32)> {
    let lc = c.to_ascii_lowercase();
    match lc {
        'q' => Some((0.0, 0.0)),
        'w' => Some((0.0, 1.0)),
        'e' => Some((0.0, 2.0)),
        'r' => Some((0.0, 3.0)),
        't' => Some((0.0, 4.0)),
        'y' => Some((0.0, 5.0)),
        'u' => Some((0.0, 6.0)),
        'i' => Some((0.0, 7.0)),
        'o' => Some((0.0, 8.0)),
        'p' => Some((0.0, 9.0)),
        'a' => Some((1.0, 0.25)),
        's' => Some((1.0, 1.25)),
        'd' => Some((1.0, 2.25)),
        'f' => Some((1.0, 3.25)),
        'g' => Some((1.0, 4.25)),
        'h' => Some((1.0, 5.25)),
        'j' => Some((1.0, 6.25)),
        'k' => Some((1.0, 7.25)),
        'l' => Some((1.0, 8.25)),
        'z' => Some((2.0, 0.75)),
        'x' => Some((2.0, 1.75)),
        'c' => Some((2.0, 2.75)),
        'v' => Some((2.0, 3.75)),
        'b' => Some((2.0, 4.75)),
        'n' => Some((2.0, 5.75)),
        'm' => Some((2.0, 6.75)),
        _ => None,
    }
}

/// Returns `true` if two keys are physically adjacent on a standard QWERTY layout.
pub fn is_keyboard_adjacent(a: char, b: char) -> bool {
    let (Some((r1, c1)), Some((r2, c2))) = (qwerty_pos(a), qwerty_pos(b)) else {
        return false;
    };
    let dr = r1 - r2;
    let dc = c1 - c2;
    (dr * dr + dc * dc).sqrt() <= 1.35
}

/// Classifies a single-edit typo between `typed` and `candidate` for explainability
/// and confidence weighting.
fn single_edit_bonus(typed: &str, candidate: &str) -> (f32, &'static str) {
    let a: Vec<char> = typed.chars().collect();
    let b: Vec<char> = candidate.chars().collect();

    if a.len() == b.len() {
        let diffs: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
        if diffs.len() == 2
            && diffs[0] + 1 == diffs[1]
            && a[diffs[0]] == b[diffs[1]]
            && a[diffs[1]] == b[diffs[0]]
        {
            return (0.08, "adjacent character transposition");
        }
        if diffs.len() == 1 {
            let i = diffs[0];
            if is_keyboard_adjacent(a[i], b[i]) {
                return (0.06, "keyboard-adjacent substitution");
            }
            return (0.0, "single character substitution");
        }
    } else if a.len() + 1 == b.len() {
        // The missing letter is one of a doubled pair (`helo` -> `hello`, `adress` -> `address`):
        // the most common omission of all.
        let doubled = (1..b.len()).any(|i| {
            b[i] == b[i - 1] && {
                let mut c = b.clone();
                c.remove(i);
                c == a
            }
        });
        if doubled {
            return (0.08, "missing doubled letter");
        }
        return (0.04, "single character omission");
    } else if a.len() == b.len() + 1 {
        // Which typed letter is the extra one? A letter typed twice (`witth`, `thhe`) or a
        // neighbouring key hit along with the right one (`viewq`, `ahnd`) is a typing slip.
        for i in 0..a.len() {
            let mut c = a.clone();
            let extra = c.remove(i);
            if c != b {
                continue;
            }
            let neighbours = [i.checked_sub(1).map(|j| a[j]), a.get(i + 1).copied()];
            if neighbours.iter().flatten().any(|&n| n == extra) {
                return (0.05, "extra doubled letter");
            }
            if neighbours
                .iter()
                .flatten()
                .any(|&n| is_keyboard_adjacent(n, extra))
            {
                return (0.05, "extra neighbouring key");
            }
        }
        return (0.05, "single extra/duplicated character");
    }
    (0.0, "edit-distance match")
}

/// Generates top ranked fuzzy candidates for a lowercase normalized word.
pub fn find_fuzzy_candidates(
    typed_lower: &str,
    vocab: &VocabularyIndex,
    policy: &EnginePolicy,
    limit: usize,
) -> Vec<Candidate> {
    find_fuzzy_candidates_with_packs(typed_lower, vocab, None, policy, limit)
}

/// Like [`find_fuzzy_candidates`], additionally ranking words from mounted language packs.
/// Candidates from all sources are merged (highest frequency wins for duplicates) and ranked
/// together, so a larger vocabulary can only add ambiguity (which blocks auto-correction),
/// never lower the confidence bar.
pub fn find_fuzzy_candidates_with_packs(
    typed_lower: &str,
    vocab: &VocabularyIndex,
    packs: Option<&dyn ExternalDictProvider>,
    policy: &EnginePolicy,
    limit: usize,
) -> Vec<Candidate> {
    let char_len = typed_lower.chars().count();
    // Three-letter words: only a swap of two neighbouring letters is considered (`fxo` -> `fox`,
    // `adn` -> `and`); anything looser on so short a word guesses too often.
    let swaps_only = char_len == 3 && (4..=4).contains(&policy.min_fuzzy_word_len);
    if char_len < policy.min_fuzzy_word_len && !swaps_only {
        return Vec::new();
    }

    // Distance 2 is only allowed on longer words (>= 6 chars) to keep false positives near zero.
    let effective_max_dist = if char_len >= 6 {
        policy.max_fuzzy_distance.min(2)
    } else {
        1
    };

    let extra = packs
        .map(|p| p.fuzzy_vocab_candidates(typed_lower, effective_max_dist))
        .unwrap_or_default();
    let extra_max = extra.iter().map(|(_, f)| *f).max().unwrap_or(0);
    let max_freq = (vocab.max_frequency().max(extra_max) as f32)
        .ln_1p()
        .max(1.0);
    let typed_first = typed_lower.chars().next();
    let mut candidates = Vec::new();

    let mut merged: HashMap<&str, u32> = HashMap::new();
    for (w, f) in vocab
        .candidates_for_len(char_len, effective_max_dist)
        .chain(extra.iter())
    {
        merged
            .entry(w.as_str())
            .and_modify(|cur| *cur = (*cur).max(*f))
            .or_insert(*f);
    }

    for (word, freq) in merged {
        if word == typed_lower {
            continue;
        }
        let Some(dist) = damerau_levenshtein_bounded(typed_lower, word, effective_max_dist) else {
            continue;
        };

        // Base score from edit distance
        let base = match dist {
            1 => 0.78,
            2 => 0.56,
            _ => continue,
        };

        // Frequency factor (0.0 ..= 0.14) using log scaling so marginal frequency
        // differences never dominate edit quality.
        let freq_norm = ((freq as f32).ln_1p() / max_freq).clamp(0.0, 1.0);
        let freq_bonus = 0.14 * freq_norm;

        // First-letter preservation bonus (typos rarely hit the first character)
        // A swap of the first two letters (`fofice`, `ersult`) is as common as any other swap.
        let first_two_swapped = {
            let mut t = typed_lower.chars();
            let mut w = word.chars();
            let (t0, t1, w0, w1) = (t.next(), t.next(), w.next(), w.next());
            t0.is_some() && t0 == w1 && t1 == w0 && t.eq(w)
        };
        let first_bonus = if word.chars().next() == typed_first {
            0.03
        } else if first_two_swapped {
            0.0
        } else {
            -0.05
        };

        let (edit_bonus, edit_label) = if dist == 1 {
            single_edit_bonus(typed_lower, word)
        } else {
            (0.0, "two-edit fuzzy match")
        };
        if swaps_only && edit_label != "adjacent character transposition" {
            continue;
        }

        let score = (base + freq_bonus + first_bonus + edit_bonus).clamp(0.0, 0.99);
        candidates.push(Candidate {
            replacement: word.to_string(),
            score,
            edit_distance: dist,
            source: MatchSource::FuzzyDictionary,
            rule_id: None,
            rationale: format!("{} (distance={}, freq={})", edit_label, dist, freq),
            frequency: freq,
        });
    }

    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.edit_distance.cmp(&b.edit_distance))
            .then_with(|| a.replacement.cmp(&b.replacement))
    });
    candidates.truncate(limit);
    candidates
}
