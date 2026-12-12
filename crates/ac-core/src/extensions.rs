//! Clean V1.x extension seams.
//!
//! These traits define stable boundaries for deferred V1.x capabilities so they
//! can be plugged into `CorrectionEngine` and `AppService` without architectural rewrites:
//! - Local vocabulary learning (never active in password fields or excluded apps)
//! - Privacy-preserving correction history
//! - Optional multi-language packs & conservative language detection
//! - Smart punctuation (kept strictly separate from spelling correction)
//! - User configuration profiles (cannot override safety exclusions)

use crate::dictionary::{CorrectionRule, VocabularyIndex};
use crate::types::CorrectionDecision;

/// Read-through external dictionary pack provider (implemented by `ac-dictpack::MultiPackManager`).
/// Enables lazy, bounded-memory `.acpack` language packs to participate directly
/// in `CorrectionEngine::evaluate_word` without creating circular crate dependencies.
/// How a mounted-pack word should be treated by the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackValidity {
    /// In no mounted pack.
    NotFound,
    /// An English word, a cross-language homograph, or a word of any other language pack:
    /// never corrected without an explicit rule.
    Strong,
    /// A romanised-Hindi spelling. Protected, with two narrow exceptions: Hinglish shorthand
    /// (`nhi` -> `nahi`, any romanised spelling) and, for spellings found ONLY in the
    /// extended / ambiguous lists (`noisy`), a spelling seen almost never, or (ambiguous list only)
    /// a typing slip of a far more common English word (`ovre` -> `over`, `abih` -> `abhi`).
    Weak {
        /// Highest frequency the packs give this spelling.
        frequency: u32,
        /// Only in the extended / ambiguous lists, not in the curated core Hinglish list.
        noisy: bool,
        /// In the list of romanised spellings that collide with English words or typos
        /// (`hi-Latn-ambig`): only these may be replaced by an English word.
        english_collision: bool,
    },
}

pub trait ExternalDictProvider: Send + Sync + std::fmt::Debug {
    /// Returns `true` if `word_lower` is a valid word in any mounted language pack.
    fn is_valid_word(&self, word_lower: &str) -> bool;

    /// How strongly the mounted packs vouch for `word_lower` (see [`PackValidity`]). The default
    /// keeps the old behaviour: any pack word is a strong, never-corrected word.
    fn validity(&self, word_lower: &str) -> PackValidity {
        if self.is_valid_word(word_lower) {
            PackValidity::Strong
        } else {
            PackValidity::NotFound
        }
    }

    /// Returns `true` if `word_lower` is a cross-lingual homograph guard
    /// (e.g., valid in both English and Hinglish like `bus`, `main`, `hum`, `log`, `par`, `mat`).
    fn is_homograph_guarded(&self, word_lower: &str) -> bool;

    /// Looks up an explicit correction rule in mounted language packs.
    fn lookup_rule(&self, word_lower: &str) -> Option<CorrectionRule>;

    /// Vocabulary words (lowercase, with frequency) from mounted packs whose length is within
    /// `max_dist` of `typed_lower`, for fuzzy ranking against large packs. Implementations must
    /// bound the work and the result size. The default returns nothing (no pack fuzzy support).
    fn fuzzy_vocab_candidates(&self, _typed_lower: &str, _max_dist: usize) -> Vec<(String, u32)> {
        Vec::new()
    }

    /// Frequency of `word_lower` in the English packs, if it is an English word there.
    fn english_frequency(&self, _word_lower: &str) -> Option<u32> {
        None
    }

    /// How often `next_lower` follows `prev_lower` in the English packs' bigram lists, if the
    /// pair is listed there. Used only to choose between candidates the word alone leaves open.
    fn english_bigram_frequency(&self, _prev_lower: &str, _next_lower: &str) -> Option<u32> {
        None
    }

    /// Like [`Self::fuzzy_vocab_candidates`], but only words of the romanised-Hindi packs, for
    /// writing out Hinglish shorthand (`kr` -> `kar`) without guessing English words.
    fn romanised_vocab_candidates(
        &self,
        _typed_lower: &str,
        _max_dist: usize,
    ) -> Vec<(String, u32)> {
        Vec::new()
    }
}

/// V1.x seam: local-only user vocabulary learner.
pub trait VocabularyLearner: Send + Sync {
    /// Observes an unknown word typed in a non-excluded, non-password context.
    /// Returns `Some(word)` when the word reaches the acceptance threshold.
    fn observe_unknown_word(&self, word: &str, app_exe: Option<&str>) -> Option<String>;

    /// Resets any transient observation counts.
    fn clear(&self);
}

/// Default V1 no-op learner.
#[derive(Debug, Default)]
pub struct NoOpVocabularyLearner;

impl VocabularyLearner for NoOpVocabularyLearner {
    fn observe_unknown_word(&self, _word: &str, _app_exe: Option<&str>) -> Option<String> {
        None
    }

    fn clear(&self) {}
}

/// V1.x seam: optional privacy-preserving correction history & feedback loop.
pub trait CorrectionHistorySink: Send + Sync {
    fn record_applied(&self, decision: &CorrectionDecision, app_exe: Option<&str>);
    fn record_undone(&self, original: &str, replacement: &str, rule_id: Option<&str>);
}

/// Default V1 no-op history sink.
#[derive(Debug, Default)]
pub struct NoOpHistorySink;

impl CorrectionHistorySink for NoOpHistorySink {
    fn record_applied(&self, _decision: &CorrectionDecision, _app_exe: Option<&str>) {}
    fn record_undone(&self, _original: &str, _replacement: &str, _rule_id: Option<&str>) {}
}

/// V1.x seam: lazy-loaded language pack provider.
pub trait LanguagePackProvider: Send + Sync {
    fn language_code(&self) -> &str;
    fn load_vocabulary(&self) -> VocabularyIndex;
    fn load_rules(&self) -> Vec<CorrectionRule>;
}

/// V1.x seam: optional smart punctuation processor (separate from spelling).
pub trait SmartPunctuationProcessor: Send + Sync {
    fn transform_delimiter(&self, preceding: &str, delimiter: char) -> Option<String>;
}

/// Default V1 no-op smart punctuation processor.
#[derive(Debug, Default)]
pub struct NoOpSmartPunctuation;

impl SmartPunctuationProcessor for NoOpSmartPunctuation {
    fn transform_delimiter(&self, _preceding: &str, _delimiter: char) -> Option<String> {
        None
    }
}
