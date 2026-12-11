//! Parsing and validation of global keyboard shortcuts (`settings.json` -> `shortcuts`).
//!
//! Platform-agnostic: the Windows host turns a parsed [`Hotkey`] into a `RegisterHotKey`
//! call, and the Settings window / CLI / config validation all use the same parser, so a
//! shortcut that is accepted anywhere works everywhere.
//!
//! Format: modifiers and one key joined by `+`, case-insensitive, e.g. `Ctrl+Alt+Shift+A`,
//! `Win+F9`, `Ctrl+Shift+2`. An empty string means "no shortcut". At least one of
//! Ctrl / Alt / Win is required so a shortcut can never swallow ordinary typing.

use std::fmt;

/// Modifier bits, numerically identical to Win32 `MOD_ALT`, `MOD_CONTROL`, `MOD_SHIFT`, `MOD_WIN`.
pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

/// A parsed global shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hotkey {
    /// Combination of the `MOD_*` bits above.
    pub modifiers: u32,
    /// Windows virtual-key code (A-Z = 0x41.., 0-9 = 0x30.., F1-F24 = 0x70..).
    pub vk: u32,
}

impl Hotkey {
    /// Canonical text form, e.g. `Ctrl+Alt+Shift+A`.
    pub fn canonical(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.modifiers & MOD_CONTROL != 0 {
            parts.push("Ctrl".into());
        }
        if self.modifiers & MOD_ALT != 0 {
            parts.push("Alt".into());
        }
        if self.modifiers & MOD_SHIFT != 0 {
            parts.push("Shift".into());
        }
        if self.modifiers & MOD_WIN != 0 {
            parts.push("Win".into());
        }
        parts.push(key_name(self.vk));
        parts.join("+")
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.canonical())
    }
}

fn key_name(vk: u32) -> String {
    match vk {
        0x41..=0x5A | 0x30..=0x39 => char::from_u32(vk).map(String::from).unwrap_or_default(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x13 => "Pause".into(),
        0x2D => "Insert".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        _ => format!("0x{vk:02X}"),
    }
}

fn parse_key(token: &str) -> Option<u32> {
    let t = token.to_ascii_uppercase();
    if t.len() == 1 {
        let c = t.chars().next()?;
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(c as u32);
        }
        return None;
    }
    if let Some(n) = t.strip_prefix('F') {
        let n: u32 = n.parse().ok()?;
        if (1..=24).contains(&n) {
            return Some(0x6F + n);
        }
        return None;
    }
    match t.as_str() {
        "PAUSE" => Some(0x13),
        "INSERT" | "INS" => Some(0x2D),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        _ => None,
    }
}

/// Parses one shortcut. `Ok(None)` means the field is empty (shortcut switched off).
pub fn parse_hotkey(text: &str) -> Result<Option<Hotkey>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.len() > 40 {
        return Err("shortcut is too long".into());
    }
    let mut modifiers = 0u32;
    let mut key: Option<u32> = None;
    for raw in text.split('+') {
        let tok = raw.trim();
        let m = match tok.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Some(MOD_CONTROL),
            "alt" => Some(MOD_ALT),
            "shift" => Some(MOD_SHIFT),
            "win" | "windows" | "super" => Some(MOD_WIN),
            _ => None,
        };
        if let Some(m) = m {
            if modifiers & m != 0 {
                return Err(format!("'{text}': modifier '{tok}' given twice"));
            }
            modifiers |= m;
            continue;
        }
        if key.is_some() {
            return Err(format!("'{text}': only one non-modifier key is allowed"));
        }
        key = Some(parse_key(tok).ok_or_else(|| {
            format!(
                "'{text}': unknown key '{tok}' (use A-Z, 0-9, F1-F24, Pause, Insert, Home or End)"
            )
        })?);
    }
    let vk = key.ok_or_else(|| format!("'{text}': a key is missing (e.g. Ctrl+Alt+A)"))?;
    if modifiers & (MOD_CONTROL | MOD_ALT | MOD_WIN) == 0 {
        return Err(format!(
            "'{text}': needs Ctrl, Alt or Win so it cannot block normal typing"
        ));
    }
    // Ctrl+Alt+<letter/digit> without Shift is AltGr+<key> on many keyboard layouts and
    // would stop people typing characters such as @, € or ł.
    if modifiers == (MOD_CONTROL | MOD_ALT) && matches!(vk, 0x30..=0x39 | 0x41..=0x5A) {
        let k = key_name(vk);
        return Err(format!(
            "'{text}': Ctrl+Alt+{k} is AltGr+{k} on many keyboards; add Shift or use another key"
        ));
    }
    Ok(Some(Hotkey { modifiers, vk }))
}

/// The keys reserved for picking a suggestion while the suggestions popup is visible.
pub fn suggestion_pick_hotkeys() -> [Hotkey; 3] {
    [0x31, 0x32, 0x33].map(|vk| Hotkey {
        modifiers: MOD_CONTROL,
        vk,
    })
}

/// Validates a set of named shortcuts: each must parse, and no two may be the same.
pub fn validate_hotkeys<'a>(
    named: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<Vec<(String, Option<Hotkey>)>, String> {
    let mut out: Vec<(String, Option<Hotkey>)> = Vec::new();
    for (name, text) in named {
        let hk = parse_hotkey(text).map_err(|e| format!("shortcuts.{name}: {e}"))?;
        if let Some(h) = hk {
            if let Some((other, _)) = out.iter().find(|(_, o)| *o == Some(h)) {
                return Err(format!(
                    "shortcuts.{name} and shortcuts.{other} are both {}",
                    h.canonical()
                ));
            }
            if suggestion_pick_hotkeys().contains(&h) {
                return Err(format!(
                    "shortcuts.{name}: {} is reserved for picking a suggestion",
                    h.canonical()
                ));
            }
        }
        out.push((name.to_string(), hk));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults_and_canonicalises() {
        for (txt, canon) in [
            ("Ctrl+Alt+Shift+A", "Ctrl+Alt+Shift+A"),
            ("ctrl + alt + shift + z", "Ctrl+Alt+Shift+Z"),
            ("Ctrl+Alt+F3", "Ctrl+Alt+F3"),
            ("Win+F9", "Win+F9"),
            ("shift+CTRL+p", "Ctrl+Shift+P"),
            ("Alt+Pause", "Alt+Pause"),
        ] {
            let h = parse_hotkey(txt).unwrap().unwrap();
            assert_eq!(h.canonical(), canon, "{txt}");
            assert_eq!(parse_hotkey(&h.canonical()).unwrap(), Some(h));
        }
        assert_eq!(
            parse_hotkey("Ctrl+Alt+Shift+A").unwrap().unwrap(),
            Hotkey {
                modifiers: MOD_CONTROL | MOD_ALT | MOD_SHIFT,
                vk: 0x41
            }
        );
        assert!(parse_hotkey("F12")
            .unwrap_err()
            .contains("Ctrl, Alt or Win"));
    }

    #[test]
    fn empty_means_off() {
        assert_eq!(parse_hotkey("").unwrap(), None);
        assert_eq!(parse_hotkey("   ").unwrap(), None);
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "A",
            "Shift+A",
            "Ctrl+",
            "Ctrl+Ctrl+A",
            "Ctrl+A+B",
            "Ctrl+Tab",
            "Ctrl+F25",
            "Ctrl+Alt+Q",
            "Ctrl+Alt+2",
            "Ctrl+Alt+Z",
            "Ctrl+é",
        ] {
            assert!(parse_hotkey(bad).is_err(), "{bad} must be rejected");
        }
        assert!(parse_hotkey(&"Ctrl+".repeat(20)).is_err());
    }

    #[test]
    fn duplicates_and_reserved_keys_are_rejected() {
        assert!(validate_hotkeys([("a", "Ctrl+Alt+Shift+A"), ("b", "ctrl+shift+alt+a")]).is_err());
        assert!(validate_hotkeys([("a", "Ctrl+1")]).is_err());
        let ok = validate_hotkeys([("a", "Ctrl+Alt+Shift+A"), ("b", ""), ("c", "")]).unwrap();
        assert_eq!(ok.len(), 3);
    }
}
