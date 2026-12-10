//! Core platform-agnostic `CorrectionEngine`.
//!
//! Pure, deterministic, thread-safe (via immutable `&self` evaluation), and
//! completely decoupled from Windows hooks, focus, clipboard, or GUI state.

use std::sync::Arc;

use crate::builtin_data::build_default_dictionary;
use crate::case_preserve::{apply_case_and_style, normalize_apostrophe, strip_outer_punctuation};
use crate::conflict::{detect_conflicts, ConflictReport};
use crate::dictionary::{CorrectionRule, LayeredDictionary};
use crate::extensions::ExternalDictProvider;
use crate::fuzzy::find_fuzzy_candidates_with_packs;
use crate::improvements::evaluate_improvements;
use crate::protected::{classify_protected, is_likely_proper_noun};
use crate::types::{
    Candidate, CorrectionDecision, EnginePolicy, IgnoreReason, LabAnalysis, LabTokenSpan,
    MatchSource, WordContext,
};

/// The platform-agnostic autocorrection engine.
#[derive(Debug, Clone)]
pub struct CorrectionEngine {
    pub dictionary: LayeredDictionary,
    pub policy: EnginePolicy,
    pub external_packs: Option<Arc<dyn ExternalDictProvider>>,
}

impl Default for CorrectionEngine {
    fn default() -> Self {
        Self::new(build_default_dictionary(), EnginePolicy::default())
    }
}

impl CorrectionEngine {
    pub fn new(dictionary: LayeredDictionary, policy: EnginePolicy) -> Self {
        Self {
            dictionary,
            policy,
            external_packs: None,
        }
    }

    pub fn with_external_packs(mut self, packs: Arc<dyn ExternalDictProvider>) -> Self {
        self.external_packs = Some(packs);
        self
    }

    /// Evaluates a single word token and returns a fully explainable `CorrectionDecision`.
    ///
    /// Evaluation pipeline (strictly preserving false-positive prevention):
    /// 1. User exception check (blocks all corrections).
    /// 2. Protected token check (URLs, emails, paths, numbers, acronyms, code identifiers).
    /// 3. Explicit rules in precedence order: App-Specific -> User -> Built-In.
    /// 4. Optional language improvements (double-cap, unambiguous contractions, diacritics, repeats, safe affixes).
    /// 5. Valid word check (user-accepted words & built-in vocabulary -> untouched).
    /// 6. Mid-sentence proper noun guard (unknown Title Case word mid-sentence -> untouched).
    /// 7. Conservative fuzzy dictionary matching with 3-tier confidence & ambiguity margin.
    pub fn evaluate_word(&self, raw_token: &str, ctx: &WordContext) -> CorrectionDecision {
        use unicode_normalization::{is_nfc_quick, IsNormalized, UnicodeNormalization};
        // Unicode NFC: a token typed with combining marks (e.g. `cafe` + U+0301) must
        // match NFC dictionary entries (`café`). Only the *lookup form* is normalized;
        // `original` always stays the raw typed text so that actuation deletes exactly
        // the characters the user typed.
        if is_nfc_quick(raw_token.chars()) == IsNormalized::Yes {
            return self.evaluate_word_normalized(raw_token, ctx);
        }
        let nfc: String = raw_token.nfc().collect();
        let mut decision = self.evaluate_word_normalized(&nfc, ctx);
        decision.original = raw_token.to_string();
        decision
    }

    fn evaluate_word_normalized(&self, raw_token: &str, ctx: &WordContext) -> CorrectionDecision {
        let (lead, token, trail) = strip_outer_punctuation(raw_token);
        if token.is_empty() {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::EmptyOrTooShort,
                "Token contains no word characters.",
            );
        }

        let norm = normalize_apostrophe(token);
        let lower = norm.to_lowercase();

        // 1. User exceptions always win
        if self.dictionary.is_exception(&lower) {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::UserException,
                format!("'{}' is listed in user exceptions.", token),
            );
        }

        // 1b. Explicit case-sensitive App/User rules may override protected tokens (as documented in protected.rs)
        if let Some(app_exe) = ctx.app_exe.as_deref() {
            if let Some(rule) = self.dictionary.lookup_app_rule(app_exe, token) {
                if rule.case_mode == crate::types::CaseMode::CaseSensitive {
                    return self.decision_from_rule(
                        raw_token,
                        lead,
                        token,
                        trail,
                        rule,
                        MatchSource::AppSpecificRule,
                    );
                }
            }
        }
        if let Some(rule) = self.dictionary.lookup_user_rule(token) {
            if rule.case_mode == crate::types::CaseMode::CaseSensitive {
                return self.decision_from_rule(
                    raw_token,
                    lead,
                    token,
                    trail,
                    rule,
                    MatchSource::UserRule,
                );
            }
        }

        // 2. Protected tokens (URLs, emails, paths, numbers, code identifiers, acronyms)
        if let Some(reason) = classify_protected(token, ctx) {
            return CorrectionDecision::no_change(
                raw_token,
                reason.clone(),
                format!("Skipped protected token ({:?}).", reason),
            );
        }

        // 3. Explicit rules: App-Specific -> User -> User-Accepted -> Homograph Guard -> Built-In -> External Packs
        if let Some(app_exe) = ctx.app_exe.as_deref() {
            if let Some(rule) = self.dictionary.lookup_app_rule(app_exe, token) {
                return self.decision_from_rule(
                    raw_token,
                    lead,
                    token,
                    trail,
                    rule,
                    MatchSource::AppSpecificRule,
                );
            }
        }
        if let Some(rule) = self.dictionary.lookup_user_rule(token) {
            return self.decision_from_rule(
                raw_token,
                lead,
                token,
                trail,
                rule,
                MatchSource::UserRule,
            );
        }
        // User-accepted words block built-in rules and fuzzy matching (so user can override built-in rules by adding the word)
        if self.dictionary.is_user_accepted(&lower) {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::UserAcceptedWord,
                format!("'{}' is in your accepted user vocabulary.", token),
            );
        }
        // Cross-lingual homograph guards in mounted language packs block built-in/pack/fuzzy rewrites
        if let Some(packs) = &self.external_packs {
            if packs.is_homograph_guarded(&lower) {
                return CorrectionDecision::no_change(
                    raw_token,
                    IgnoreReason::ValidDictionaryWord,
                    format!(
                        "'{}' is protected by a cross-lingual homograph guard.",
                        token
                    ),
                );
            }
        }
        if let Some(rule) = self.dictionary.lookup_built_in_rule(token) {
            return self.decision_from_rule(
                raw_token,
                lead,
                token,
                trail,
                rule,
                MatchSource::BuiltInRule,
            );
        }
        if let Some(packs) = &self.external_packs {
            // Community (Wikipedia-derived) rules are generic data; they must never rewrite a word that
            // another mounted pack (for example Hinglish) lists as a valid spelling.
            if let Some(rule) = packs.lookup_rule(&lower).filter(|r| {
                self.rule_allowed(r)
                    && !(is_community_category(r.category.as_deref())
                        && (self.dictionary.is_valid_word(&lower) || packs.is_valid_word(&lower)))
            }) {
                return self.decision_from_rule(
                    raw_token,
                    lead,
                    token,
                    trail,
                    &rule,
                    MatchSource::BuiltInRule,
                );
            }
        }

        // 4. Optional language improvements (double-cap, contractions, diacritics, repeats, safe affixes)
        if let Some(mut decision) =
            evaluate_improvements(token, &lower, &self.dictionary, &self.policy.improvements)
        {
            if let Some(rep) = decision.replacement.take() {
                let full_rep = format!("{}{}{}", lead, rep, trail);
                decision.original = raw_token.to_string();
                decision.replacement = Some(full_rep);
            }
            return decision;
        }

        // 5. Valid dictionary word (built-in OR mounted language pack) -> NEVER modify without an explicit rule
        if self.dictionary.is_valid_word(&lower)
            || self
                .external_packs
                .as_ref()
                .is_some_and(|p| p.is_valid_word(&lower))
        {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::ValidDictionaryWord,
                format!("'{}' is a valid dictionary word.", token),
            );
        }

        // 6. Unknown proper noun mid-sentence -> leave untouched
        if is_likely_proper_noun(token, ctx) {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::ProtectedProperNoun,
                format!("'{}' appears to be a mid-sentence proper noun.", token),
            );
        }

        // 7. Fuzzy dictionary spellchecking (3-tier confidence + ambiguity margin)
        if !self.policy.enable_fuzzy_matching {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::FeatureDisabled,
                "Fuzzy matching is disabled by policy.",
            );
        }

        let candidates = find_fuzzy_candidates_with_packs(
            &lower,
            &self.dictionary.built_in_vocab,
            self.external_packs.as_deref(),
            &self.policy,
            5,
        );
        let Some(top) = candidates.first() else {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::NoCandidateFound,
                "No sufficiently close dictionary candidate found.",
            );
        };

        let formatted_candidates: Vec<Candidate> = candidates
            .iter()
            .map(|c| {
                let mut cloned = c.clone();
                let cased = apply_case_and_style(
                    token,
                    &c.replacement,
                    crate::types::CaseMode::CasePreserving,
                );
                cloned.replacement = format!("{}{}{}", lead, cased, trail);
                cloned
            })
            .collect();

        let top_score = top.score;
        let second_score = candidates.get(1).map(|c| c.score).unwrap_or(0.0);
        let margin = top_score - second_score;
        let is_ambiguous = candidates.len() >= 2 && margin < self.policy.ambiguity_margin;

        // Tier 1: High confidence AND unambiguous
        if top_score >= self.policy.high_confidence_threshold && !is_ambiguous {
            let replacement = formatted_candidates[0].replacement.clone();
            return CorrectionDecision::auto_correct(
                raw_token,
                replacement,
                top_score,
                MatchSource::FuzzyDictionary,
                None,
                format!(
                    "High-confidence fuzzy match ({:.2}, margin {:.2}): {}.",
                    top_score, margin, top.rationale
                ),
                formatted_candidates,
            );
        }

        // Tier 2: Moderate confidence (or high score but ambiguous) -> suggest ONLY if suggestions enabled
        if top_score >= self.policy.moderate_confidence_threshold {
            if self.policy.suggestions_enabled {
                let reason_text = if is_ambiguous {
                    format!(
                        "Ambiguous candidates (top {:.2} vs second {:.2}); suggesting instead of auto-correcting.",
                        top_score, second_score
                    )
                } else {
                    format!(
                        "Moderate-confidence fuzzy match ({:.2}); suggesting instead of auto-correcting.",
                        top_score
                    )
                };
                return CorrectionDecision::suggest(
                    raw_token,
                    top_score,
                    MatchSource::FuzzyDictionary,
                    reason_text,
                    formatted_candidates,
                );
            } else {
                let ignore = if is_ambiguous {
                    IgnoreReason::AmbiguousCandidates
                } else {
                    IgnoreReason::LowConfidence
                };
                return CorrectionDecision {
                    original: raw_token.to_string(),
                    replacement: None,
                    kind: crate::types::DecisionKind::NoChange,
                    confidence: crate::types::ConfidenceTier::Moderate,
                    confidence_score: top_score,
                    source: Some(MatchSource::FuzzyDictionary),
                    rule_id: None,
                    ignore_reason: Some(ignore),
                    explanation: format!(
                        "Left untouched (score {:.2}, ambiguous={}); suggestions are disabled.",
                        top_score, is_ambiguous
                    ),
                    candidates: formatted_candidates,
                };
            }
        }

        // Tier 3: Low confidence -> untouched
        CorrectionDecision::no_change(
            raw_token,
            IgnoreReason::LowConfidence,
            format!(
                "Top candidate score ({:.2}) is below moderate threshold.",
                top_score
            ),
        )
    }

    /// Category gating: informal expansions and uncertain community rules only fire when the policy allows them.
    fn rule_allowed(&self, rule: &crate::dictionary::CorrectionRule) -> bool {
        match rule.category.as_deref() {
            Some("informal_expansion") => self.policy.allow_informal_expansion,
            Some("community_uncertain") => self.policy.allow_uncertain_community_rules,
            _ => true,
        }
    }

    fn decision_from_rule(
        &self,
        raw_token: &str,
        lead: &str,
        token: &str,
        trail: &str,
        rule: &CorrectionRule,
        source: MatchSource,
    ) -> CorrectionDecision {
        let formatted_core = apply_case_and_style(token, &rule.replacement, rule.case_mode);
        let full_replacement = format!("{}{}{}", lead, formatted_core, trail);

        if full_replacement == raw_token {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::ValidDictionaryWord,
                format!("Matched rule '{}' produced identical text.", rule.id),
            );
        }

        let cand = Candidate {
            replacement: full_replacement.clone(),
            score: 1.0,
            edit_distance: 1,
            source,
            rule_id: Some(rule.id.clone()),
            rationale: format!(
                "explicit rule '{}' ({} -> {})",
                rule.id, rule.source, rule.replacement
            ),
        };

        CorrectionDecision::auto_correct(
            raw_token,
            full_replacement,
            1.0,
            source,
            Some(rule.id.clone()),
            format!("Applied explicit rule '{}'.", rule.id),
            vec![cand],
        )
    }

    /// Runs conflict detection across all active rules (app + user + built-in).
    pub fn check_conflicts(&self) -> ConflictReport {
        let mut all_rules = Vec::with_capacity(
            self.dictionary.app_rules.len()
                + self.dictionary.user_rules.len()
                + self.dictionary.built_in_rules.len(),
        );
        all_rules.extend(self.dictionary.app_rules.iter().cloned());
        all_rules.extend(self.dictionary.user_rules.iter().cloned());
        all_rules.extend(self.dictionary.built_in_rules.iter().cloned());
        detect_conflicts(&all_rules, Some(&self.dictionary.built_in_vocab))
    }

    /// Evaluates an entire multi-word text snippet for the **Correction Laboratory**
    /// (GUI and CLI), returning span-annotated decisions and the resulting corrected text.
    pub fn analyze_text(&self, text: &str, app_exe: Option<&str>) -> LabAnalysis {
        let mut corrected = String::with_capacity(text.len());
        let mut spans = Vec::new();
        let mut at_sentence_start = true;
        let mut prev_word: Option<String> = None;

        let mut idx = 0;
        let bytes = text.as_bytes();
        while idx < bytes.len() {
            // Copy whitespace verbatim (optionally collapsing double spaces if enabled)
            let ws_start = idx;
            while idx < bytes.len() {
                let ch = text[idx..].chars().next().unwrap_or(' ');
                if ch.is_whitespace() {
                    idx += ch.len_utf8();
                } else {
                    break;
                }
            }
            if idx > ws_start {
                let ws = &text[ws_start..idx];
                if self.policy.improvements.double_spaces && ws == "  " {
                    corrected.push(' ');
                } else {
                    corrected.push_str(ws);
                }
                if ws.contains('\n') {
                    at_sentence_start = true;
                }
                continue;
            }

            // Read non-whitespace token
            let tok_start = idx;
            while idx < bytes.len() {
                let ch = text[idx..].chars().next().unwrap_or(' ');
                if ch.is_whitespace() {
                    break;
                }
                idx += ch.len_utf8();
            }
            let raw_tok = &text[tok_start..idx];
            let delimiter = text[idx..].chars().next();

            let ctx = WordContext {
                at_sentence_start,
                previous_word: prev_word.clone(),
                app_exe: app_exe.map(|s| s.to_string()),
                delimiter,
            };

            let decision = self.evaluate_word(raw_tok, &ctx);
            let emitted = match decision.kind {
                crate::types::DecisionKind::AutoCorrect => {
                    decision.replacement.as_deref().unwrap_or(raw_tok)
                }
                _ => raw_tok,
            };
            corrected.push_str(emitted);

            at_sentence_start =
                emitted.ends_with('.') || emitted.ends_with('!') || emitted.ends_with('?');
            prev_word = Some(emitted.to_string());

            spans.push(LabTokenSpan {
                byte_start: tok_start,
                byte_end: idx,
                decision,
            });
        }

        LabAnalysis {
            original_text: text.to_string(),
            corrected_text: corrected,
            token_decisions: spans,
        }
    }
}

fn is_community_category(category: Option<&str>) -> bool {
    matches!(
        category,
        Some("community_misspelling") | Some("community_uncertain")
    )
}
