//! Versioned application configuration schema and strict validator.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

use ac_core::EnginePolicy;

use crate::atomic::{atomic_write, read_bounded};
use crate::error::{StorageError, StorageResult};

pub const CURRENT_CONFIG_SCHEMA: u32 = 1;
pub const MAX_CONFIG_BYTES: usize = 2 * 1024 * 1024; // 2 MiB hard cap

/// Application compatibility behavior override per executable or category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppCompatMode {
    Full,
    Conservative,
    Disabled,
}

/// Tray icon left-click behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum TrayLeftClickAction {
    #[default]
    OpenSettings,
    ToggleEnabled,
    OpenLaboratory,
}

/// Appearance theme selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// Top-level persisted `settings.json` schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub schema_version: u32,
    pub general: GeneralConfig,
    pub engine: EnginePolicy,
    pub compatibility: CompatibilityConfig,
    pub shortcuts: ShortcutsConfig,
    pub appearance: AppearanceConfig,
    pub startup: StartupConfig,
    pub mcp: McpConfig,
    pub diagnostics: DiagnosticsConfig,
    pub backups: BackupConfig,
    pub replacement: ReplacementConfig,
    /// Dictionary memory / resource management (everything OFF by default).
    #[serde(default)]
    pub resources: ResourceConfig,
    /// Learning from deliberately retained spellings (OFF by default; local-only).
    #[serde(default)]
    pub learning: LearningConfig,
    /// Online dictionary updates (OFF by default; no network without explicit action).
    #[serde(default)]
    pub updates: UpdateConfig,
    /// Codes of individual dictionary packs the user switched OFF (any pack, shipped or optional:
    /// `en-US`, `en-US-rules`, `en-US-tech`, `en-US-msp`, `hi-Latn`, `hi-Latn-ext`,
    /// `hi-Latn-ambig`, ...). Every pack is ON by default and toggles independently of the others.
    /// (`disabled_optional_packs` is the name used by earlier builds.)
    #[serde(default, alias = "disabled_optional_packs")]
    pub disabled_packs: Vec<String>,
    /// Languages switched OFF as a whole (for example `hi-Latn`): the master switch that turns off
    /// every pack of that language at once, without touching any other language.
    #[serde(default)]
    pub disabled_languages: Vec<String>,
    /// Optional integrations with other programs (everything OFF by default).
    #[serde(default)]
    pub integrations: IntegrationsConfig,
}

/// Optional integrations. Each switch is independent and OFF by default; when off, nothing of the
/// integration is started (no thread, no pipe, no listener).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntegrationsConfig {
    /// AutoHotkey control channel: a local named pipe, current Windows user only, that lets AHK
    /// scripts turn autocorrect on/off, undo, pause the current app, open Settings or quit.
    /// It never exposes typed text. See docs/AUTOHOTKEY.md.
    pub ahk_enabled: bool,
}

/// Dictionary memory management. All switches default to OFF.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceConfig {
    /// Keep every dictionary shard decoded in RAM for the fastest lookups.
    pub load_full_dictionary_in_ram: bool,
    /// Gradually shrink dictionary caches when system memory use crosses the threshold, and
    /// restore them (reversibly) when pressure ends. Learned user data is never dropped.
    pub auto_scale_down: bool,
    /// System memory-used percentage that triggers scale-down (30..=95; suggested 75).
    pub memory_threshold_percent: u8,
    /// Smallest per-pack cache (KiB) scale-down may reach (64..=65536).
    pub min_cache_kib: u32,
}

impl Default for ResourceConfig {
    fn default() -> Self {
        Self {
            load_full_dictionary_in_ram: false,
            auto_scale_down: false,
            memory_threshold_percent: 75,
            min_cache_kib: 512,
        }
    }
}

/// Learning from spellings the user deliberately keeps. Stores only single words locally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningConfig {
    /// When the user undoes the same correction this many times, keep that spelling forever.
    pub learn_from_undo: bool,
    /// Number of undos of the same word before it is added to the personal dictionary (2..=10).
    pub undo_learn_threshold: u8,
    /// Keep anonymous local counters (corrections made / undone). Never contains text.
    pub usage_statistics: bool,
}

impl Default for LearningConfig {
    fn default() -> Self {
        Self {
            learn_from_undo: false,
            undo_learn_threshold: 2,
            usage_statistics: false,
        }
    }
}

/// Online dictionary updates. The app never touches the network unless the user runs a manual
/// update or enables the monthly automatic check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateConfig {
    /// Check once a month, only while the machine is idle. Independent of manual updates.
    pub auto_update_enabled: bool,
    /// HTTPS URL of the signed update manifest. Empty = updates not configured.
    pub manifest_url: String,
    /// Base64 Ed25519 public keys allowed to sign update manifests.
    pub trusted_public_keys: Vec<String>,
    /// Days between automatic checks (7..=90).
    pub check_interval_days: u16,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            auto_update_enabled: false,
            manifest_url: String::new(),
            trusted_public_keys: Vec::new(),
            check_interval_days: 30,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralConfig {
    pub enabled: bool,
    pub portable_mode: bool,
    pub first_run_prompt_completed: bool,
    pub tray_left_click: TrayLeftClickAction,
    pub active_language: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityConfig {
    /// true = completely off in code editors/IDEs (Notepad++ included); false (default) =
    /// careful mode there: explicit rules and only the most certain dictionary fixes.
    pub disable_in_ides: bool,
    /// One-time upgrade marker: settings written before careful mode became the default had
    /// `disable_in_ides: true` as the old default; they are moved to careful mode once.
    #[serde(default)]
    pub careful_ide_default_applied: bool,
    pub disable_in_terminals: bool,
    pub disable_in_fullscreen_games: bool,
    pub rdp_vm_mode: AppCompatMode,
    /// User-defined executable overrides (lowercase exe name -> mode).
    pub exe_overrides: HashMap<String, AppCompatMode>,
    /// Additional user-excluded executable names.
    pub excluded_exes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutsConfig {
    pub toggle_enabled: String,
    pub pause_current_app: String,
    pub undo_last_correction: String,
    pub open_settings: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppearanceConfig {
    pub theme: ThemeMode,
    pub font_scale: f32,
    pub show_tooltips: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartupConfig {
    pub start_with_windows: bool,
    pub last_known_exe_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpConfig {
    /// Always false by default; zero runtime footprint when disabled.
    pub enabled: bool,
    /// One-shot mode: automatically shuts down when the session completes.
    pub one_shot: bool,
    /// Loopback bind port (0 = ephemeral OS port).
    pub loopback_port: u16,
    /// Maximum single MCP request body size in bytes.
    pub max_request_bytes: usize,
    /// Rolling backups kept for changes made through the MCP server (1..=50). Before EVERY
    /// modification an agent makes, a backup is taken; the oldest beyond this limit is deleted.
    #[serde(default = "default_mcp_backups_to_keep")]
    pub backups_to_keep: usize,
}

fn default_mcp_backups_to_keep() -> usize {
    4
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsConfig {
    /// Disabled by default per privacy invariant.
    pub enabled: bool,
    pub max_events: usize,
    pub retention_days: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupConfig {
    pub auto_backup_before_changes: bool,
    pub max_rotated_backups: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacementConfig {
    /// Prefer Unicode SendInput over clipboard fallback.
    pub prefer_unicode_send_input: bool,
    /// Allow guarded clipboard fallback when SendInput is not suitable.
    pub allow_clipboard_fallback: bool,
    /// Max clipboard size (bytes) eligible for save/restore fallback.
    pub max_clipboard_backup_bytes: usize,
    /// Max staleness window (ms) between trigger keystroke and replacement commit.
    pub max_decision_age_ms: u64,
    /// Hold back keys typed while a word is being checked and fixed, then replay them in order
    /// (AutoCorrect2's InputBuffer idea). Fast typists then never lose a fix, and keys are never
    /// mixed into a correction. Waits at most a fraction of a second.
    #[serde(default = "default_hold_keys")]
    pub hold_keys_during_fix: bool,
}

fn default_hold_keys() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_CONFIG_SCHEMA,
            general: GeneralConfig {
                enabled: true,
                portable_mode: true,
                first_run_prompt_completed: false,
                tray_left_click: TrayLeftClickAction::OpenSettings,
                active_language: "en-US".to_string(),
            },
            engine: EnginePolicy::default(),
            resources: ResourceConfig::default(),
            learning: LearningConfig::default(),
            updates: UpdateConfig::default(),
            disabled_packs: Vec::new(),
            disabled_languages: Vec::new(),
            integrations: IntegrationsConfig::default(),
            compatibility: CompatibilityConfig {
                disable_in_ides: false,
                careful_ide_default_applied: true,
                disable_in_terminals: true,
                disable_in_fullscreen_games: true,
                rdp_vm_mode: AppCompatMode::Disabled,
                exe_overrides: HashMap::new(),
                excluded_exes: Vec::new(),
            },
            shortcuts: ShortcutsConfig {
                toggle_enabled: "Ctrl+Alt+Shift+A".to_string(),
                pause_current_app: "Ctrl+Alt+Shift+P".to_string(),
                undo_last_correction: "Ctrl+Alt+Shift+Z".to_string(),
                open_settings: "Ctrl+Alt+Shift+S".to_string(),
            },
            appearance: AppearanceConfig {
                theme: ThemeMode::System,
                font_scale: 1.0,
                show_tooltips: true,
            },
            startup: StartupConfig {
                start_with_windows: false,
                last_known_exe_path: None,
            },
            mcp: McpConfig {
                enabled: false,
                one_shot: true,
                loopback_port: 0,
                max_request_bytes: 512 * 1024,
                backups_to_keep: 4,
            },
            diagnostics: DiagnosticsConfig {
                enabled: false,
                max_events: 500,
                retention_days: 7,
            },
            backups: BackupConfig {
                auto_backup_before_changes: true,
                max_rotated_backups: 10,
            },
            replacement: ReplacementConfig {
                prefer_unicode_send_input: true,
                allow_clipboard_fallback: false,
                max_clipboard_backup_bytes: 1024 * 1024,
                max_decision_age_ms: 250,
                hold_keys_during_fix: true,
            },
        }
    }
}

impl AppConfig {
    /// Strictly validates all invariants and resource limits before committing.
    pub fn validate(&self) -> StorageResult<()> {
        if self.schema_version == 0 || self.schema_version > CURRENT_CONFIG_SCHEMA {
            return Err(StorageError::UnsupportedSchemaVersion {
                found: self.schema_version,
                supported: CURRENT_CONFIG_SCHEMA,
            });
        }
        if !(0.5..=1.0).contains(&self.engine.high_confidence_threshold) {
            return Err(StorageError::Validation(
                "high_confidence_threshold must be within [0.5, 1.0]".into(),
            ));
        }
        if !(0.1..=self.engine.high_confidence_threshold)
            .contains(&self.engine.moderate_confidence_threshold)
        {
            return Err(StorageError::Validation(
                "moderate_confidence_threshold must be within [0.1, high_confidence_threshold]"
                    .into(),
            ));
        }
        if !(0.0..=0.5).contains(&self.engine.ambiguity_margin) {
            return Err(StorageError::Validation(
                "ambiguity_margin must be within [0.0, 0.5]".into(),
            ));
        }
        if !(30..=95).contains(&self.resources.memory_threshold_percent) {
            return Err(StorageError::Validation(
                "resources.memory_threshold_percent must be within [30, 95]".into(),
            ));
        }
        if !(64..=65_536).contains(&self.resources.min_cache_kib) {
            return Err(StorageError::Validation(
                "resources.min_cache_kib must be within [64, 65536]".into(),
            ));
        }
        if !(2..=10).contains(&self.learning.undo_learn_threshold) {
            return Err(StorageError::Validation(
                "learning.undo_learn_threshold must be within [2, 10]".into(),
            ));
        }
        if !(7..=90).contains(&self.updates.check_interval_days) {
            return Err(StorageError::Validation(
                "updates.check_interval_days must be within [7, 90]".into(),
            ));
        }
        for (name, list) in [
            ("disabled_packs", &self.disabled_packs),
            ("disabled_languages", &self.disabled_languages),
        ] {
            if list.len() > 16
                || list.iter().any(|c| {
                    c.is_empty()
                        || c.len() > 16
                        || !c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
                })
            {
                return Err(StorageError::Validation(format!(
                    "{name} must be at most 16 short language codes"
                )));
            }
        }
        if !(1..=50).contains(&self.mcp.backups_to_keep) {
            return Err(StorageError::Validation(
                "mcp.backups_to_keep must be within [1, 50]".into(),
            ));
        }
        if self.updates.manifest_url.len() > 2048 || self.updates.trusted_public_keys.len() > 8 {
            return Err(StorageError::Validation(
                "updates.manifest_url / trusted_public_keys exceed their limits".into(),
            ));
        }
        if self.engine.max_fuzzy_distance == 0 || self.engine.max_fuzzy_distance > 2 {
            return Err(StorageError::Validation(
                "max_fuzzy_distance must be 1 or 2".into(),
            ));
        }
        if self.engine.min_fuzzy_word_len < 3 || self.engine.min_fuzzy_word_len > 12 {
            return Err(StorageError::Validation(
                "min_fuzzy_word_len must be between 3 and 12".into(),
            ));
        }
        let sc = &self.shortcuts;
        crate::shortcuts::validate_hotkeys([
            ("toggle_enabled", sc.toggle_enabled.as_str()),
            ("pause_current_app", sc.pause_current_app.as_str()),
            ("undo_last_correction", sc.undo_last_correction.as_str()),
            ("open_settings", sc.open_settings.as_str()),
        ])
        .map_err(StorageError::Validation)?;
        let comp = &self.compatibility;
        if comp.excluded_exes.len() > 256 || comp.exe_overrides.len() > 256 {
            return Err(StorageError::Validation(
                "compatibility: at most 256 excluded programs and 256 per-program settings".into(),
            ));
        }
        for exe in comp.excluded_exes.iter().chain(comp.exe_overrides.keys()) {
            if !is_valid_exe_name(exe) {
                return Err(StorageError::Validation(format!(
                    "compatibility: '{exe}' is not a program file name (e.g. notepad.exe)"
                )));
            }
        }
        if !(0.75..=2.5).contains(&self.appearance.font_scale) {
            return Err(StorageError::Validation(
                "font_scale must be within [0.75, 2.5]".into(),
            ));
        }
        if self.diagnostics.max_events == 0 || self.diagnostics.max_events > 10_000 {
            return Err(StorageError::Validation(
                "diagnostics.max_events must be within [1, 10000]".into(),
            ));
        }
        if self.backups.max_rotated_backups == 0 || self.backups.max_rotated_backups > 100 {
            return Err(StorageError::Validation(
                "backups.max_rotated_backups must be within [1, 100]".into(),
            ));
        }
        if self.mcp.max_request_bytes < 1024 || self.mcp.max_request_bytes > 8 * 1024 * 1024 {
            return Err(StorageError::Validation(
                "mcp.max_request_bytes must be within [1 KiB, 8 MiB]".into(),
            ));
        }
        if self.replacement.max_decision_age_ms < 20 || self.replacement.max_decision_age_ms > 2000
        {
            return Err(StorageError::Validation(
                "replacement.max_decision_age_ms must be within [20, 2000]".into(),
            ));
        }
        Ok(())
    }

    /// Upgrades values written by older versions that are no longer accepted.
    /// Ctrl+Alt+Z (the old undo default, never registered by older builds) is AltGr+Z on
    /// Polish and other layouts, so it becomes Ctrl+Alt+Shift+Z.
    pub fn migrate_legacy_values(&mut self) {
        // 2026-12-12 (owner's decision): code editors, Notepad++ included, default to careful
        // mode instead of off. Older settings files carry the old default `true`; flip it once.
        // A user who switches them off again afterwards keeps that choice.
        if !self.compatibility.careful_ide_default_applied {
            self.compatibility.disable_in_ides = false;
            self.compatibility.careful_ide_default_applied = true;
        }
        if self
            .shortcuts
            .undo_last_correction
            .replace(' ', "")
            .eq_ignore_ascii_case("ctrl+alt+z")
        {
            self.shortcuts.undo_last_correction = "Ctrl+Alt+Shift+Z".to_string();
        }
        let norm = |s: &str| s.trim().to_ascii_lowercase();
        self.compatibility.excluded_exes = {
            let mut v: Vec<String> = self
                .compatibility
                .excluded_exes
                .iter()
                .map(|e| norm(e))
                .collect();
            v.sort();
            v.dedup();
            v
        };
        self.compatibility.exe_overrides = self
            .compatibility
            .exe_overrides
            .drain()
            .map(|(k, v)| (norm(&k), v))
            .collect();
    }

    pub fn load_from_path(path: &Path) -> StorageResult<Self> {
        let bytes = read_bounded(path, MAX_CONFIG_BYTES)?;
        let mut cfg: Self = serde_json::from_slice(&bytes)
            .map_err(|e| StorageError::Parse(format!("Invalid settings.json: {}", e)))?;
        cfg.migrate_legacy_values();
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn save_to_path(&self, path: &Path) -> StorageResult<()> {
        self.validate()?;
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| StorageError::Parse(format!("Failed to serialize config: {}", e)))?;
        atomic_write(path, &json)
    }
}

/// A bare program file name such as `notepad.exe` (no folders, no wildcards).
pub fn is_valid_exe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && name == name.trim()
        && !name.chars().any(|c| {
            matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
        })
}

#[cfg(test)]
mod careful_ide_default_tests {
    use super::*;

    #[test]
    fn old_settings_move_code_editors_to_careful_mode_once() {
        let mut old = serde_json::to_value(AppConfig::default()).unwrap();
        old["compatibility"]["disable_in_ides"] = serde_json::json!(true);
        old["compatibility"]
            .as_object_mut()
            .unwrap()
            .remove("careful_ide_default_applied");
        let mut cfg: AppConfig = serde_json::from_value(old).unwrap();
        cfg.migrate_legacy_values();
        assert!(!cfg.compatibility.disable_in_ides);
        assert!(cfg.compatibility.careful_ide_default_applied);
        // A later deliberate choice to switch them off again is kept.
        cfg.compatibility.disable_in_ides = true;
        cfg.migrate_legacy_values();
        assert!(cfg.compatibility.disable_in_ides);
    }
}
