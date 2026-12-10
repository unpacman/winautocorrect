//! Multilingual UI string catalog loader (`i18n`) with clean `en-US` fallback.
//!
//! Strictly separates *implemented* runtime translations (stored under
//! `Dictionaries/Languages/ui/<lang>.json`) from *proposed* review corrections
//! (stored under `docs/i18n/proposed_translations.json`).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A single UI localization pack loaded from `Dictionaries/Languages/ui/<lang>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiLanguagePack {
    pub language_code: String,
    pub display_name: String,
    pub direction: String,
    pub strings: HashMap<String, String>,
}

/// Runtime UI string catalog with deterministic fallback to `en-US`.
#[derive(Debug, Clone)]
pub struct UiCatalog {
    fallback: UiLanguagePack,
    active: UiLanguagePack,
}

impl UiCatalog {
    pub fn new(fallback: UiLanguagePack, active: UiLanguagePack) -> Self {
        Self { fallback, active }
    }

    /// Resolves a UI key in the active language, falling back to `en-US`,
    /// or returning the key itself if completely absent.
    pub fn tr<'a>(&'a self, key: &'a str) -> &'a str {
        self.active
            .strings
            .get(key)
            .or_else(|| self.fallback.strings.get(key))
            .map(|s| s.as_str())
            .unwrap_or(key)
    }

    pub fn active_language(&self) -> &str {
        &self.active.language_code
    }

    /// Returns any keys present in the `en-US` fallback that are missing from the active pack.
    pub fn missing_keys(&self) -> Vec<String> {
        let mut missing: Vec<String> = self
            .fallback
            .strings
            .keys()
            .filter(|k| !self.active.strings.contains_key(*k))
            .cloned()
            .collect();
        missing.sort();
        missing
    }
}
