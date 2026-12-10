//! Pure, platform-agnostic keystroke classification used by the Windows keyboard hook.
//!
//! The hook gathers raw facts (virtual-key code, modifier state, the result of
//! `ToUnicodeEx`) and this module decides which [`KeyEventKind`] to emit. Keeping it free
//! of Win32 types makes the safety-critical rules unit-testable on any host.
//!
//! Safety rule: whenever the text a key will produce cannot be tracked exactly, emit
//! `Untrackable` (abandon the word) or `NavigationOrReset` (forget the word) — never guess.

use crate::traits::KeyEventKind;

pub const VK_BACK: u32 = 0x08;
pub const VK_TAB: u32 = 0x09;
pub const VK_RETURN: u32 = 0x0D;
pub const VK_SPACE: u32 = 0x20;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_PROCESSKEY: u32 = 0xE5;
pub const VK_PACKET: u32 = 0xE7;

/// Result of translating a key press with `ToUnicodeEx` (without altering dead-key state).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Translation {
    /// Exactly one UTF-16 code point (BMP scalar).
    Char(char),
    /// A dead key (accent that combines with the next key).
    Dead,
    /// Several UTF-16 units (ligature, surrogate pair, etc.).
    Multi,
    /// The key produces no text.
    NoText,
}

/// Modifier and provenance facts captured by the hook for one key-down.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyFacts {
    pub vk: u32,
    pub ctrl: bool,
    pub alt: bool,
    pub win: bool,
    /// Injected by software other than this app (our own injections are filtered earlier).
    pub foreign_injected: bool,
}

impl KeyFacts {
    /// Ctrl+Alt together is AltGr on many layouts and still types characters.
    fn is_altgr(&self) -> bool {
        self.ctrl && self.alt
    }

    fn is_shortcut(&self) -> bool {
        self.win || (self.ctrl && !self.alt) || (self.alt && !self.ctrl)
    }
}

/// True for keys that only change modifier/lock state and never need an event.
pub fn is_modifier_or_lock(vk: u32) -> bool {
    matches!(
        vk,
        0x10 | 0x11 | 0x12 // Shift, Ctrl, Alt
            | 0x14 // CapsLock
            | 0x5B | 0x5C // Win
            | 0x90 | 0x91 // NumLock, ScrollLock
            | 0xA0..=0xA5 // L/R Shift, Ctrl, Alt
    )
}

fn is_navigation_vk(vk: u32) -> bool {
    matches!(
        vk,
        VK_ESCAPE
            | 0x13 // Pause
            | 0x21..=0x2F // PgUp..Help (arrows, Home/End, PrtSc, Insert, Delete)
            | 0x5D // Apps
            | 0x70..=0x87 // F1..F24
            | 0xA6..=0xB7 // browser / media / launch keys
    )
}

/// Characters that end a word and trigger evaluation. Characters that commonly occur INSIDE
/// URLs, e-mails, paths and identifiers (`/ \ @ _ # = & % + ~ * $ ^ | < > \``) and
/// apostrophes/hyphens are deliberately NOT delimiters so the engine sees the whole token
/// and can classify it as protected.
pub fn is_delimiter_char(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '.' | ','
                | ';'
                | ':'
                | '!'
                | '?'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '"'
                | '«'
                | '»'
                | '“'
                | '”'
                | '„'
                | '…'
                | '।'
                | '॥'
        )
}

/// Classifies one key-down. `translate` is only invoked for keys that can produce text
/// (so the hook skips the `ToUnicodeEx` call for navigation/shortcut keys).
/// Returns `None` for pure modifier/lock keys, which are ignored entirely.
pub fn classify_key(
    facts: KeyFacts,
    translate: impl FnOnce() -> Translation,
) -> Option<KeyEventKind> {
    if is_modifier_or_lock(facts.vk) {
        return None;
    }
    if facts.foreign_injected || facts.vk == VK_PACKET || facts.vk == VK_PROCESSKEY {
        // Other software / an IME is producing text we cannot track.
        return Some(KeyEventKind::Untrackable);
    }
    if facts.is_shortcut() {
        // Ctrl+V, Ctrl+Backspace, Alt+Tab, Win+... change text or focus unpredictably.
        return Some(KeyEventKind::NavigationOrReset);
    }
    match facts.vk {
        VK_BACK => return Some(KeyEventKind::Backspace),
        VK_SPACE => return Some(KeyEventKind::Delimiter(' ')),
        VK_TAB => return Some(KeyEventKind::Delimiter('\t')),
        VK_RETURN => return Some(KeyEventKind::Delimiter('\n')),
        v if is_navigation_vk(v) => return Some(KeyEventKind::NavigationOrReset),
        _ => {}
    }
    let _ = facts.is_altgr(); // documented: AltGr combinations fall through to translation
    Some(match translate() {
        Translation::Char(c) if c.is_control() => KeyEventKind::NavigationOrReset,
        Translation::Char(c) if is_delimiter_char(c) => KeyEventKind::Delimiter(c),
        Translation::Char(c) => KeyEventKind::Char(c),
        Translation::Dead | Translation::Multi => KeyEventKind::Untrackable,
        Translation::NoText => KeyEventKind::NavigationOrReset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(vk: u32) -> KeyFacts {
        KeyFacts {
            vk,
            ..KeyFacts::default()
        }
    }

    fn never() -> Translation {
        panic!("translate must not be called for this key")
    }

    #[test]
    fn modifiers_and_locks_are_ignored() {
        for vk in [
            0x10, 0x11, 0x12, 0x14, 0x5B, 0x5C, 0x90, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5,
        ] {
            assert_eq!(classify_key(k(vk), never), None, "vk {vk:#x}");
        }
    }

    #[test]
    fn plain_text_keys_use_translation_and_classify_chars() {
        let t = |c| classify_key(k(0x41), move || Translation::Char(c));
        assert_eq!(t('a'), Some(KeyEventKind::Char('a')));
        assert_eq!(t('É'), Some(KeyEventKind::Char('É')));
        assert_eq!(t('क'), Some(KeyEventKind::Char('क')));
        assert_eq!(t('7'), Some(KeyEventKind::Char('7')));
        assert_eq!(t('\''), Some(KeyEventKind::Char('\'')));
        assert_eq!(t('-'), Some(KeyEventKind::Char('-')));
        // URL / path / identifier characters stay part of the token
        for c in ['/', '\\', '@', '_', '#', '=', '&', '%', '+', '~', '*', '$'] {
            assert_eq!(t(c), Some(KeyEventKind::Char(c)), "{c}");
        }
        // sentence / bracket punctuation ends the word
        for c in ['.', ',', ';', ':', '!', '?', '(', ')', '"', '।'] {
            assert_eq!(t(c), Some(KeyEventKind::Delimiter(c)), "{c}");
        }
    }

    #[test]
    fn whitespace_keys_are_delimiters_without_translation() {
        assert_eq!(
            classify_key(k(VK_SPACE), never),
            Some(KeyEventKind::Delimiter(' '))
        );
        assert_eq!(
            classify_key(k(VK_TAB), never),
            Some(KeyEventKind::Delimiter('\t'))
        );
        assert_eq!(
            classify_key(k(VK_RETURN), never),
            Some(KeyEventKind::Delimiter('\n'))
        );
        assert_eq!(
            classify_key(k(VK_BACK), never),
            Some(KeyEventKind::Backspace)
        );
    }

    #[test]
    fn shortcuts_reset_and_never_translate() {
        for f in [
            KeyFacts {
                vk: 0x56,
                ctrl: true,
                ..Default::default()
            }, // Ctrl+V
            KeyFacts {
                vk: VK_BACK,
                ctrl: true,
                ..Default::default()
            }, // Ctrl+Backspace
            KeyFacts {
                vk: 0x09,
                alt: true,
                ..Default::default()
            }, // Alt+Tab
            KeyFacts {
                vk: 0x45,
                win: true,
                ..Default::default()
            }, // Win+E
        ] {
            assert_eq!(
                classify_key(f, never),
                Some(KeyEventKind::NavigationOrReset),
                "{f:?}"
            );
        }
    }

    #[test]
    fn altgr_still_types_characters() {
        let f = KeyFacts {
            vk: 0x45,
            ctrl: true,
            alt: true,
            ..Default::default()
        };
        assert_eq!(
            classify_key(f, || Translation::Char('€')),
            Some(KeyEventKind::Char('€'))
        );
    }

    #[test]
    fn navigation_and_function_keys_reset() {
        for vk in [
            0x25, 0x26, 0x27, 0x28, 0x21, 0x22, 0x23, 0x24, 0x2D, 0x2E, VK_ESCAPE, 0x70, 0x7B,
            0x5D, 0xAF,
        ] {
            assert_eq!(
                classify_key(k(vk), never),
                Some(KeyEventKind::NavigationOrReset),
                "vk {vk:#x}"
            );
        }
    }

    #[test]
    fn dead_multi_ime_packet_and_foreign_input_are_untrackable() {
        assert_eq!(
            classify_key(k(0xDE), || Translation::Dead),
            Some(KeyEventKind::Untrackable)
        );
        assert_eq!(
            classify_key(k(0x41), || Translation::Multi),
            Some(KeyEventKind::Untrackable)
        );
        assert_eq!(
            classify_key(k(VK_PROCESSKEY), never),
            Some(KeyEventKind::Untrackable)
        );
        assert_eq!(
            classify_key(k(VK_PACKET), never),
            Some(KeyEventKind::Untrackable)
        );
        let foreign = KeyFacts {
            vk: 0x41,
            foreign_injected: true,
            ..Default::default()
        };
        assert_eq!(
            classify_key(foreign, never),
            Some(KeyEventKind::Untrackable)
        );
    }

    #[test]
    fn no_text_and_control_output_reset() {
        assert_eq!(
            classify_key(k(0x41), || Translation::NoText),
            Some(KeyEventKind::NavigationOrReset)
        );
        assert_eq!(
            classify_key(k(0x41), || Translation::Char('\u{1}')),
            Some(KeyEventKind::NavigationOrReset)
        );
    }
}
