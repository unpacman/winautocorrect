//! Protected token classifier.
//!
//! Upholds Invariant 1 (false-positive prevention over aggressiveness) by
//! identifying tokens that must never be silently rewritten by fuzzy matching
//! or general language heuristics: URLs, emails, file paths, numbers/versions,
//! acronyms, code identifiers, mentions/hashtags, and mid-sentence proper nouns.

use crate::types::{IgnoreReason, WordContext};

/// Checks if a token belongs to a protected category that should not be
/// auto-corrected (unless overridden by an explicit case-sensitive user rule).
pub fn classify_protected(token: &str, ctx: &WordContext) -> Option<IgnoreReason> {
    if token.is_empty() {
        return Some(IgnoreReason::EmptyOrTooShort);
    }

    // Strip zero-width/control characters from analysis check; if control chars
    // are embedded inside a token, treat conservatively as protected.
    if token.chars().any(|c| c.is_control() || is_zero_width(c)) {
        return Some(IgnoreReason::ProtectedCodeIdentifier);
    }

    let char_count = token.chars().count();
    if char_count < 2 {
        return Some(IgnoreReason::EmptyOrTooShort);
    }
    if char_count > 64 {
        return Some(IgnoreReason::TooLong);
    }

    // Mentions and hashtags (@user, #topic)
    if token.starts_with('@') || token.starts_with('#') {
        return Some(IgnoreReason::ProtectedMentionOrTag);
    }

    // URLs and schemes
    if is_url(token) {
        return Some(IgnoreReason::ProtectedUrl);
    }

    // Email addresses
    if is_email(token) {
        return Some(IgnoreReason::ProtectedEmail);
    }

    // Windows / Unix file paths
    if is_file_path(token) {
        return Some(IgnoreReason::ProtectedFilePath);
    }

    // Numbers, hex literals, versions (v1.2.3), currencies, percentages
    if is_number_or_version(token) {
        return Some(IgnoreReason::ProtectedNumberOrVersion);
    }

    // Code identifiers: snake_case, camelCase, PascalCase, ::paths, foo.bar, flags --foo
    if is_code_identifier(token) {
        return Some(IgnoreReason::ProtectedCodeIdentifier);
    }

    // ALL-CAPS acronyms (2..=8 uppercase ASCII/Unicode letters, e.g., API, HTTP, NASA, JSON)
    if is_acronym(token) {
        return Some(IgnoreReason::ProtectedAcronym);
    }

    // Unknown mid-sentence proper nouns are handled after checking valid dictionary
    // words & explicit rules, via `is_likely_proper_noun`.
    let _ = ctx;
    None
}

/// Returns `true` if the token looks like a mid-sentence proper noun (Title Case
/// not at the start of a sentence) and should be skipped by fuzzy spellchecking.
pub fn is_likely_proper_noun(token: &str, ctx: &WordContext) -> bool {
    if ctx.at_sentence_start {
        return false;
    }
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_uppercase() {
        return false;
    }
    let mut has_lower = false;
    for c in chars {
        if c.is_lowercase() {
            has_lower = true;
        } else if c.is_uppercase() {
            // Double-cap like `THis` is not a normal Title Case proper noun.
            return false;
        } else if c != '\'' && c != '\u{2019}' && c != '-' {
            return false;
        }
    }
    has_lower
}

fn is_zero_width(c: char) -> bool {
    matches!(
        c,
        '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}' | '\u{00AD}'
    )
}

fn is_url(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ftp://")
        || lower.starts_with("file://")
        || lower.starts_with("mailto:")
        || lower.starts_with("www.")
    {
        return true;
    }
    // Domain-like patterns: example.com, docs.rs/foo, localhost:8080
    if lower.starts_with("localhost:") {
        return true;
    }
    if let Some((host, tld)) = lower.rsplit_once('.') {
        if !host.is_empty()
            && !host.contains(' ')
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
            && matches!(
                tld.split('/').next().unwrap_or(""),
                "com"
                    | "org"
                    | "net"
                    | "io"
                    | "dev"
                    | "rs"
                    | "gov"
                    | "edu"
                    | "co"
                    | "uk"
                    | "ai"
                    | "app"
            )
        {
            return true;
        }
    }
    false
}

fn is_email(token: &str) -> bool {
    let Some((local, domain)) = token.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !token.contains(' ')
}

fn is_file_path(token: &str) -> bool {
    // Windows drive path (C:\..., D:/...) or UNC path (\\server\share)
    let bytes = token.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    if token.starts_with("\\\\") || token.starts_with("./") || token.starts_with("../") {
        return true;
    }
    if token.starts_with('/') && token.len() > 2 && token[1..].contains('/') {
        return true;
    }
    if token.contains('\\') && token.len() > 2 {
        return true;
    }
    // Common source/config/executable file extensions
    if let Some((stem, ext)) = token.rsplit_once('.') {
        if !stem.is_empty()
            && stem
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            && matches!(
                ext.to_ascii_lowercase().as_str(),
                "rs" | "toml"
                    | "json"
                    | "yaml"
                    | "yml"
                    | "exe"
                    | "dll"
                    | "ahk"
                    | "py"
                    | "js"
                    | "ts"
                    | "md"
                    | "txt"
                    | "csv"
                    | "zip"
                    | "pdf"
                    | "docx"
                    | "xlsx"
            )
        {
            return true;
        }
    }
    false
}

fn is_number_or_version(token: &str) -> bool {
    if token.chars().any(|c| c.is_ascii_digit()) {
        // Pure numeric, currency, percent, semver (v1.2.3), hex (0xFF), ordinals (1st, 2nd, 3rd, 4th)
        let lower = token.to_ascii_lowercase();
        if lower.starts_with("0x") || lower.starts_with("0b") || lower.starts_with("0o") {
            return true;
        }
        // Any token containing digits is protected from automatic spelling changes
        // (avoids mangling SKU codes, versions, passwords, IDs, dates, IPv4, etc.).
        return true;
    }
    false
}

fn is_code_identifier(token: &str) -> bool {
    if token.contains('_')
        || token.contains("::")
        || token.contains("->")
        || token.contains("=>")
        || token.starts_with("--")
        || token.contains('$')
        || token.contains('{')
        || token.contains('}')
        || token.contains('[')
        || token.contains(']')
        || token.contains('(')
        || token.contains(')')
        || token.contains('<')
        || token.contains('>')
        || token.contains('=')
    {
        return true;
    }

    // Dotted identifier like `std.io` or `foo.bar`
    if token.contains('.') && !token.ends_with('.') && !token.starts_with('.') {
        return true;
    }

    // camelCase or PascalCase with internal uppercase after a lowercase letter (e.g. `myVar`, `TypeAssist`, `iPhone`)
    let mut saw_lower = false;
    for (idx, c) in token.chars().enumerate() {
        if c.is_lowercase() {
            saw_lower = true;
        } else if c.is_uppercase() && idx > 0 && saw_lower {
            return true;
        }
    }

    false
}

fn is_acronym(token: &str) -> bool {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() < 2 || chars.len() > 8 {
        return false;
    }
    // Must be all uppercase letters (optionally trailing lowercase 's' for plural acronyms like APIs, URLs)
    let all_upper = chars.iter().all(|c| c.is_uppercase());
    if all_upper {
        return true;
    }
    if chars.len() >= 3
        && chars[chars.len() - 1] == 's'
        && chars[..chars.len() - 1].iter().all(|c| c.is_uppercase())
    {
        return true;
    }
    false
}
