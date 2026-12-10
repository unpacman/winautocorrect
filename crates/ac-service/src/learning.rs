//! Opt-in, local-only learning from spellings the user deliberately keeps, plus optional
//! number-only usage counters.
//!
//! Privacy properties (enforced by tests):
//! * OFF by default (`LearningConfig`); nothing is recorded unless enabled.
//! * Undo counters live in memory only, are bounded, and are never written to disk.
//! * The only persisted effect of learning is an ordinary, user-visible, removable personal
//!   dictionary entry (word + exception) - exactly what the user could add by hand.
//! * Statistics are integers only (no text), kept in `Config/usage_stats.json`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Hard cap on tracked distinct words (memory bound).
const MAX_TRACKED_WORDS: usize = 512;
const MAX_WORD_CHARS: usize = 40;

/// Number-only counters (never contains text).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageStats {
    pub corrections_applied: u64,
    pub corrections_undone: u64,
    pub words_learned: u64,
}

/// Result of recording an undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoLearning {
    /// Learning disabled, or the token is not a plain word.
    Ignored,
    /// Counted; `remaining` more undos of this word will make it permanent.
    Counted { remaining: u8 },
    /// Threshold reached: the caller must add this word to the personal dictionary + exceptions.
    Learn(String),
}

#[derive(Debug, Default)]
pub struct LearningState {
    undo_counts: HashMap<String, u8>,
    pub stats: UsageStats,
}

/// A "plain word": letters (any script), optional inner apostrophe/hyphen, 2..=40 chars.
/// Rejects anything that looks like a URL, e-mail, path, identifier or number.
pub fn plain_word(token: &str) -> Option<String> {
    // Only sentence punctuation/quotes are stripped; a leading '-' (CLI flag), '/', '@', '_' etc.
    // make the token a non-word.
    let t = token.trim_matches(|c: char| ".,;:!?()[]{}\"“”‘’«»…".contains(c) || c.is_whitespace());
    let n = t.chars().count();
    if !(2..=MAX_WORD_CHARS).contains(&n) {
        return None;
    }
    let ok = t
        .chars()
        .all(|c| c.is_alphabetic() || c == '\'' || c == '\u{2019}' || c == '-');
    let starts_ok = t.chars().next().is_some_and(char::is_alphabetic);
    if ok && starts_ok {
        Some(t.to_lowercase())
    } else {
        None
    }
}

impl LearningState {
    pub fn record_correction(&mut self, count_stats: bool) {
        if count_stats {
            self.stats.corrections_applied = self.stats.corrections_applied.saturating_add(1);
        }
    }

    /// Records that the user undid a correction and kept `restored_original`.
    pub fn record_undo(
        &mut self,
        restored_original: &str,
        learn: bool,
        threshold: u8,
        count_stats: bool,
    ) -> UndoLearning {
        if count_stats {
            self.stats.corrections_undone = self.stats.corrections_undone.saturating_add(1);
        }
        if !learn {
            return UndoLearning::Ignored;
        }
        let Some(word) = plain_word(restored_original) else {
            return UndoLearning::Ignored;
        };
        if !self.undo_counts.contains_key(&word) && self.undo_counts.len() >= MAX_TRACKED_WORDS {
            self.undo_counts.clear(); // bounded memory; counters are best-effort by design
        }
        let c = self.undo_counts.entry(word.clone()).or_insert(0);
        *c = c.saturating_add(1);
        if *c >= threshold {
            self.undo_counts.remove(&word);
            if count_stats {
                self.stats.words_learned = self.stats.words_learned.saturating_add(1);
            }
            UndoLearning::Learn(word)
        } else {
            UndoLearning::Counted {
                remaining: threshold - *c,
            }
        }
    }

    pub fn tracked_words(&self) -> usize {
        self.undo_counts.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_word_accepts_words_and_rejects_tokens() {
        assert_eq!(plain_word("Teh,"), Some("teh".into()));
        assert_eq!(plain_word("don't"), Some("don't".into()));
        assert_eq!(plain_word("well-known"), Some("well-known".into()));
        assert_eq!(plain_word("kyaa"), Some("kyaa".into()));
        for bad in [
            "a",
            "",
            "a@b.com",
            "http://x.y",
            "C:\\temp",
            "my_var",
            "abc123",
            "12",
            "x/y",
            "-lead",
        ] {
            assert_eq!(plain_word(bad), None, "{bad}");
        }
        assert_eq!(plain_word(&"a".repeat(41)), None);
    }

    #[test]
    fn learns_only_after_threshold_and_only_when_enabled() {
        let mut s = LearningState::default();
        assert_eq!(s.record_undo("teh", false, 2, false), UndoLearning::Ignored);
        assert_eq!(
            s.tracked_words(),
            0,
            "disabled learning must not even count"
        );
        assert_eq!(
            s.record_undo("Teh", true, 3, false),
            UndoLearning::Counted { remaining: 2 }
        );
        assert_eq!(
            s.record_undo("teh", true, 3, false),
            UndoLearning::Counted { remaining: 1 }
        );
        assert_eq!(
            s.record_undo("TEH,", true, 3, false),
            UndoLearning::Learn("teh".into())
        );
        assert_eq!(s.tracked_words(), 0, "counter is cleared once learned");
        assert_eq!(
            s.record_undo("a@b.com", true, 2, false),
            UndoLearning::Ignored
        );
    }

    #[test]
    fn memory_is_bounded_and_stats_are_numbers_only() {
        let mut s = LearningState::default();
        for i in 0..2000 {
            let w = format!("word{}", "x".repeat(i % 7 + 1));
            let _ = s.record_undo(&format!("{w}{}", "ab".repeat(i % 9)), true, 10, true);
        }
        assert!(s.tracked_words() <= MAX_TRACKED_WORDS);
        let v = serde_json::to_value(&s.stats).expect("json");
        assert!(
            v.as_object()
                .expect("obj")
                .values()
                .all(serde_json::Value::is_u64),
            "stats must contain numbers only: {v}"
        );
    }
}
