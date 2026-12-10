//! `ac-core`: Platform-agnostic autocorrection engine for WinAutoCorrect.
//!
//! Strictly separated from OS hooks, window focus, clipboard, and GUI code.

pub mod builtin_data;
pub mod case_preserve;
pub mod conflict;
pub mod dictionary;
pub mod engine;
pub mod extensions;
pub mod fuzzy;
pub mod i18n;
pub mod improvements;
pub mod protected;
pub mod types;

pub use builtin_data::build_default_dictionary;
pub use conflict::{
    detect_conflicts, normalize_rule, ConflictKind, ConflictReport, ConflictSeverity, RuleConflict,
};
pub use dictionary::{CorrectionRule, LayeredDictionary, RuleLayer, VocabularyIndex};
pub use engine::CorrectionEngine;
pub use i18n::{UiCatalog, UiLanguagePack};
pub use types::{
    Aggressiveness, Candidate, CaseMode, CasePattern, ConfidenceTier, CorrectionDecision,
    DecisionKind, EnginePolicy, IgnoreReason, LabAnalysis, LabTokenSpan, LanguageImprovementFlags,
    MatchSource, WordContext,
};

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn nfd_input_matches_nfc_dictionary_and_keeps_raw_original() {
        let mut engine = CorrectionEngine::default();
        engine
            .dictionary
            .user_accepted_words
            .insert("café".to_string());
        let ctx = WordContext::default();
        let nfd = "cafe\u{301}";
        let d = engine.evaluate_word(nfd, &ctx);
        assert_ne!(
            d.kind,
            DecisionKind::AutoCorrect,
            "valid NFD word must not be rewritten"
        );
        assert_eq!(d.original, nfd, "original must be the raw typed text");

        // NFC and NFD forms of a known rule must behave identically (modulo original).
        let nfc_rule = engine.evaluate_word("teh", &ctx);
        assert_eq!(nfc_rule.replacement.as_deref(), Some("the"));

        // Pure-ASCII fast path is unchanged.
        let d2 = engine.evaluate_word("Teh", &ctx);
        assert_eq!(d2.replacement.as_deref(), Some("The"));
    }

    #[test]
    fn explicit_rule_preserves_case_and_punctuation() {
        let engine = CorrectionEngine::default();
        let ctx = WordContext::default();

        let d1 = engine.evaluate_word("teh", &ctx);
        assert_eq!(d1.kind, DecisionKind::AutoCorrect);
        assert_eq!(d1.replacement.as_deref(), Some("the"));

        let d2 = engine.evaluate_word("Teh", &ctx);
        assert_eq!(d2.replacement.as_deref(), Some("The"));

        let d3 = engine.evaluate_word("(recieve).", &ctx);
        assert_eq!(d3.kind, DecisionKind::AutoCorrect);
        assert_eq!(d3.replacement.as_deref(), Some("(receive)."));
    }

    #[test]
    fn valid_words_and_ign_exceptions_are_untouched() {
        let engine = CorrectionEngine::default();
        let ctx = WordContext::default();

        for valid in [
            "sign",
            "align",
            "benign",
            "design",
            "assign",
            "resign",
            "foreign",
            "definitely",
            "defiantly",
            "receive",
            "windows",
            "hello",
            "world",
        ] {
            let d = engine.evaluate_word(valid, &ctx);
            assert_eq!(
                d.kind,
                DecisionKind::NoChange,
                "Valid word '{}' was modified!",
                valid
            );
        }
    }

    #[test]
    fn safe_affix_ign_to_ing_works_for_non_exceptions() {
        let engine = CorrectionEngine::default();
        let ctx = WordContext::default();

        let d = engine.evaluate_word("runnign", &ctx);
        assert_eq!(d.kind, DecisionKind::AutoCorrect);
        assert_eq!(d.replacement.as_deref(), Some("running"));
    }

    #[test]
    fn protected_tokens_never_modified() {
        let engine = CorrectionEngine::default();
        let ctx = WordContext::default();

        for protected in [
            "https://example.com/teh",
            "user@example.com",
            r"C:\Users\teh\file.txt",
            "v1.2.3",
            "0xDEADBEEF",
            "my_snake_var",
            "camelCaseVar",
            "TypeAssist",
            "HTTP",
            "APIs",
            "@mention",
            "#hashtag",
        ] {
            let d = engine.evaluate_word(protected, &ctx);
            assert_eq!(
                d.kind,
                DecisionKind::NoChange,
                "Protected token '{}' was modified!",
                protected
            );
        }
    }

    #[test]
    fn double_capitalization_and_contractions() {
        let engine = CorrectionEngine::default();
        let ctx = WordContext::default();

        let d1 = engine.evaluate_word("THis", &ctx);
        assert_eq!(d1.kind, DecisionKind::AutoCorrect);
        assert_eq!(d1.replacement.as_deref(), Some("This"));

        let d2 = engine.evaluate_word("dont", &ctx);
        assert_eq!(d2.kind, DecisionKind::AutoCorrect);
        assert_eq!(d2.replacement.as_deref(), Some("don't"));

        // Typographic apostrophe preservation
        let d3 = engine.evaluate_word("Dont", &ctx);
        assert_eq!(d3.replacement.as_deref(), Some("Don't"));

        // Ambiguous words like `well`, `were`, `hell`, `id` must NOT become contractions
        for amb in ["well", "were", "hell", "id"] {
            let d = engine.evaluate_word(amb, &ctx);
            assert_eq!(
                d.kind,
                DecisionKind::NoChange,
                "'{}' should remain untouched",
                amb
            );
        }
    }

    #[test]
    fn conflict_detector_catches_contradictions_and_cycles() {
        let rules = vec![
            CorrectionRule::new("r1", "teh", "the"),
            CorrectionRule::new("r2", "teh", "ten"),
            CorrectionRule::new("c1", "foo", "bar"),
            CorrectionRule::new("c2", "bar", "foo"),
        ];
        let report = detect_conflicts(&rules, None);
        assert!(report.has_errors());
        assert!(report
            .conflicts
            .iter()
            .any(|c| c.kind == ConflictKind::ContradictoryMapping));
        assert!(report
            .conflicts
            .iter()
            .any(|c| c.kind == ConflictKind::CircularMapping));
    }

    #[test]
    fn builtin_rules_have_zero_errors() {
        let engine = CorrectionEngine::default();
        let report = engine.check_conflicts();
        assert_eq!(
            report.error_count(),
            0,
            "Built-in rules must have zero errors: {:?}",
            report.conflicts
        );
    }

    #[test]
    fn correction_laboratory_preserves_whitespace_and_explains() {
        let engine = CorrectionEngine::default();
        let res = engine.analyze_text(
            "THis is teh recieve test for https://example.com/teh.",
            None,
        );
        assert_eq!(
            res.corrected_text,
            "This is the receive test for https://example.com/teh."
        );
        assert_eq!(res.token_decisions.len(), 7);
    }

    #[test]
    fn regression_touche_diacritic_and_explicit_output_conflict_and_vocab_freq() {
        let mut engine = CorrectionEngine::default();
        engine.policy.improvements.common_diacritics = true;
        let d = engine.evaluate_word("touche", &WordContext::default());
        assert_eq!(d.kind, DecisionKind::AutoCorrect);
        assert_eq!(d.replacement.as_deref(), Some("touché"));

        // ExplicitOutput casing rule (`iphone` -> `iPhone`) must NOT be flagged as SelfMapping
        let mut r = CorrectionRule::new("brand:iphone", "iphone", "iPhone");
        r.case_mode = CaseMode::ExplicitOutput;
        let report = detect_conflicts(&[r], None);
        assert!(
            !report
                .conflicts
                .iter()
                .any(|c| c.kind == ConflictKind::SelfMapping),
            "ExplicitOutput casing rule must not trigger SelfMapping"
        );

        // VocabularyIndex::insert updates frequency in by_len bucket too
        let mut vi = VocabularyIndex::new();
        vi.insert("example", 10);
        vi.insert("example", 999);
        let bucket_freq = vi
            .candidates_for_len(7, 0)
            .find(|(w, _)| w == "example")
            .map(|(_, f)| *f);
        assert_eq!(bucket_freq, Some(999));
    }

    #[test]
    fn regression_valid_english_words_not_in_builtin_rules() {
        let engine = CorrectionEngine::default();
        let ctx = WordContext::default();
        for word in ["therefor", "calender", "publically", "wether"] {
            let d = engine.evaluate_word(word, &ctx);
            assert_ne!(
                d.source,
                Some(MatchSource::BuiltInRule),
                "Valid word '{}' must not be rewritten by a built-in rule",
                word
            );
        }
    }

    proptest! {
        #[test]
        fn prop_engine_never_panics_on_arbitrary_unicode(s in "\\PC{0,80}") {
            let engine = CorrectionEngine::default();
            let ctx = WordContext::default();
            let _ = engine.evaluate_word(&s, &ctx);
        }

        #[test]
        fn prop_user_exception_always_blocks_autocorrect(word in "[a-zA-Z]{2,16}") {
            let mut engine = CorrectionEngine::default();
            engine.dictionary.add_exception(word.clone());
            let d = engine.evaluate_word(&word, &WordContext::default());
            prop_assert_eq!(d.kind, DecisionKind::NoChange);
            prop_assert_eq!(d.ignore_reason, Some(IgnoreReason::UserException));
        }
    }
}
