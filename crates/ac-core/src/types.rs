//! Core types for the platform-agnostic autocorrection engine.
//!
//! All decisions emitted by `ac-core` are pure, immutable, and explainable.
//! The engine never interacts with OS hooks, focus, or clipboard state.

use serde::{Deserialize, Serialize};

/// 3-tier confidence classification enforced by the correction policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceTier {
    /// Ambiguous or weak candidate — must be left untouched.
    Low,
    /// Plausible candidate — suggest only when opt-in suggestions are enabled.
    Moderate,
    /// Unambiguous, high-precision match — eligible for silent automatic replacement.
    High,
}

/// High-level action emitted by the correction engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionKind {
    /// Silently replace the typed token with `replacement`.
    AutoCorrect,
    /// Do not auto-replace; surface `candidates` only if suggestions are enabled.
    Suggest,
    /// Leave the user's text completely untouched.
    NoChange,
}

/// Origin of a proposed correction or suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchSource {
    AppSpecificRule,
    UserRule,
    BuiltInRule,
    LanguageImprovement,
    PrefixSuffixRule,
    FuzzyDictionary,
}

/// Why a token was deliberately left untouched.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IgnoreReason {
    EmptyOrTooShort,
    TooLong,
    ValidDictionaryWord,
    UserAcceptedWord,
    UserException,
    ProtectedUrl,
    ProtectedEmail,
    ProtectedFilePath,
    ProtectedNumberOrVersion,
    ProtectedAcronym,
    ProtectedCodeIdentifier,
    ProtectedProperNoun,
    ProtectedMentionOrTag,
    AmbiguousCandidates,
    LowConfidence,
    NoCandidateFound,
    FeatureDisabled,
}

/// Detected capitalization pattern of an input token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CasePattern {
    Lower,
    Title,
    Upper,
    DoubleCap,
    Mixed,
}

/// How an explicit rule applies case matching and replacement formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum CaseMode {
    /// Match case-insensitively and preserve the user's typed casing.
    #[default]
    CasePreserving,
    /// Match case-insensitively and emit the replacement's exact casing.
    ExplicitOutput,
    /// Match exact casing only and emit the replacement's exact casing.
    CaseSensitive,
}

/// A single ranked correction candidate with explainability metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub replacement: String,
    pub score: f32,
    pub edit_distance: usize,
    pub source: MatchSource,
    pub rule_id: Option<String>,
    pub rationale: String,
    /// Corpus frequency of the replacement word (fuzzy candidates only; 0 = not applicable).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub frequency: u32,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

/// Transient, minimal local context passed to the engine (never persisted).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordContext {
    /// Whether this token begins a sentence (start of input or after `.`/`!`/`?`).
    pub at_sentence_start: bool,
    /// Optional immediately preceding word (transient only, never logged).
    pub previous_word: Option<String>,
    /// Optional active executable name (lowercase, e.g. `notepad.exe`) for app-specific rules.
    pub app_exe: Option<String>,
    /// Delimiter character that terminated the word (e.g. `' '`, `'.'`, `','`, `'\n'`).
    pub delimiter: Option<char>,
}

/// Full explainable output of evaluating a single token.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorrectionDecision {
    pub original: String,
    pub replacement: Option<String>,
    pub kind: DecisionKind,
    pub confidence: ConfidenceTier,
    pub confidence_score: f32,
    pub source: Option<MatchSource>,
    pub rule_id: Option<String>,
    pub ignore_reason: Option<IgnoreReason>,
    pub explanation: String,
    pub candidates: Vec<Candidate>,
}

impl CorrectionDecision {
    pub fn no_change(
        original: impl Into<String>,
        reason: IgnoreReason,
        explanation: impl Into<String>,
    ) -> Self {
        Self {
            original: original.into(),
            replacement: None,
            kind: DecisionKind::NoChange,
            confidence: ConfidenceTier::Low,
            confidence_score: 0.0,
            source: None,
            rule_id: None,
            ignore_reason: Some(reason),
            explanation: explanation.into(),
            candidates: Vec::new(),
        }
    }

    pub fn auto_correct(
        original: impl Into<String>,
        replacement: impl Into<String>,
        score: f32,
        source: MatchSource,
        rule_id: Option<String>,
        explanation: impl Into<String>,
        candidates: Vec<Candidate>,
    ) -> Self {
        Self {
            original: original.into(),
            replacement: Some(replacement.into()),
            kind: DecisionKind::AutoCorrect,
            confidence: ConfidenceTier::High,
            confidence_score: score,
            source: Some(source),
            rule_id,
            ignore_reason: None,
            explanation: explanation.into(),
            candidates,
        }
    }

    pub fn suggest(
        original: impl Into<String>,
        score: f32,
        source: MatchSource,
        explanation: impl Into<String>,
        candidates: Vec<Candidate>,
    ) -> Self {
        let top = candidates.first().map(|c| c.replacement.clone());
        Self {
            original: original.into(),
            replacement: top,
            kind: DecisionKind::Suggest,
            confidence: ConfidenceTier::Moderate,
            confidence_score: score,
            source: Some(source),
            rule_id: candidates.first().and_then(|c| c.rule_id.clone()),
            ignore_reason: None,
            explanation: explanation.into(),
            candidates,
        }
    }
}

/// Configurable thresholds and feature toggles for `CorrectionEngine`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnginePolicy {
    /// Minimum score (0.0..=1.0) required for automatic silent replacement.
    pub high_confidence_threshold: f32,
    /// Minimum score (0.0..=1.0) required to emit a suggestion when suggestions are enabled.
    pub moderate_confidence_threshold: f32,
    /// Minimum score margin between top-1 and top-2 fuzzy candidates to avoid ambiguity.
    pub ambiguity_margin: f32,
    /// Whether fuzzy dictionary spellchecking is enabled in addition to explicit rules.
    pub enable_fuzzy_matching: bool,
    /// Maximum Damerau-Levenshtein distance considered for fuzzy matching (1 or 2).
    pub max_fuzzy_distance: usize,
    /// Minimum word length for fuzzy matching (prevents false positives on short words).
    pub min_fuzzy_word_len: usize,
    /// Whether opt-in suggestions are enabled (OFF by default per spec).
    pub suggestions_enabled: bool,
    /// Independently toggleable optional language improvements.
    pub improvements: LanguageImprovementFlags,
    /// Preset that produced the thresholds above (informational; thresholds remain authoritative).
    #[serde(default)]
    pub aggressiveness: Aggressiveness,
    /// Allow rules tagged `informal_expansion` (e.g. `thx` -> `thanks`). Off unless Aggressive.
    #[serde(default)]
    pub allow_informal_expansion: bool,
    /// Allow rules tagged `community_uncertain` (build-time expansions of community regex typo lists that need
    /// more context than a lone word, e.g. short typos or prefix/suffix-derived forms). Off unless Aggressive.
    #[serde(default)]
    pub allow_uncertain_community_rules: bool,
    /// Two close candidates are NOT ambiguous when the best one is at least this many times
    /// more common (same or fewer edits), e.g. `bronw` -> `brown` (8M) over `brow` (165k).
    /// 0 disables the check.
    #[serde(default = "default_dominance_ratio")]
    pub frequency_dominance_ratio: f32,
    /// A spelling found only in the large romanised-Hindi lists is corrected when a word one
    /// typing slip away is at least this many times more common (`ovre` -> `over`,
    /// `upr` -> `upar`). 0 disables it, so every such spelling stays protected.
    #[serde(default = "default_weak_override_ratio")]
    pub weak_word_override_ratio: f32,
}

fn default_dominance_ratio() -> f32 {
    20.0
}

fn default_weak_override_ratio() -> f32 {
    50.0
}

/// User-facing correction aggressiveness. Conservative favours never touching text;
/// Aggressive corrects more (and leaves more room for mistakes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aggressiveness {
    Conservative,
    #[default]
    Balanced,
    Aggressive,
}

impl Aggressiveness {
    pub const ALL: [Aggressiveness; 3] = [Self::Conservative, Self::Balanced, Self::Aggressive];

    pub fn label(self) -> &'static str {
        match self {
            Self::Conservative => "conservative",
            Self::Balanced => "balanced",
            Self::Aggressive => "aggressive",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "conservative" | "safe" | "low" => Some(Self::Conservative),
            "balanced" | "default" | "normal" | "medium" => Some(Self::Balanced),
            "aggressive" | "high" => Some(Self::Aggressive),
            _ => None,
        }
    }

    /// Overwrites the fuzzy/rule thresholds with this preset (other settings are untouched).
    pub fn apply_to(self, p: &mut EnginePolicy) {
        p.aggressiveness = self;
        match self {
            Self::Conservative => {
                p.high_confidence_threshold = 0.92;
                p.ambiguity_margin = 0.20;
                p.max_fuzzy_distance = 1;
                p.min_fuzzy_word_len = 5;
                p.allow_informal_expansion = false;
                p.allow_uncertain_community_rules = false;
                p.frequency_dominance_ratio = 100.0;
                p.weak_word_override_ratio = 200.0;
            }
            Self::Balanced => {
                p.high_confidence_threshold = 0.86;
                p.ambiguity_margin = 0.14;
                p.max_fuzzy_distance = 2;
                p.min_fuzzy_word_len = 4;
                p.allow_informal_expansion = false;
                p.allow_uncertain_community_rules = false;
                p.frequency_dominance_ratio = default_dominance_ratio();
                p.weak_word_override_ratio = default_weak_override_ratio();
            }
            Self::Aggressive => {
                p.high_confidence_threshold = 0.80;
                p.ambiguity_margin = 0.04;
                p.max_fuzzy_distance = 2;
                p.min_fuzzy_word_len = 4;
                p.allow_informal_expansion = true;
                p.allow_uncertain_community_rules = true;
                p.frequency_dominance_ratio = 10.0;
                p.weak_word_override_ratio = 20.0;
            }
        }
    }
}

impl Default for EnginePolicy {
    fn default() -> Self {
        Self {
            high_confidence_threshold: 0.86,
            moderate_confidence_threshold: 0.65,
            ambiguity_margin: 0.14,
            enable_fuzzy_matching: true,
            max_fuzzy_distance: 2,
            min_fuzzy_word_len: 4,
            suggestions_enabled: false,
            improvements: LanguageImprovementFlags::default(),
            aggressiveness: Aggressiveness::Balanced,
            allow_informal_expansion: false,
            allow_uncertain_community_rules: false,
            frequency_dominance_ratio: default_dominance_ratio(),
            weak_word_override_ratio: default_weak_override_ratio(),
        }
    }
}

/// Independently toggleable optional language improvements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageImprovementFlags {
    /// Fix accidental double capitalization like `THis` -> `This`.
    pub double_capitalization: bool,
    /// Insert missing apostrophes in unambiguous contractions like `dont` -> `don't`.
    pub missing_contraction_apostrophes: bool,
    /// Restore common diacritics (conservative, off by default to avoid surprises).
    pub common_diacritics: bool,
    /// Collapse accidental 3+ repeated letters when the collapsed form is a valid word.
    pub repeated_characters: bool,
    /// Collapse accidental double spaces between words.
    pub double_spaces: bool,
    /// Apply safe prefix/suffix typo rules with explicit exception lists (e.g. `-ign` -> `-ing`).
    pub safe_affix_rules: bool,
    /// Write out Hinglish words typed without their vowels (`upr` -> `upar`, `nhi` -> `nahi`)
    /// when the full spelling is far more common.
    #[serde(default = "default_true")]
    pub hinglish_shorthand: bool,
}

fn default_true() -> bool {
    true
}

impl Default for LanguageImprovementFlags {
    fn default() -> Self {
        Self {
            double_capitalization: true,
            missing_contraction_apostrophes: true,
            common_diacritics: false,
            repeated_characters: true,
            double_spaces: false,
            safe_affix_rules: true,
            hinglish_shorthand: true,
        }
    }
}

/// Laboratory result for analyzing a full text snippet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabAnalysis {
    pub original_text: String,
    pub corrected_text: String,
    pub token_decisions: Vec<LabTokenSpan>,
}

/// Span-annotated decision for the Correction Laboratory UI and CLI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabTokenSpan {
    pub byte_start: usize,
    pub byte_end: usize,
    pub decision: CorrectionDecision,
}
