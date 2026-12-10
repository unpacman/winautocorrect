//! [`AgentHost`] implementation: maps MCP agent operations onto the real application with
//! strict allow-lists. Nothing here can touch exclusions, update sources/keys or startup
//! settings; every change is validated by `plan` before any backup/apply.

use ac_core::CorrectionRule;
use ac_mcp::agent::{AgentHost, AgentOp, Plan};
use serde_json::{json, Value};

use crate::learning::plain_word;
use crate::AppService;

/// (key, type description) of settings agents may edit.
pub const EDITABLE_KEYS: &[(&str, &str, &str)] = &[
    ("enabled", "bool", "master switch for autocorrect"),
    (
        "aggressiveness",
        "conservative|balanced|aggressive",
        "threshold + margin preset",
    ),
    (
        "suggestions_enabled",
        "bool",
        "optional suggestions (default off)",
    ),
    (
        "resources.load_full_dictionary_in_ram",
        "bool",
        "keep the whole dictionary in RAM (default off)",
    ),
    (
        "resources.auto_scale_down",
        "bool",
        "shrink caches under memory pressure (default off)",
    ),
    (
        "resources.memory_threshold_percent",
        "int 30-95",
        "memory-use trigger (default 75)",
    ),
    (
        "resources.min_cache_kib",
        "int 64-65536",
        "smallest cache when scaled down (default 512)",
    ),
    (
        "learning.learn_from_undo",
        "bool",
        "keep a spelling after repeated undo (default off)",
    ),
    (
        "learning.undo_learn_threshold",
        "int 2-10",
        "undos before keeping (default 2)",
    ),
    (
        "learning.usage_statistics",
        "bool",
        "local number-only counters (default off)",
    ),
    (
        "updates.auto_update_enabled",
        "bool",
        "monthly idle dictionary check (default off)",
    ),
    (
        "updates.check_interval_days",
        "int 7-90",
        "days between automatic checks (default 30)",
    ),
    (
        "mcp.backups_to_keep",
        "int 1-50",
        "rolling MCP backups kept (default 4)",
    ),
];

const PROTECTED_HINT: &str = "Not editable through MCP: exclusions for password fields/sensitive apps, per-app compatibility, update source and trusted keys, startup/portable, diagnostics. Ask the user to change these in the Settings window or CLI.";

fn get_value(svc: &AppService, key: &str) -> Option<Value> {
    let c = svc.config.read();
    Some(match key {
        "enabled" => json!(c.general.enabled),
        "aggressiveness" => json!(c.engine.aggressiveness.label()),
        "suggestions_enabled" => json!(c.engine.suggestions_enabled),
        "resources.load_full_dictionary_in_ram" => json!(c.resources.load_full_dictionary_in_ram),
        "resources.auto_scale_down" => json!(c.resources.auto_scale_down),
        "resources.memory_threshold_percent" => json!(c.resources.memory_threshold_percent),
        "resources.min_cache_kib" => json!(c.resources.min_cache_kib),
        "learning.learn_from_undo" => json!(c.learning.learn_from_undo),
        "learning.undo_learn_threshold" => json!(c.learning.undo_learn_threshold),
        "learning.usage_statistics" => json!(c.learning.usage_statistics),
        "updates.auto_update_enabled" => json!(c.updates.auto_update_enabled),
        "updates.check_interval_days" => json!(c.updates.check_interval_days),
        "mcp.backups_to_keep" => json!(c.mcp.backups_to_keep),
        _ => return None,
    })
}

fn want_bool(v: &Value, key: &str) -> Result<bool, String> {
    v.as_bool()
        .ok_or_else(|| format!("'{key}' must be true or false"))
}

fn want_int(v: &Value, key: &str, lo: i64, hi: i64) -> Result<i64, String> {
    v.as_i64()
        .filter(|n| (lo..=hi).contains(n))
        .ok_or_else(|| format!("'{key}' must be an integer between {lo} and {hi}"))
}

/// Applies one validated key to a config copy.
fn set_value(cfg: &mut ac_storage::AppConfig, key: &str, v: &Value) -> Result<(), String> {
    match key {
        "enabled" => cfg.general.enabled = want_bool(v, key)?,
        "aggressiveness" => {
            let lvl = v
                .as_str()
                .and_then(ac_core::Aggressiveness::parse)
                .ok_or("'aggressiveness' must be conservative, balanced or aggressive")?;
            lvl.apply_to(&mut cfg.engine);
        }
        "suggestions_enabled" => cfg.engine.suggestions_enabled = want_bool(v, key)?,
        "resources.load_full_dictionary_in_ram" => {
            cfg.resources.load_full_dictionary_in_ram = want_bool(v, key)?
        }
        "resources.auto_scale_down" => cfg.resources.auto_scale_down = want_bool(v, key)?,
        "resources.memory_threshold_percent" => {
            cfg.resources.memory_threshold_percent = want_int(v, key, 30, 95)? as u8
        }
        "resources.min_cache_kib" => {
            cfg.resources.min_cache_kib = want_int(v, key, 64, 65_536)? as u32
        }
        "learning.learn_from_undo" => cfg.learning.learn_from_undo = want_bool(v, key)?,
        "learning.undo_learn_threshold" => {
            cfg.learning.undo_learn_threshold = want_int(v, key, 2, 10)? as u8
        }
        "learning.usage_statistics" => cfg.learning.usage_statistics = want_bool(v, key)?,
        "updates.auto_update_enabled" => cfg.updates.auto_update_enabled = want_bool(v, key)?,
        "updates.check_interval_days" => {
            cfg.updates.check_interval_days = want_int(v, key, 7, 90)? as u16
        }
        "mcp.backups_to_keep" => cfg.mcp.backups_to_keep = want_int(v, key, 1, 50)? as usize,
        _ => return Err(format!("'{key}' is not an editable key. {PROTECTED_HINT}")),
    }
    Ok(())
}

impl AppService {
    fn word_is_valid_anywhere(&self, w: &str) -> bool {
        self.dict_packs_valid(w) || self.engine.read().dictionary.built_in_vocab.contains(w)
    }

    fn user_rule_for(&self, source: &str) -> Option<CorrectionRule> {
        self.engine
            .read()
            .dictionary
            .user_rules
            .iter()
            .find(|r| r.source.eq_ignore_ascii_case(source))
            .cloned()
    }
}

impl AgentHost for AppService {
    fn status(&self) -> Value {
        let st = self.status();
        let cfg = self.config.read().clone();
        let upd = self.update_state();
        let backups = self.list_backups().unwrap_or_default();
        json!({
            "app_version": st.version,
            "autocorrect_enabled": st.enabled,
            "aggressiveness": cfg.engine.aggressiveness.label(),
            "languages": self.language_packs().into_iter().map(|(c, v, l)| json!({"code": c, "revision": v, "license": l})).collect::<Vec<_>>(),
            "pack_problems": self.pack_problems(),
            "auxiliary_packs": self.auxiliary_packs().into_iter().map(|a| json!({"code": a.code, "revision": a.revision, "license": a.license, "extends": a.parent_language})).collect::<Vec<_>>(),
            "personal_words": st.user_words_count,
            "personal_rules": st.user_rules_count,
            "protected_spellings": st.user_exceptions_count,
            "dictionary_updates": {
                "source_configured": !cfg.updates.manifest_url.is_empty() && !cfg.updates.trusted_public_keys.is_empty(),
                "automatic_monthly_check": cfg.updates.auto_update_enabled,
                "last_check_unix": upd.last_check_unix,
                "last_result": upd.last_result,
                "installed_updates": upd.languages.iter().map(|(c, l)| json!({"language": c, "revision": l.active_revision, "previous_revision": l.previous_revision})).collect::<Vec<_>>(),
            },
            "backups": {"total": backups.len(), "mcp": backups.iter().filter(|b| b.label.starts_with("mcp:")).count(), "mcp_keep_limit": cfg.mcp.backups_to_keep},
            "memory": {"full_ram": cfg.resources.load_full_dictionary_in_ram, "auto_scale_down": cfg.resources.auto_scale_down, "threshold_percent": cfg.resources.memory_threshold_percent},
        })
    }

    fn settings(&self) -> Value {
        let editable: Vec<Value> = EDITABLE_KEYS
            .iter()
            .map(|(k, t, d)| json!({"key": k, "type": t, "description": d, "current": get_value(self, k)}))
            .collect();
        json!({"editable": editable, "not_editable": PROTECTED_HINT, "presets": {"aggressiveness": ["conservative", "balanced", "aggressive"]}})
    }

    fn check_text(&self, text: &str) -> Value {
        let a = self.analyze_lab_text(text, None);
        let changes: Vec<Value> = a
            .token_decisions
            .iter()
            .filter(|s| s.decision.replacement.is_some())
            .map(|s| {
                json!({
                    "word": s.decision.original,
                    "would_become": s.decision.replacement,
                    "kind": format!("{:?}", s.decision.kind),
                    "rule_id": s.decision.rule_id,
                    "confidence": s.decision.confidence_score,
                    "why": s.decision.explanation,
                })
            })
            .collect();
        json!({"original": a.original_text, "corrected": a.corrected_text, "changed_words": changes})
    }

    fn personal_dictionary(&self) -> Value {
        let (words, exceptions) = AppService::personal_dictionary(self);
        let rules: Vec<Value> = self
            .engine
            .read()
            .dictionary
            .user_rules
            .iter()
            .map(|r| json!({"id": r.id, "from": r.source, "to": r.replacement}))
            .collect();
        json!({"words": words, "protected_spellings": exceptions, "rules": rules})
    }

    fn list_backups(&self) -> Value {
        let list = AppService::list_backups(self).unwrap_or_default();
        json!({"backups": list.iter().map(|b| json!({"id": b.id, "label": b.label, "created_unix": b.created_unix_secs, "taken_before_agent_change": b.label.starts_with("mcp:"), "files": b.files})).collect::<Vec<_>>()})
    }

    fn plan(&self, op: &AgentOp) -> Result<Plan, String> {
        match op {
            AgentOp::Settings(map) => {
                let mut diff = Vec::new();
                let mut same = Vec::new();
                let mut trial = self.config.read().clone();
                for (k, v) in map {
                    let before = get_value(self, k)
                        .ok_or_else(|| format!("'{k}' is not an editable key. {PROTECTED_HINT}"))?;
                    set_value(&mut trial, k, v)?;
                    let after = get_value_from(&trial, k).unwrap_or(Value::Null);
                    if before == after {
                        same.push(json!({"key": k, "value": before}));
                    } else {
                        diff.push(json!({"key": k, "before": before, "after": after}));
                    }
                }
                trial.validate().map_err(|e| e.to_string())?;
                Ok(Plan {
                    changes: diff.len(),
                    preview: json!({"will_change": diff, "already_set": same, "all_other_settings": "unchanged"}),
                })
            }
            AgentOp::AddWords(words) => {
                let (existing, _) = AppService::personal_dictionary(self);
                let (mut add, mut skipped, mut rejected) = (Vec::new(), Vec::new(), Vec::new());
                for w in words {
                    match plain_word(w) {
                        None => rejected.push(json!({"word": w, "reason": "not a plain word (2-40 letters, no digits/URLs/e-mails/paths)"})),
                        Some(p) if existing.contains(&p) => skipped.push(p),
                        Some(p) => {
                            if !add.contains(&p) {
                                add.push(p)
                            }
                        }
                    }
                }
                Ok(Plan {
                    changes: add.len(),
                    preview: json!({"will_add": add, "already_present": skipped, "rejected": rejected}),
                })
            }
            AgentOp::RemoveWords(words) => {
                let (existing, _) = AppService::personal_dictionary(self);
                let (mut rm, mut missing) = (Vec::new(), Vec::new());
                for w in words {
                    let p = w.to_lowercase();
                    if existing.contains(&p) {
                        rm.push(p)
                    } else {
                        missing.push(p)
                    }
                }
                Ok(Plan {
                    changes: rm.len(),
                    preview: json!({"will_remove": rm, "not_in_personal_dictionary": missing}),
                })
            }
            AgentOp::AddRules(rules) => {
                let (mut add, mut same, mut conflicts, mut rejected) =
                    (Vec::new(), Vec::new(), Vec::new(), Vec::new());
                for (f, t) in rules {
                    let Some(src) = plain_word(f) else {
                        rejected.push(
                            json!({"from": f, "reason": "'from' must be a single plain word"}),
                        );
                        continue;
                    };
                    if t.is_empty()
                        || t.chars().count() > 64
                        || t.chars().any(char::is_control)
                        || t.to_lowercase() == src
                    {
                        rejected.push(json!({"from": f, "reason": "'to' must be 1-64 printable characters and differ from 'from'"}));
                        continue;
                    }
                    if let Some(existing) = self.user_rule_for(&src) {
                        if existing.replacement == *t {
                            same.push(src);
                        } else {
                            conflicts.push(json!({"from": src, "existing_to": existing.replacement, "requested_to": t, "action": "NOT applied - the user's existing rule stays; ask the user"}));
                        }
                        continue;
                    }
                    if self.word_is_valid_anywhere(&src) {
                        rejected.push(json!({"from": src, "reason": "this is a valid dictionary word; a rule would damage correct text. To keep it as typed use autocorrect_add_words"}));
                        continue;
                    }
                    add.push(json!({"from": src, "to": t}));
                }
                Ok(Plan {
                    changes: add.len(),
                    preview: json!({"will_add": add, "already_present": same, "conflicts": conflicts, "rejected": rejected}),
                })
            }
            AgentOp::UpdateDictionaries(langs) => {
                let c = self.config.read().updates.clone();
                if c.manifest_url.is_empty() || c.trusted_public_keys.is_empty() {
                    return Err("dictionary updates are not configured (no update source / trusted key). Tell the user to set them with `AutoCorrect update-config --url <https URL> --key <public key>`; never invent these values.".into());
                }
                let host = c
                    .manifest_url
                    .trim_start_matches("https://")
                    .split('/')
                    .next()
                    .unwrap_or("")
                    .to_string();
                Ok(Plan {
                    changes: 1,
                    preview: json!({"will_contact": host, "languages": if langs.is_empty() { json!("all offered by the signed manifest") } else { json!(langs) }, "guarantees": "signed manifest, SHA-256 verified, additive merge, live apply, backup first, one-step rollback"}),
                })
            }
            AgentOp::RollbackDictionary(lang) => {
                let st = self.update_state();
                match st.languages.get(lang) {
                    Some(l) if l.previous_revision.is_some() => Ok(Plan {
                        changes: 1,
                        preview: json!({"language": lang, "from_revision": l.active_revision, "to_revision": l.previous_revision}),
                    }),
                    Some(_) => Err(format!("{lang} has no previous revision to roll back to")),
                    None => Err(format!(
                        "{lang} has no installed update (it already uses the shipped dictionary)"
                    )),
                }
            }
            AgentOp::RestoreBackup(id) => {
                let list = AppService::list_backups(self).map_err(|e| e.to_string())?;
                let b = list.iter().find(|b| &b.id == id).ok_or_else(|| {
                    format!("backup '{id}' not found (use autocorrect_list_backups)")
                })?;
                Ok(Plan {
                    changes: 1,
                    preview: json!({"will_restore": b.id, "label": b.label, "files": b.files, "note": "a safety backup of the current state is taken first"}),
                })
            }
        }
    }

    fn backup_before(&self, tool: &str) -> Result<String, String> {
        self.mcp_backup(tool)
            .map(|m| m.id)
            .map_err(|e| e.to_string())
    }

    fn apply(&self, op: &AgentOp) -> Result<Value, String> {
        match op {
            AgentOp::Settings(map) => {
                let mut cfg = self.config.read().clone();
                for (k, v) in map {
                    set_value(&mut cfg, k, v)?;
                }
                self.apply_config(cfg).map_err(|e| e.to_string())?;
                Ok(json!({"applied_keys": map.keys().collect::<Vec<_>>()}))
            }
            AgentOp::AddWords(words) => {
                let (existing, _) = AppService::personal_dictionary(self);
                let mut added = Vec::new();
                for w in words {
                    if let Some(p) = plain_word(w) {
                        if !existing.contains(&p) && !added.contains(&p) {
                            self.add_user_word(&p).map_err(|e| e.to_string())?;
                            self.add_exception(&p).map_err(|e| e.to_string())?;
                            added.push(p);
                        }
                    }
                }
                Ok(json!({"added": added}))
            }
            AgentOp::RemoveWords(words) => {
                let mut removed = Vec::new();
                for w in words {
                    let p = w.to_lowercase();
                    if self.remove_user_word(&p).map_err(|e| e.to_string())? {
                        let _ = self.remove_exception(&p);
                        removed.push(p);
                    }
                }
                Ok(json!({"removed": removed}))
            }
            AgentOp::AddRules(rules) => {
                let plan = <Self as AgentHost>::plan(self, op)?;
                let to_add: Vec<(String, String)> = plan.preview["will_add"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|r| {
                                Some((
                                    r["from"].as_str()?.to_string(),
                                    r["to"].as_str()?.to_string(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let _ = rules;
                let mut added = Vec::new();
                for (f, t) in to_add {
                    let rule = CorrectionRule::new(format!("mcp:{f}"), &f, &t);
                    self.add_user_rule(rule).map_err(|e| e.to_string())?;
                    added.push(f);
                }
                Ok(json!({"added": added, "skipped_or_conflicting": plan.preview["conflicts"]}))
            }
            AgentOp::UpdateDictionaries(langs) => {
                #[cfg(feature = "online-updates")]
                {
                    let transport = ac_update::UreqTransport::new();
                    let only = if langs.is_empty() {
                        None
                    } else {
                        Some(langs.as_slice())
                    };
                    let rep = self
                        .dictionary_update(&transport, only, false)
                        .map_err(|e| e.to_string())?;
                    Ok(serde_json::to_value(rep).unwrap_or_default())
                }
                #[cfg(not(feature = "online-updates"))]
                {
                    let _ = langs;
                    Err("this build has no network support".into())
                }
            }
            AgentOp::RollbackDictionary(lang) => {
                let rev = self.dictionary_rollback(lang).map_err(|e| e.to_string())?;
                Ok(json!({"language": lang, "active_revision": rev}))
            }
            AgentOp::RestoreBackup(id) => {
                let m = self.restore_backup(id).map_err(|e| e.to_string())?;
                Ok(json!({"restored": m.id, "label": m.label}))
            }
        }
    }

    fn restore(&self, backup_id: &str) -> Result<(), String> {
        self.restore_backup(backup_id)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

fn get_value_from(cfg: &ac_storage::AppConfig, key: &str) -> Option<Value> {
    Some(match key {
        "enabled" => json!(cfg.general.enabled),
        "aggressiveness" => json!(cfg.engine.aggressiveness.label()),
        "suggestions_enabled" => json!(cfg.engine.suggestions_enabled),
        "resources.load_full_dictionary_in_ram" => json!(cfg.resources.load_full_dictionary_in_ram),
        "resources.auto_scale_down" => json!(cfg.resources.auto_scale_down),
        "resources.memory_threshold_percent" => json!(cfg.resources.memory_threshold_percent),
        "resources.min_cache_kib" => json!(cfg.resources.min_cache_kib),
        "learning.learn_from_undo" => json!(cfg.learning.learn_from_undo),
        "learning.undo_learn_threshold" => json!(cfg.learning.undo_learn_threshold),
        "learning.usage_statistics" => json!(cfg.learning.usage_statistics),
        "updates.auto_update_enabled" => json!(cfg.updates.auto_update_enabled),
        "updates.check_interval_days" => json!(cfg.updates.check_interval_days),
        "mcp.backups_to_keep" => json!(cfg.mcp.backups_to_keep),
        _ => return None,
    })
}
