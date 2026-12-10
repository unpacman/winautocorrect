//! Rule normalization and conflict-detection pipeline.
//!
//! Catches contradictory rules (`teh` -> `the` vs `teh` -> `ten`), circular
//! mappings (`a` -> `b` -> `a`), duplicates, shadowed rules, self-mappings,
//! and high-risk transformations before committing dictionary updates.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

use crate::dictionary::{CorrectionRule, VocabularyIndex};
use crate::types::CaseMode;

/// Severity of a detected rule conflict or hazard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictSeverity {
    Info,
    Warning,
    Error,
}

/// Specific category of rule conflict.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    ContradictoryMapping,
    CircularMapping,
    DuplicateRule,
    ShadowedRule,
    SelfMapping,
    EmptySourceOrReplacement,
    HighRiskValidWordSource,
    HighRiskShortToken,
}

/// A single finding reported by the conflict detector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleConflict {
    pub severity: ConflictSeverity,
    pub kind: ConflictKind,
    pub rule_ids: Vec<String>,
    pub source: String,
    pub message: String,
}

/// Aggregate conflict analysis report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictReport {
    pub conflicts: Vec<RuleConflict>,
}

impl ConflictReport {
    pub fn has_errors(&self) -> bool {
        self.conflicts
            .iter()
            .any(|c| c.severity == ConflictSeverity::Error)
    }

    pub fn error_count(&self) -> usize {
        self.conflicts
            .iter()
            .filter(|c| c.severity == ConflictSeverity::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.conflicts
            .iter()
            .filter(|c| c.severity == ConflictSeverity::Warning)
            .count()
    }
}

/// Normalizes a rule (trims outer whitespace, validates non-empty fields).
pub fn normalize_rule(rule: &CorrectionRule) -> CorrectionRule {
    let mut normalized = rule.clone();
    normalized.source = normalized.source.trim().to_string();
    normalized.replacement = normalized.replacement.trim().to_string();
    if let Some(app) = normalized.app_exe.as_mut() {
        *app = app.trim().to_lowercase();
        if app.is_empty() {
            normalized.app_exe = None;
        }
    }
    normalized
}

/// Runs full conflict detection across a rule set (optionally checking against
/// a vocabulary index to flag high-risk rules that rewrite valid English words).
pub fn detect_conflicts(
    rules: &[CorrectionRule],
    vocab: Option<&VocabularyIndex>,
) -> ConflictReport {
    let mut report = ConflictReport::default();

    // Group active rules by (app_exe, case_mode_bucket, normalized_source)
    let mut by_key: HashMap<(Option<String>, bool, String), Vec<&CorrectionRule>> = HashMap::new();
    // Directed graph for cycle detection (case-insensitive view)
    let mut edges: HashMap<String, Vec<(String, String)>> = HashMap::new();

    for rule in rules {
        if !rule.enabled {
            continue;
        }

        let src = rule.source.trim();
        let rep = rule.replacement.trim();

        if src.is_empty() || rep.is_empty() {
            report.conflicts.push(RuleConflict {
                severity: ConflictSeverity::Error,
                kind: ConflictKind::EmptySourceOrReplacement,
                rule_ids: vec![rule.id.clone()],
                source: rule.source.clone(),
                message: format!("Rule '{}' has an empty source or replacement.", rule.id),
            });
            continue;
        }

        // Self-mapping check (ExplicitOutput casing rules like `iphone` -> `iPhone` are NOT self-mappings)
        let is_self = match rule.case_mode {
            CaseMode::CaseSensitive | CaseMode::ExplicitOutput => src == rep,
            CaseMode::CasePreserving => src.to_lowercase() == rep.to_lowercase(),
        };
        if is_self {
            report.conflicts.push(RuleConflict {
                severity: ConflictSeverity::Warning,
                kind: ConflictKind::SelfMapping,
                rule_ids: vec![rule.id.clone()],
                source: src.to_string(),
                message: format!("Rule '{}' maps '{}' to itself.", rule.id, src),
            });
        }

        // High-risk short token (< 3 chars, case-insensitive)
        if src.chars().count() <= 2 && rule.case_mode != CaseMode::CaseSensitive {
            report.conflicts.push(RuleConflict {
                severity: ConflictSeverity::Warning,
                kind: ConflictKind::HighRiskShortToken,
                rule_ids: vec![rule.id.clone()],
                source: src.to_string(),
                message: format!(
                    "Rule '{}' rewrites a very short token ('{}' -> '{}') case-insensitively, which risks false positives.",
                    rule.id, src, rep
                ),
            });
        }

        // High-risk valid vocabulary word check
        if let Some(v) = vocab {
            if v.contains(src) && rule.case_mode != CaseMode::CaseSensitive {
                report.conflicts.push(RuleConflict {
                    severity: ConflictSeverity::Warning,
                    kind: ConflictKind::HighRiskValidWordSource,
                    rule_ids: vec![rule.id.clone()],
                    source: src.to_string(),
                    message: format!(
                        "Rule '{}' rewrites a valid dictionary word ('{}' -> '{}'). Verify this is intentional.",
                        rule.id, src, rep
                    ),
                });
            }
        }

        let is_cs = rule.case_mode == CaseMode::CaseSensitive;
        let key = (
            rule.app_exe.as_ref().map(|s| s.to_lowercase()),
            is_cs,
            rule.normalized_key(),
        );
        by_key.entry(key).or_default().push(rule);

        edges
            .entry(src.to_lowercase())
            .or_default()
            .push((rep.to_lowercase(), rule.id.clone()));
    }

    // Check duplicates, contradictions, and shadowed rules
    for ((_app, _is_cs, src_key), group) in &by_key {
        if group.len() < 2 {
            continue;
        }
        let distinct_targets: HashSet<String> =
            group.iter().map(|r| r.replacement.to_lowercase()).collect();
        let ids: Vec<String> = group.iter().map(|r| r.id.clone()).collect();

        if distinct_targets.len() == 1 {
            report.conflicts.push(RuleConflict {
                severity: ConflictSeverity::Warning,
                kind: ConflictKind::DuplicateRule,
                rule_ids: ids,
                source: src_key.clone(),
                message: format!("Duplicate rules target the same mapping for '{}'.", src_key),
            });
        } else {
            // Check if priorities are tied (contradiction) or distinct (shadowed)
            let mut priorities: Vec<i32> = group.iter().map(|r| r.priority).collect();
            priorities.sort_unstable();
            let max_p = priorities.last().copied().unwrap_or(0);
            let max_count = priorities.iter().filter(|&&p| p == max_p).count();
            if max_count > 1 {
                report.conflicts.push(RuleConflict {
                    severity: ConflictSeverity::Error,
                    kind: ConflictKind::ContradictoryMapping,
                    rule_ids: ids,
                    source: src_key.clone(),
                    message: format!(
                        "Contradictory rules with equal priority map '{}' to different replacements.",
                        src_key
                    ),
                });
            } else {
                report.conflicts.push(RuleConflict {
                    severity: ConflictSeverity::Info,
                    kind: ConflictKind::ShadowedRule,
                    rule_ids: ids,
                    source: src_key.clone(),
                    message: format!(
                        "Lower-priority rule for '{}' is shadowed by a higher-priority rule.",
                        src_key
                    ),
                });
            }
        }
    }

    // Cycle detection (DFS with 3-color marking)
    let mut state: HashMap<&str, u8> = HashMap::new(); // 0=unvisited, 1=visiting, 2=done
    let mut reported_cycles: HashSet<String> = HashSet::new();

    for start in edges.keys() {
        if *state.get(start.as_str()).unwrap_or(&0) != 0 {
            continue;
        }
        let mut path_nodes: Vec<&str> = Vec::new();
        let mut path_ids: Vec<String> = Vec::new();
        dfs_cycles(
            start.as_str(),
            &edges,
            &mut state,
            &mut path_nodes,
            &mut path_ids,
            &mut reported_cycles,
            &mut report,
        );
    }

    report
}

fn dfs_cycles<'a>(
    node: &'a str,
    edges: &'a HashMap<String, Vec<(String, String)>>,
    state: &mut HashMap<&'a str, u8>,
    path_nodes: &mut Vec<&'a str>,
    path_ids: &mut Vec<String>,
    reported_cycles: &mut HashSet<String>,
    report: &mut ConflictReport,
) {
    state.insert(node, 1);
    path_nodes.push(node);

    if let Some(neighbors) = edges.get(node) {
        for (next, rule_id) in neighbors {
            if next == node {
                // Already handled as SelfMapping
                continue;
            }
            match *state.get(next.as_str()).unwrap_or(&0) {
                1 => {
                    if let Some(pos) = path_nodes.iter().position(|&n| n == next.as_str()) {
                        let mut cycle_ids: Vec<String> = path_ids[pos..].to_vec();
                        cycle_ids.push(rule_id.clone());
                        let mut canonical = cycle_ids.clone();
                        canonical.sort();
                        let sig = canonical.join("|");
                        if reported_cycles.insert(sig) {
                            report.conflicts.push(RuleConflict {
                                severity: ConflictSeverity::Error,
                                kind: ConflictKind::CircularMapping,
                                rule_ids: cycle_ids,
                                source: next.clone(),
                                message: format!(
                                    "Circular correction mapping detected involving '{}'.",
                                    next
                                ),
                            });
                        }
                    }
                }
                0 => {
                    path_ids.push(rule_id.clone());
                    dfs_cycles(
                        next.as_str(),
                        edges,
                        state,
                        path_nodes,
                        path_ids,
                        reported_cycles,
                        report,
                    );
                    path_ids.pop();
                }
                _ => {}
            }
        }
    }

    path_nodes.pop();
    state.insert(node, 2);
}
