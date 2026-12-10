//! Fuzzy spell-correction against words that exist ONLY in a mounted language pack
//! (the large-vocabulary path), including the safety properties: valid pack words are never
//! touched and ambiguous typos are never auto-corrected.

use std::sync::Arc;

use ac_core::{CorrectionEngine, DecisionKind, WordContext};
use ac_dictpack::{write_pack, CompressionCodec, MultiPackManager, PackMetadata};

fn engine_with_pack(words: &[(&str, u32)]) -> (tempfile::TempDir, CorrectionEngine) {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("en-US.acpack");
    let vocab: Vec<(String, u32)> = words.iter().map(|(w, f)| ((*w).to_string(), *f)).collect();
    let meta = PackMetadata {
        language_code: "en-US".into(),
        display_name: "Test".into(),
        pack_version: "2.0.0".into(),
        license: "MIT".into(),
        sources: vec![],
        total_vocab_words: vocab.len(),
        total_rules: 0,
        total_bigrams: 0,
        total_homograph_guards: 0,
    };
    write_pack(&path, &meta, CompressionCodec::Zlib, &vocab, &[], &[], &[]).expect("write");
    let mgr = Arc::new(MultiPackManager::new());
    mgr.mount(&path, 256 * 1024).expect("mount");
    (dir, CorrectionEngine::default().with_external_packs(mgr))
}

#[test]
fn typo_of_a_pack_only_word_is_corrected() {
    let (_d, eng) = engine_with_pack(&[("photosynthesis", 5000), ("chlorophyll", 3000)]);
    let d = eng.evaluate_word("photosynthsis", &WordContext::default());
    assert_eq!(d.kind, DecisionKind::AutoCorrect, "{d:?}");
    assert_eq!(d.replacement.as_deref(), Some("photosynthesis"));
}

#[test]
fn without_the_pack_the_same_typo_is_left_alone() {
    let eng = CorrectionEngine::default();
    let d = eng.evaluate_word("photosynthsis", &WordContext::default());
    assert_ne!(d.kind, DecisionKind::AutoCorrect, "{d:?}");
}

#[test]
fn valid_pack_words_are_never_modified() {
    let (_d, eng) = engine_with_pack(&[("photosynthesis", 5000), ("photosynthesise", 4000)]);
    for w in ["photosynthesis", "photosynthesise"] {
        let d = eng.evaluate_word(w, &WordContext::default());
        assert_ne!(d.kind, DecisionKind::AutoCorrect, "{w}: {d:?}");
        assert!(d.replacement.is_none(), "{w}: {d:?}");
    }
}

#[test]
fn ambiguous_typo_between_two_equally_likely_pack_words_is_not_autocorrected() {
    let (_d, eng) = engine_with_pack(&[("zorbax", 1000), ("zorbex", 1000)]);
    let d = eng.evaluate_word("zorbix", &WordContext::default());
    assert_ne!(d.kind, DecisionKind::AutoCorrect, "{d:?}");
}

#[test]
fn typo_changing_the_first_letter_finds_no_pack_candidate_and_is_left_alone() {
    // The first-letter hint keeps cold loads small; the safe consequence is "no correction".
    let (_d, eng) = engine_with_pack(&[("photosynthesis", 5000)]);
    let d = eng.evaluate_word("qhotosynthesis", &WordContext::default());
    assert_ne!(d.kind, DecisionKind::AutoCorrect, "{d:?}");
}
