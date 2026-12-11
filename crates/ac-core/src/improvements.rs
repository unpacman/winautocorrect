//! Independently toggleable optional language improvements.
//!
//! Each improvement is conservative and preserves valid words and explicit
//! exception lists (e.g. `-ign` -> `-ing` excludes `sign`, `align`, `benign`,
//! `design`, `assign`, `resign`, `malign`, `reign`, `foreign`, `sovereign`, etc.).

use crate::case_preserve::{apply_case_and_style, detect_case_pattern, to_title_case};
use crate::dictionary::LayeredDictionary;
use crate::types::{
    Candidate, CaseMode, CasePattern, CorrectionDecision, LanguageImprovementFlags, MatchSource,
};

/// Unambiguous English contractions (excludes ambiguous forms like `well`, `were`, `hell`, `shed`, `wed`, `cant`? Note: `cant` is rare slang/jargon, while `dont`, `wont`, `doesnt`, `didnt`, `isnt`, `arent`, `wasnt`, `werent`, `hasnt`, `havent`, `hadnt`, `wouldnt`, `couldnt`, `shouldnt`, `youre`, `theyre`, `ive`, `youve`, `weve`, `theyve`, `hes`, `shes`, `thats`, `whats`, `whos`, `lets` -> note `lets` and `hes` can be ambiguous; we ONLY include truly unambiguous forms!).
const UNAMBIGUOUS_CONTRACTIONS: &[(&str, &str)] = &[
    ("dont", "don't"),
    ("doesnt", "doesn't"),
    ("didnt", "didn't"),
    ("isnt", "isn't"),
    ("arent", "aren't"),
    ("wasnt", "wasn't"),
    ("werent", "weren't"),
    ("hasnt", "hasn't"),
    ("havent", "haven't"),
    ("hadnt", "hadn't"),
    ("wouldnt", "wouldn't"),
    ("couldnt", "couldn't"),
    ("shouldnt", "shouldn't"),
    ("mustnt", "mustn't"),
    ("youre", "you're"),
    ("theyre", "they're"),
    ("youve", "you've"),
    ("weve", "we've"),
    ("theyve", "they've"),
    ("wouldve", "would've"),
    ("couldve", "could've"),
    ("shouldve", "should've"),
    ("thats", "that's"),
    ("theres", "there's"),
    ("heres", "here's"),
    ("whats", "what's"),
    ("wheres", "where's"),
    ("whos", "who's"),
    ("im", "I'm"),
    ("ive", "I've"),
    ("id", "I'd"),
    ("cant", "can't"),
    ("wont", "won't"),
];

/// Conservative common diacritics (disabled by default; opt-in toggle).
const COMMON_DIACRITICS: &[(&str, &str)] = &[
    ("cafe", "café"),
    ("cafes", "cafés"),
    ("naive", "naïve"),
    ("fiance", "fiancé"),
    ("fiancee", "fiancée"),
    ("cliche", "cliché"),
    ("facade", "façade"),
    ("entree", "entrée"),
    ("jalapeno", "jalapeño"),
    ("pinata", "piñata"),
    ("souffle", "soufflé"),
    ("protege", "protégé"),
    ("touche", "touché"),
    ("vis-a-vis", "vis-à-vis"),
    ("deja", "déjà"),
    ("uber", "über"),
];

/// Explicit exceptions to the `-ign` -> `-ing` suffix typo rule
/// (drawn directly from the Endolith AutoCorrect lesson in the specification).
const IGN_TO_ING_EXCEPTIONS: &[&str] = &[
    "sign",
    "align",
    "benign",
    "design",
    "assign",
    "resign",
    "malign",
    "reign",
    "foreign",
    "sovereign",
    "campaign",
    "arraign",
    "consign",
    "ensign",
    "cosign",
    "countersign",
    "redesign",
    "reassign",
    "realign",
    "misalign",
    "deign",
    "feign",
    "indign",
    "condign",
];

/// Evaluates enabled optional language improvements in priority order.
pub fn evaluate_improvements(
    original: &str,
    lower: &str,
    dict: &LayeredDictionary,
    flags: &LanguageImprovementFlags,
) -> Option<CorrectionDecision> {
    // 1. Double-capitalization fix (`THis` -> `This`, `HEllo` -> `Hello`)
    // Only triggers when the lowercased word is a known valid word!
    if flags.double_capitalization
        && detect_case_pattern(original) == CasePattern::DoubleCap
        && dict.is_valid_word(lower)
    {
        let fixed = to_title_case(lower);
        if fixed != original {
            let cand = Candidate {
                replacement: fixed.clone(),
                score: 0.96,
                edit_distance: 1,
                source: MatchSource::LanguageImprovement,
                rule_id: Some("imp:double_cap".to_string()),
                rationale: "accidental double capitalization on valid word".to_string(),
                frequency: 0,
            };
            return Some(CorrectionDecision::auto_correct(
                original,
                fixed,
                0.96,
                MatchSource::LanguageImprovement,
                Some("imp:double_cap".to_string()),
                "Fixed accidental double capitalization on a known word.",
                vec![cand],
            ));
        }
    }

    // 2. Missing apostrophes in unambiguous contractions
    if flags.missing_contraction_apostrophes {
        // Avoid rewriting lowercase `id` (identifier/Freudian id) or `im` if user wants;
        // actually `id` can be ambiguous in technical text ("user id") — skip `id`!
        if lower != "id" {
            for &(src, target) in UNAMBIGUOUS_CONTRACTIONS {
                if lower == src {
                    let mode = if target.starts_with('I') {
                        CaseMode::ExplicitOutput
                    } else {
                        CaseMode::CasePreserving
                    };
                    let formatted = apply_case_and_style(original, target, mode);
                    let cand = Candidate {
                        replacement: formatted.clone(),
                        score: 0.95,
                        edit_distance: 1,
                        source: MatchSource::LanguageImprovement,
                        rule_id: Some(format!("imp:contraction:{}", src)),
                        rationale: "unambiguous missing contraction apostrophe".to_string(),
                        frequency: 0,
                    };
                    return Some(CorrectionDecision::auto_correct(
                        original,
                        formatted,
                        0.95,
                        MatchSource::LanguageImprovement,
                        Some(format!("imp:contraction:{}", src)),
                        "Restored missing apostrophe in unambiguous English contraction.",
                        vec![cand],
                    ));
                }
            }
        }
    }

    // 3. Common diacritics (opt-in)
    if flags.common_diacritics {
        for &(src, target) in COMMON_DIACRITICS {
            if lower == src && src != target {
                let formatted = apply_case_and_style(original, target, CaseMode::CasePreserving);
                let cand = Candidate {
                    replacement: formatted.clone(),
                    score: 0.92,
                    edit_distance: 1,
                    source: MatchSource::LanguageImprovement,
                    rule_id: Some(format!("imp:diacritic:{}", src)),
                    rationale: "common diacritic restoration (opt-in)".to_string(),
                    frequency: 0,
                };
                return Some(CorrectionDecision::auto_correct(
                    original,
                    formatted,
                    0.92,
                    MatchSource::LanguageImprovement,
                    Some(format!("imp:diacritic:{}", src)),
                    "Applied opt-in diacritic restoration.",
                    vec![cand],
                ));
            }
        }
    }

    // 4. Repeated characters (`hellooo` -> `hello`, `reallly` -> `really`)
    if flags.repeated_characters && !dict.is_valid_word(lower) {
        if let Some(collapsed) = collapse_excessive_repeats(lower, dict) {
            let formatted = apply_case_and_style(original, &collapsed, CaseMode::CasePreserving);
            let cand = Candidate {
                replacement: formatted.clone(),
                score: 0.91,
                edit_distance: original
                    .chars()
                    .count()
                    .saturating_sub(collapsed.chars().count()),
                source: MatchSource::LanguageImprovement,
                rule_id: Some("imp:repeated_chars".to_string()),
                rationale: "collapsed 3+ repeated characters to valid word".to_string(),
                frequency: 0,
            };
            return Some(CorrectionDecision::auto_correct(
                original,
                formatted,
                0.91,
                MatchSource::LanguageImprovement,
                Some("imp:repeated_chars".to_string()),
                "Collapsed accidental repeated characters to a valid dictionary word.",
                vec![cand],
            ));
        }
    }

    // 5. Safe prefix/suffix rules with explicit exception lists
    if flags.safe_affix_rules && !dict.is_valid_word(lower) {
        if let Some((fixed, rule_id, desc)) = apply_safe_affix_rule(lower, dict) {
            let formatted = apply_case_and_style(original, &fixed, CaseMode::CasePreserving);
            let cand = Candidate {
                replacement: formatted.clone(),
                score: 0.93,
                edit_distance: 1,
                source: MatchSource::PrefixSuffixRule,
                rule_id: Some(rule_id.to_string()),
                rationale: desc.to_string(),
                frequency: 0,
            };
            return Some(CorrectionDecision::auto_correct(
                original,
                formatted,
                0.93,
                MatchSource::PrefixSuffixRule,
                Some(rule_id.to_string()),
                desc,
                vec![cand],
            ));
        }
    }

    None
}

/// Collapses runs of 3+ identical characters down to 2 or 1 and checks if the
/// resulting candidate is a valid dictionary word.
fn collapse_excessive_repeats(lower: &str, dict: &LayeredDictionary) -> Option<String> {
    let chars: Vec<char> = lower.chars().collect();
    if chars.len() < 4 {
        return None;
    }

    let mut has_triple = false;
    let mut run_len = 1usize;
    for i in 1..chars.len() {
        if chars[i] == chars[i - 1] {
            run_len += 1;
            if run_len >= 3 {
                has_triple = true;
                break;
            }
        } else {
            run_len = 1;
        }
    }
    if !has_triple {
        return None;
    }

    // Try capping runs at 2 first (e.g. `reallly` -> `really`, `bookkk` -> `book` via 1)
    let cap2 = collapse_runs(&chars, 2);
    if dict.is_valid_word(&cap2) {
        return Some(cap2);
    }

    // Try capping only the 3+ runs at 1 while preserving legitimate doubles (e.g. `hellooo` -> `hello`)
    let cap_triple_to_1 = collapse_triples_to_one(&chars);
    if dict.is_valid_word(&cap_triple_to_1) {
        return Some(cap_triple_to_1);
    }

    let cap1 = collapse_runs(&chars, 1);
    if dict.is_valid_word(&cap1) {
        return Some(cap1);
    }

    None
}

fn collapse_runs(chars: &[char], max_run: usize) -> String {
    let mut out = String::with_capacity(chars.len());
    let mut prev: Option<char> = None;
    let mut count = 0usize;
    for &c in chars {
        if prev == Some(c) {
            count += 1;
        } else {
            prev = Some(c);
            count = 1;
        }
        if count <= max_run {
            out.push(c);
        }
    }
    out
}

fn collapse_triples_to_one(chars: &[char]) -> String {
    let mut out = String::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let mut j = i + 1;
        while j < chars.len() && chars[j] == chars[i] {
            j += 1;
        }
        let len = j - i;
        if len >= 3 {
            out.push(chars[i]);
        } else {
            for _ in 0..len {
                out.push(chars[i]);
            }
        }
        i = j;
    }
    out
}

/// Applies safe suffix/prefix rules ONLY when the target word exists in the
/// dictionary and the source is not in the explicit exception list.
fn apply_safe_affix_rule(
    lower: &str,
    dict: &LayeredDictionary,
) -> Option<(String, &'static str, &'static str)> {
    // Suffix: `-ign` -> `-ing` (with explicit exception list)
    if lower.chars().count() >= 5
        && lower.ends_with("ign")
        && !IGN_TO_ING_EXCEPTIONS.contains(&lower)
    {
        let candidate = format!("{}ing", &lower[..lower.len() - 3]);
        if dict.is_valid_word(&candidate) {
            return Some((
                candidate,
                "affix:suffix_ign_to_ing",
                "Corrected common '-ign' transposition suffix to '-ing'.",
            ));
        }
    }

    // Suffix: `-toin` -> `-tion` (e.g. `informaotin`/`informatoin` -> `information`)
    if lower.chars().count() >= 6 && lower.ends_with("toin") {
        let candidate = format!("{}tion", &lower[..lower.len() - 4]);
        if dict.is_valid_word(&candidate) {
            return Some((
                candidate,
                "affix:suffix_toin_to_tion",
                "Corrected common '-toin' transposition suffix to '-tion'.",
            ));
        }
    }

    // Suffix: `-mnet` -> `-ment` (e.g. `developmnet` -> `development`)
    if lower.chars().count() >= 6 && lower.ends_with("mnet") {
        let candidate = format!("{}ment", &lower[..lower.len() - 4]);
        if dict.is_valid_word(&candidate) {
            return Some((
                candidate,
                "affix:suffix_mnet_to_ment",
                "Corrected common '-mnet' transposition suffix to '-ment'.",
            ));
        }
    }

    None
}
