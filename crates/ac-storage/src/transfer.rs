//! Validated selective & complete import/export with preview/diff and conflict detection.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

use ac_core::{detect_conflicts, ConflictReport, CorrectionRule, LayeredDictionary};

use crate::atomic::{atomic_write, read_bounded};
use crate::config::{AppConfig, CURRENT_CONFIG_SCHEMA};
use crate::crypto::{decrypt_export, encrypt_export, EncryptedEnvelope, KdfParams};
use crate::error::{StorageError, StorageResult};

pub const MAX_EXPORT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_IMPORT_RULES: usize = 50_000;
pub const MAX_IMPORT_WORDS: usize = 200_000;

/// Selective export scope flags.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportScope {
    pub include_settings: bool,
    pub include_user_words: bool,
    pub include_user_rules: bool,
    pub include_app_rules: bool,
    pub include_exceptions: bool,
}

impl Default for ExportScope {
    fn default() -> Self {
        Self {
            include_settings: true,
            include_user_words: true,
            include_user_rules: true,
            include_app_rules: true,
            include_exceptions: true,
        }
    }
}

/// Plaintext structured export bundle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportBundle {
    pub schema_version: u32,
    pub scope: ExportScope,
    pub settings: Option<AppConfig>,
    pub user_words: Vec<String>,
    pub user_rules: Vec<CorrectionRule>,
    pub app_rules: Vec<CorrectionRule>,
    pub user_exceptions: Vec<String>,
}

/// On-disk wrapper supporting either plain JSON or AEAD-encrypted envelopes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "format", rename_all = "snake_case")]
pub enum ExportFile {
    // Boxed: keeps the enum small (clippy::large_enum_variant); serde output is unchanged.
    Plain { bundle: Box<ExportBundle> },
    Encrypted { envelope: EncryptedEnvelope },
}

/// Non-mutating import preview & conflict summary shown before applying.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportPreview {
    pub schema_version: u32,
    pub will_update_settings: bool,
    pub new_words_count: usize,
    pub duplicate_words_count: usize,
    pub new_rules_count: usize,
    pub updated_rules_count: usize,
    pub new_exceptions_count: usize,
    pub conflict_report: ConflictReport,
    pub warnings: Vec<String>,
}

impl ExportBundle {
    pub fn validate(&self) -> StorageResult<()> {
        if self.schema_version == 0 || self.schema_version > CURRENT_CONFIG_SCHEMA {
            return Err(StorageError::UnsupportedSchemaVersion {
                found: self.schema_version,
                supported: CURRENT_CONFIG_SCHEMA,
            });
        }
        if self.user_words.len() > MAX_IMPORT_WORDS {
            return Err(StorageError::Validation(format!(
                "Export contains {} user words (max {})",
                self.user_words.len(),
                MAX_IMPORT_WORDS
            )));
        }
        if self.user_exceptions.len() > MAX_IMPORT_WORDS {
            return Err(StorageError::Validation(format!(
                "Export contains {} exceptions (max {})",
                self.user_exceptions.len(),
                MAX_IMPORT_WORDS
            )));
        }
        if self.user_rules.len() + self.app_rules.len() > MAX_IMPORT_RULES {
            return Err(StorageError::Validation(format!(
                "Export contains too many rules (max {})",
                MAX_IMPORT_RULES
            )));
        }
        if let Some(cfg) = &self.settings {
            cfg.validate()?;
        }
        Ok(())
    }
}

/// Serializes and atomically writes an `ExportBundle` (optionally encrypted with `password`).
pub fn write_export_file(
    path: &Path,
    bundle: &ExportBundle,
    password: Option<&str>,
) -> StorageResult<()> {
    bundle.validate()?;
    let file = match password {
        Some(pw) => {
            let plain = serde_json::to_vec(bundle)
                .map_err(|e| StorageError::Parse(format!("Serialize bundle failed: {}", e)))?;
            let envelope = encrypt_export(&plain, pw, KdfParams::default())?;
            ExportFile::Encrypted { envelope }
        }
        None => ExportFile::Plain {
            bundle: Box::new(bundle.clone()),
        },
    };
    let bytes = serde_json::to_vec_pretty(&file)
        .map_err(|e| StorageError::Parse(format!("Serialize export file failed: {}", e)))?;
    atomic_write(path, &bytes)
}

/// Reads and validates an `ExportBundle` from disk (decrypting if encrypted).
pub fn read_export_file(path: &Path, password: Option<&str>) -> StorageResult<ExportBundle> {
    let bytes = read_bounded(path, MAX_EXPORT_BYTES)?;
    let wrapper: ExportFile = serde_json::from_slice(&bytes)
        .map_err(|e| StorageError::Parse(format!("Invalid export file format: {}", e)))?;

    let bundle = match wrapper {
        ExportFile::Plain { bundle } => *bundle,
        ExportFile::Encrypted { envelope } => {
            let pw = password.ok_or_else(|| {
                StorageError::Crypto("Export file is encrypted; a password is required.".into())
            })?;
            let plain = decrypt_export(&envelope, pw)?;
            serde_json::from_slice::<ExportBundle>(&plain)
                .map_err(|e| StorageError::Parse(format!("Decrypted bundle JSON invalid: {}", e)))?
        }
    };
    bundle.validate()?;
    Ok(bundle)
}

/// Computes a non-mutating `ImportPreview` comparing `incoming` against the live dictionary.
pub fn preview_import(incoming: &ExportBundle, current: &LayeredDictionary) -> ImportPreview {
    let mut new_words = 0usize;
    let mut dup_words = 0usize;
    for w in &incoming.user_words {
        if current.is_user_accepted(w) {
            dup_words += 1;
        } else {
            new_words += 1;
        }
    }

    let existing_rule_ids: HashSet<&str> = current
        .user_rules
        .iter()
        .chain(current.app_rules.iter())
        .map(|r| r.id.as_str())
        .collect();
    let mut new_rules = 0usize;
    let mut updated_rules = 0usize;
    for r in incoming.user_rules.iter().chain(incoming.app_rules.iter()) {
        if existing_rule_ids.contains(r.id.as_str()) {
            updated_rules += 1;
        } else {
            new_rules += 1;
        }
    }

    let new_exceptions = incoming
        .user_exceptions
        .iter()
        .filter(|e| !current.is_exception(e))
        .count();

    // Simulate merged rule set for conflict detection (replacing matching IDs so updates aren't flagged as duplicates)
    let incoming_ids: HashSet<&str> = incoming
        .user_rules
        .iter()
        .chain(incoming.app_rules.iter())
        .map(|r| r.id.as_str())
        .collect();
    let mut merged_rules: Vec<CorrectionRule> = current
        .user_rules
        .iter()
        .chain(current.app_rules.iter())
        .filter(|r| !incoming_ids.contains(r.id.as_str()))
        .cloned()
        .collect();
    merged_rules.extend(incoming.user_rules.iter().cloned());
    merged_rules.extend(incoming.app_rules.iter().cloned());

    let conflict_report = detect_conflicts(&merged_rules, Some(&current.built_in_vocab));
    let mut warnings = Vec::new();
    if conflict_report.has_errors() {
        warnings.push(format!(
            "Incoming bundle introduces {} rule conflict error(s) that should be resolved.",
            conflict_report.error_count()
        ));
    }

    ImportPreview {
        schema_version: incoming.schema_version,
        will_update_settings: incoming.settings.is_some(),
        new_words_count: new_words,
        duplicate_words_count: dup_words,
        new_rules_count: new_rules,
        updated_rules_count: updated_rules,
        new_exceptions_count: new_exceptions,
        conflict_report,
        warnings,
    }
}
