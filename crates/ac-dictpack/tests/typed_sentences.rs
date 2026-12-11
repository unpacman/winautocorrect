//! Regression: sentences typed by the project owner on a real PC (2026-12-11), with every
//! shipped pack mounted as in a default install. Each case states what must come out.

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

fn out(eng: &CorrectionEngine, word: &str) -> String {
    let d = eng.evaluate_word(word, &WordContext::default());
    if d.kind == DecisionKind::AutoCorrect {
        d.replacement.unwrap_or_default()
    } else {
        word.to_string()
    }
}

#[test]
fn english_typos_are_fixed_even_with_hinglish_packs_on() {
    let eng = engine();
    for (typed, want) in [
        ("teh", "the"),
        ("bronw", "brown"),
        ("fxo", "fox"),
        ("jumpded", "jumped"),
        ("ovre", "over"),
        ("plese", "please"),
        ("tset", "test"),
        ("mraket", "market"),
        ("adress", "address"),
    ] {
        assert_eq!(out(&eng, typed), want, "typed {typed}");
    }
}

#[test]
fn hinglish_typos_and_shorthand_are_written_out() {
    let eng = engine();
    for (typed, want) in [
        ("abih", "abhi"),
        ("diwra", "diwar"),
        ("upr", "upar"),
        ("nhi", "nahi"),
        ("rhe", "rahe"),
        ("rha", "raha"),
        ("mjhe", "mujhe"),
    ] {
        assert_eq!(out(&eng, typed), want, "typed {typed}");
    }
}

#[test]
fn slips_of_tech_medical_and_community_list_words_are_fixed() {
    let eng = engine();
    for (typed, want) in [
        ("kubernetse", "kubernetes"),
        ("postgrse", "postgres"),
        ("githbu", "github"),
        ("diarrohea", "diarrhoea"),
        ("beeing", "being"),
        ("acused", "accused"),
    ] {
        assert_eq!(out(&eng, typed), want, "typed {typed}");
    }
}

#[test]
fn real_words_and_unclear_cases_are_left_alone() {
    let eng = engine();
    for w in [
        // Hinglish and English words, and cross-language homographs
        "kya", "haal", "hai", "mai", "thik", "hu", "tum", "kaha", "ho", "bus", "main", "hum", "log",
        "par", "mat", "see", "abhi", "upar", "nahi", "yaar", "bahut", "accha",
        // unclear: several likely meanings, so no guess
        "yarr", "bhot", "helo", // two-letter shorthand and abbreviations
        "kr", "tm", "hm", "mr", "dr", "pr",
    ] {
        assert_eq!(out(&eng, w), w, "{w} must stay as typed");
    }
}

#[test]
fn shorthand_can_be_switched_off() {
    let mut eng = engine();
    eng.policy.improvements.hinglish_shorthand = false;
    assert_eq!(out(&eng, "nhi"), "nhi");
    assert_eq!(
        out(&eng, "abih"),
        "abhi",
        "typo fixing does not depend on the shorthand switch"
    );
}
