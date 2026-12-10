//! Layered dictionary and rule storage architecture.
//!
//! Layers (evaluated in strict precedence order):
//! 1. User Exceptions (highest — blocks correction for matching tokens)
//! 2. App-Specific Rules (scoped to an active executable name)
//! 3. User-Defined Correction Rules
//! 4. Built-in Common Correction Rules
//! 5. User-Accepted Words (blocks fuzzy spellcheck changes)
//! 6. Built-in General Vocabulary (frequency-ranked, length-bucketed for fast fuzzy lookup)
//! 7. Optional Language Packs (V1.x extension seam)

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

use crate::case_preserve::normalize_apostrophe;
use crate::types::CaseMode;

/// Which dictionary layer a rule belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleLayer {
    BuiltIn,
    User,
    AppSpecific,
}

/// An explicit deterministic correction rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorrectionRule {
    pub id: String,
    pub source: String,
    pub replacement: String,
    #[serde(default)]
    pub case_mode: CaseMode,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Higher priority wins within the same layer.
    #[serde(default)]
    pub priority: i32,
    /// Optional app executable filter (lowercase, e.g. `"winword.exe"`).
    #[serde(default)]
    pub app_exe: Option<String>,
    /// Optional provenance / notes (e.g. `"curated:common_typos"`, `"user"`).
    #[serde(default)]
    pub provenance: Option<String>,
    /// Optional category tag (e.g. `"typo"`, `"contraction"`, `"diacritic"`).
    #[serde(default)]
    pub category: Option<String>,
}

fn default_true() -> bool {
    true
}

impl CorrectionRule {
    pub fn new(
        id: impl Into<String>,
        source: impl Into<String>,
        replacement: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            source: source.into(),
            replacement: replacement.into(),
            case_mode: CaseMode::CasePreserving,
            enabled: true,
            priority: 0,
            app_exe: None,
            provenance: None,
            category: None,
        }
    }

    pub fn normalized_key(&self) -> String {
        let norm = normalize_apostrophe(&self.source);
        match self.case_mode {
            CaseMode::CaseSensitive => norm,
            CaseMode::CasePreserving | CaseMode::ExplicitOutput => norm.to_lowercase(),
        }
    }
}

/// Compact, length-bucketed frequency vocabulary for fast `< 1ms` exact lookups
/// and `< 5ms` p95 bounded-distance fuzzy candidate generation.
#[derive(Debug, Clone, Default)]
pub struct VocabularyIndex {
    /// Lowercase word -> frequency rank (higher = more common, e.g. 1..=100_000).
    words: HashMap<String, u32>,
    /// Length-bucketed words for bounded edit-distance scanning (`len - d ..= len + d`).
    by_len: HashMap<usize, Vec<(String, u32)>>,
    max_freq: u32,
}

impl VocabularyIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, word: impl Into<String>, frequency: u32) {
        let w = normalize_apostrophe(&word.into()).to_lowercase();
        if w.is_empty() {
            return;
        }
        let freq = frequency.max(1);
        if freq > self.max_freq {
            self.max_freq = freq;
        }
        if let Some(existing) = self.words.get_mut(&w) {
            if freq > *existing {
                *existing = freq;
                let char_len = w.chars().count();
                if let Some(bucket) = self.by_len.get_mut(&char_len) {
                    if let Some(entry) = bucket.iter_mut().find(|(bw, _)| *bw == w) {
                        entry.1 = freq;
                    }
                }
            }
            return;
        }
        let char_len = w.chars().count();
        self.words.insert(w.clone(), freq);
        self.by_len.entry(char_len).or_default().push((w, freq));
    }

    pub fn contains(&self, word: &str) -> bool {
        let norm = normalize_apostrophe(word).to_lowercase();
        self.words.contains_key(&norm)
    }

    pub fn frequency(&self, word: &str) -> Option<u32> {
        let norm = normalize_apostrophe(word).to_lowercase();
        self.words.get(&norm).copied()
    }

    pub fn max_frequency(&self) -> u32 {
        self.max_freq.max(1)
    }

    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Iterates candidate words within `[len.saturating_sub(max_dist), len + max_dist]`.
    pub fn candidates_for_len(
        &self,
        char_len: usize,
        max_dist: usize,
    ) -> impl Iterator<Item = &(String, u32)> {
        let min_l = char_len.saturating_sub(max_dist);
        let max_l = char_len.saturating_add(max_dist);
        (min_l..=max_l)
            .filter_map(|l| self.by_len.get(&l))
            .flat_map(|bucket| bucket.iter())
    }
}

/// Complete layered dictionary snapshot held in memory by `CorrectionEngine`.
#[derive(Debug, Clone, Default)]
pub struct LayeredDictionary {
    pub built_in_vocab: VocabularyIndex,
    pub user_accepted_words: HashSet<String>,
    pub user_exceptions: HashSet<String>,
    pub built_in_rules: Vec<CorrectionRule>,
    pub user_rules: Vec<CorrectionRule>,
    pub app_rules: Vec<CorrectionRule>,

    // Indexed lookup maps rebuilt on mutation for O(1) rule lookup
    built_in_ci: HashMap<String, usize>,
    built_in_cs: HashMap<String, usize>,
    user_ci: HashMap<String, usize>,
    user_cs: HashMap<String, usize>,
    app_ci: HashMap<(String, String), usize>,
    app_cs: HashMap<(String, String), usize>,
}

impl LayeredDictionary {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuilds O(1) lookup indices after bulk loading or rule mutations.
    pub fn rebuild_indices(&mut self) {
        self.built_in_ci.clear();
        self.built_in_cs.clear();
        for (idx, rule) in self.built_in_rules.iter().enumerate() {
            if !rule.enabled {
                continue;
            }
            let key = rule.normalized_key();
            let map = match rule.case_mode {
                CaseMode::CaseSensitive => &mut self.built_in_cs,
                CaseMode::CasePreserving | CaseMode::ExplicitOutput => &mut self.built_in_ci,
            };
            insert_if_higher_priority(map, &self.built_in_rules, key, idx);
        }

        self.user_ci.clear();
        self.user_cs.clear();
        for (idx, rule) in self.user_rules.iter().enumerate() {
            if !rule.enabled {
                continue;
            }
            let key = rule.normalized_key();
            let map = match rule.case_mode {
                CaseMode::CaseSensitive => &mut self.user_cs,
                CaseMode::CasePreserving | CaseMode::ExplicitOutput => &mut self.user_ci,
            };
            insert_if_higher_priority(map, &self.user_rules, key, idx);
        }

        self.app_ci.clear();
        self.app_cs.clear();
        for (idx, rule) in self.app_rules.iter().enumerate() {
            if !rule.enabled {
                continue;
            }
            if let Some(app) = &rule.app_exe {
                let app_key = app.to_lowercase();
                let word_key = rule.normalized_key();
                let map = match rule.case_mode {
                    CaseMode::CaseSensitive => &mut self.app_cs,
                    CaseMode::CasePreserving | CaseMode::ExplicitOutput => &mut self.app_ci,
                };
                match map.entry((app_key, word_key)) {
                    std::collections::hash_map::Entry::Vacant(v) => {
                        v.insert(idx);
                    }
                    std::collections::hash_map::Entry::Occupied(mut o) => {
                        if rule.priority >= self.app_rules[*o.get()].priority {
                            o.insert(idx);
                        }
                    }
                }
            }
        }
    }

    pub fn add_user_word(&mut self, word: impl Into<String>) {
        let norm = normalize_apostrophe(&word.into()).to_lowercase();
        if !norm.is_empty() {
            self.user_accepted_words.insert(norm);
        }
    }

    pub fn remove_user_word(&mut self, word: &str) -> bool {
        let norm = normalize_apostrophe(word).to_lowercase();
        self.user_accepted_words.remove(&norm)
    }

    pub fn add_exception(&mut self, word: impl Into<String>) {
        let norm = normalize_apostrophe(&word.into()).to_lowercase();
        if !norm.is_empty() {
            self.user_exceptions.insert(norm);
        }
    }

    pub fn remove_exception(&mut self, word: &str) -> bool {
        let norm = normalize_apostrophe(word).to_lowercase();
        self.user_exceptions.remove(&norm)
    }

    pub fn is_exception(&self, word: &str) -> bool {
        let norm = normalize_apostrophe(word).to_lowercase();
        self.user_exceptions.contains(&norm)
    }

    pub fn is_user_accepted(&self, word: &str) -> bool {
        let norm = normalize_apostrophe(word).to_lowercase();
        self.user_accepted_words.contains(&norm)
    }

    pub fn is_valid_word(&self, word: &str) -> bool {
        self.is_user_accepted(word) || self.built_in_vocab.contains(word)
    }

    pub fn lookup_app_rule(&self, app_exe: &str, token: &str) -> Option<&CorrectionRule> {
        let app_key = app_exe.to_lowercase();
        let norm = normalize_apostrophe(token);
        if let Some(&idx) = self.app_cs.get(&(app_key.clone(), norm.clone())) {
            return Some(&self.app_rules[idx]);
        }
        let lower = norm.to_lowercase();
        self.app_ci
            .get(&(app_key, lower))
            .map(|&idx| &self.app_rules[idx])
    }

    pub fn lookup_user_rule(&self, token: &str) -> Option<&CorrectionRule> {
        let norm = normalize_apostrophe(token);
        if let Some(&idx) = self.user_cs.get(&norm) {
            return Some(&self.user_rules[idx]);
        }
        let lower = norm.to_lowercase();
        self.user_ci.get(&lower).map(|&idx| &self.user_rules[idx])
    }

    pub fn lookup_built_in_rule(&self, token: &str) -> Option<&CorrectionRule> {
        let norm = normalize_apostrophe(token);
        if let Some(&idx) = self.built_in_cs.get(&norm) {
            return Some(&self.built_in_rules[idx]);
        }
        let lower = norm.to_lowercase();
        self.built_in_ci
            .get(&lower)
            .map(|&idx| &self.built_in_rules[idx])
    }

    pub fn add_user_rule(&mut self, rule: CorrectionRule) {
        self.user_rules.retain(|r| r.id != rule.id);
        self.user_rules.push(rule);
        self.rebuild_indices();
    }

    pub fn remove_user_rule(&mut self, id: &str) -> bool {
        let before = self.user_rules.len();
        self.user_rules.retain(|r| r.id != id);
        let removed = self.user_rules.len() != before;
        if removed {
            self.rebuild_indices();
        }
        removed
    }

    /// Searches rules across user and built-in layers by substring match on id, source, or replacement.
    pub fn search_rules(&self, query: &str) -> Vec<(RuleLayer, &CorrectionRule)> {
        let q = query.to_lowercase();
        let mut results = Vec::new();
        for r in &self.app_rules {
            if matches_query(r, &q) {
                results.push((RuleLayer::AppSpecific, r));
            }
        }
        for r in &self.user_rules {
            if matches_query(r, &q) {
                results.push((RuleLayer::User, r));
            }
        }
        for r in &self.built_in_rules {
            if matches_query(r, &q) {
                results.push((RuleLayer::BuiltIn, r));
            }
        }
        results
    }
}

fn matches_query(rule: &CorrectionRule, q: &str) -> bool {
    q.is_empty()
        || rule.id.to_lowercase().contains(q)
        || rule.source.to_lowercase().contains(q)
        || rule.replacement.to_lowercase().contains(q)
}

fn insert_if_higher_priority(
    map: &mut HashMap<String, usize>,
    rules: &[CorrectionRule],
    key: String,
    idx: usize,
) {
    match map.entry(key) {
        std::collections::hash_map::Entry::Vacant(v) => {
            v.insert(idx);
        }
        std::collections::hash_map::Entry::Occupied(mut o) => {
            if rules[idx].priority >= rules[*o.get()].priority {
                o.insert(idx);
            }
        }
    }
}
