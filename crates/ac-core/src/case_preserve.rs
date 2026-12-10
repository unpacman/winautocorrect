//! Case and punctuation preservation utilities.
//!
//! Ensures lowercase, Title Case, ALL-CAPS, double-cap recovery, and
//! straight (`'`) vs typographic (`\u{2019}`) apostrophes are faithfully preserved.

use crate::types::{CaseMode, CasePattern};

/// Detects the capitalization pattern of an input word.
pub fn detect_case_pattern(word: &str) -> CasePattern {
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() {
        return CasePattern::Lower;
    }

    if letters.iter().all(|c| c.is_lowercase()) {
        return CasePattern::Lower;
    }

    if letters.iter().all(|c| c.is_uppercase()) {
        return if letters.len() == 1 {
            CasePattern::Title
        } else {
            CasePattern::Upper
        };
    }

    // Check Title Case: first uppercase, all remaining lowercase
    if letters[0].is_uppercase() && letters[1..].iter().all(|c| c.is_lowercase()) {
        return CasePattern::Title;
    }

    // Check accidental double-capitalization: first two uppercase, remaining (>=1) lowercase (e.g. `THis`)
    if letters.len() >= 3
        && letters[0].is_uppercase()
        && letters[1].is_uppercase()
        && letters[2..].iter().all(|c| c.is_lowercase())
    {
        return CasePattern::DoubleCap;
    }

    CasePattern::Mixed
}

/// Applies the detected casing and apostrophe style of `original` onto `replacement`.
pub fn apply_case_and_style(original: &str, replacement: &str, mode: CaseMode) -> String {
    let styled_case = match mode {
        CaseMode::ExplicitOutput | CaseMode::CaseSensitive => replacement.to_string(),
        CaseMode::CasePreserving => match detect_case_pattern(original) {
            CasePattern::Lower => replacement.to_string(),
            CasePattern::Title | CasePattern::DoubleCap => to_title_case(replacement),
            CasePattern::Upper => replacement.to_uppercase(),
            CasePattern::Mixed => replacement.to_string(),
        },
    };

    // Preserve typographic apostrophe if the user typed one in the original token.
    if original.contains('\u{2019}') && styled_case.contains('\'') {
        styled_case.replace('\'', "\u{2019}")
    } else {
        styled_case
    }
}

/// Converts the first alphabetic character to uppercase while preserving the rest
/// (keeping intentional internal capitalization if present, or lowercasing standard words).
pub fn to_title_case(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut capitalized = false;
    for ch in word.chars() {
        if !capitalized && ch.is_alphabetic() {
            for upper in ch.to_uppercase() {
                out.push(upper);
            }
            capitalized = true;
        } else {
            out.push(ch);
        }
    }
    out
}

/// Normalizes typographic apostrophes (`\u{2019}`) to straight ASCII apostrophes (`'`)
/// for internal lookup only (never mutating user output style).
pub fn normalize_apostrophe(word: &str) -> String {
    if word.contains('\u{2019}') {
        word.replace('\u{2019}', "'")
    } else {
        word.to_string()
    }
}

/// Splits surrounding leading/trailing punctuation from a raw whitespace-delimited token
/// while keeping internal apostrophes and hyphens intact.
/// Returns `(leading_punct, core_word, trailing_punct)`.
pub fn strip_outer_punctuation(raw: &str) -> (&str, &str, &str) {
    let start = raw
        .char_indices()
        .find(|(_, c)| !is_outer_punctuation(*c))
        .map(|(i, _)| i)
        .unwrap_or(raw.len());

    if start == raw.len() {
        return (raw, "", "");
    }

    let end = raw
        .char_indices()
        .rev()
        .find(|(_, c)| !is_outer_punctuation(*c))
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(start);

    (&raw[..start], &raw[start..end], &raw[end..])
}

fn is_outer_punctuation(c: char) -> bool {
    matches!(
        c,
        '"' | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | ','
            | '.'
            | '!'
            | '?'
            | ';'
            | ':'
            | '\u{201C}'
            | '\u{201D}'
            | '\u{2018}'
            | '\u{00AB}'
            | '\u{00BB}'
            | '\u{2026}'
    )
}
