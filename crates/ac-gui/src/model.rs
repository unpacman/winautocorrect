//! Headless-testable GUI state model: staged transactional settings,
//! unsaved-change tracking, section reset, destructive-action confirmation,
//! and Correction Laboratory state.

use std::sync::Arc;

use ac_core::LabAnalysis;
use ac_service::{AppService, ServiceResult};
use ac_storage::AppConfig;

/// The 15 logical settings sections from the specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsSection {
    General,
    Autocorrection,
    Dictionary,
    Languages,
    Suggestions,
    AppExclusions,
    Shortcuts,
    LearningPersonalization,
    Appearance,
    StartupPortability,
    ImportExport,
    Backups,
    AiMcp,
    Diagnostics,
    Advanced,
    About,
}

impl SettingsSection {
    /// Parses the stable CLI/tray names used by `AutoCorrect settings --section <name>`.
    pub fn from_cli_name(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "general" => Self::General,
            "autocorrection" => Self::Autocorrection,
            "dictionary" | "lab" => Self::Dictionary,
            "languages" => Self::Languages,
            "suggestions" => Self::Suggestions,
            "exclusions" | "apps" => Self::AppExclusions,
            "shortcuts" => Self::Shortcuts,
            "learning" => Self::LearningPersonalization,
            "appearance" => Self::Appearance,
            "startup" => Self::StartupPortability,
            "import-export" | "importexport" => Self::ImportExport,
            "backups" | "backup" => Self::Backups,
            "mcp" | "ai" => Self::AiMcp,
            "diagnostics" => Self::Diagnostics,
            "advanced" => Self::Advanced,
            "about" => Self::About,
            _ => return None,
        })
    }

    pub const ALL: &'static [SettingsSection] = &[
        Self::General,
        Self::Autocorrection,
        Self::Dictionary,
        Self::Languages,
        Self::Suggestions,
        Self::AppExclusions,
        Self::Shortcuts,
        Self::LearningPersonalization,
        Self::Appearance,
        Self::StartupPortability,
        Self::ImportExport,
        Self::Backups,
        Self::AiMcp,
        Self::Diagnostics,
        Self::Advanced,
        Self::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Autocorrection => "Autocorrection",
            Self::Dictionary => "Dictionary & Lab",
            Self::Languages => "Languages & Updates",
            Self::Suggestions => "Suggestions",
            Self::AppExclusions => "App Exclusions",
            Self::Shortcuts => "Shortcuts",
            Self::LearningPersonalization => "Learning & Personal Dictionary",
            Self::Appearance => "Appearance",
            Self::StartupPortability => "Startup & Portability",
            Self::ImportExport => "Import / Export",
            Self::Backups => "Backups & Restore",
            Self::AiMcp => "AI / MCP",
            Self::Diagnostics => "Diagnostics",
            Self::Advanced => "Advanced",
            Self::About => "About",
        }
    }
}

/// Staged transactional configuration model powering the GUI.
/// Changes are NEVER committed until `apply()` succeeds; failed validation
/// preserves the prior committed configuration intact.
#[derive(Debug, Clone)]
pub struct StagedSettingsModel {
    pub active_section: SettingsSection,
    pub committed: AppConfig,
    pub draft: AppConfig,
    pub status_banner: Option<String>,
    pub error_banner: Option<String>,
    pub confirm_restore_defaults: bool,
    pub first_run_prompt_visible: bool,
    // Correction Laboratory state
    pub lab_input: String,
    pub lab_app_exe: String,
    pub lab_result: Option<LabAnalysis>,
}

impl StagedSettingsModel {
    pub fn from_config(cfg: AppConfig) -> Self {
        let show_first_run = !cfg.general.first_run_prompt_completed;
        Self {
            active_section: SettingsSection::General,
            committed: cfg.clone(),
            draft: cfg,
            status_banner: None,
            error_banner: None,
            confirm_restore_defaults: false,
            first_run_prompt_visible: show_first_run,
            lab_input: "THis is teh recieve test for https://example.com/teh and sign vs runnign."
                .into(),
            lab_app_exe: "notepad.exe".into(),
            lab_result: None,
        }
    }

    /// True if staged `draft` differs from `committed`.
    pub fn has_unsaved_changes(&self) -> bool {
        self.draft != self.committed
    }

    /// Discards all staged edits and reverts `draft` to `committed`.
    pub fn cancel(&mut self) {
        self.draft = self.committed.clone();
        self.error_banner = None;
        self.status_banner = Some("Staged changes discarded.".into());
    }

    /// Resets only the currently active section back to factory defaults (still staged until Apply).
    pub fn reset_active_section(&mut self) {
        let def = AppConfig::default();
        match self.active_section {
            SettingsSection::General => {
                // Resetting must not bring the first-run welcome prompt back.
                let done = self.draft.general.first_run_prompt_completed;
                self.draft.general = def.general;
                self.draft.general.first_run_prompt_completed = done;
            }
            SettingsSection::LearningPersonalization => self.draft.learning = def.learning,
            SettingsSection::Autocorrection => {
                self.draft.engine.enable_fuzzy_matching = def.engine.enable_fuzzy_matching;
                self.draft.engine.high_confidence_threshold = def.engine.high_confidence_threshold;
                self.draft.engine.moderate_confidence_threshold =
                    def.engine.moderate_confidence_threshold;
                self.draft.engine.ambiguity_margin = def.engine.ambiguity_margin;
                self.draft.engine.improvements = def.engine.improvements;
            }
            SettingsSection::Suggestions => {
                self.draft.engine.suggestions_enabled = def.engine.suggestions_enabled;
            }
            SettingsSection::AppExclusions => self.draft.compatibility = def.compatibility,
            SettingsSection::Shortcuts => self.draft.shortcuts = def.shortcuts,
            SettingsSection::Appearance => self.draft.appearance = def.appearance,
            SettingsSection::StartupPortability => self.draft.startup = def.startup,
            SettingsSection::AiMcp => self.draft.mcp = def.mcp,
            SettingsSection::Diagnostics => self.draft.diagnostics = def.diagnostics,
            SettingsSection::Advanced => {
                self.draft.resources = def.resources;
                self.draft.replacement = def.replacement;
                self.draft.backups = def.backups;
                self.draft.integrations = def.integrations;
            }
            _ => {}
        }
        self.status_banner = Some(format!(
            "Reset '{}' section to defaults (click Apply to commit).",
            self.active_section.label()
        ));
    }

    /// Restores full factory defaults into `draft` (requires explicit confirmation first).
    pub fn restore_all_defaults(&mut self) {
        self.draft = AppConfig::default();
        self.draft.general.first_run_prompt_completed = true;
        self.confirm_restore_defaults = false;
        self.status_banner =
            Some("Restored all defaults into staged draft (click Apply to commit).".into());
    }

    /// Validates and transactionally commits `draft` through `AppService`.
    pub fn apply(&mut self, service: &Arc<AppService>) -> ServiceResult<()> {
        match service.apply_config(self.draft.clone()) {
            Ok(()) => {
                self.committed = self.draft.clone();
                self.error_banner = None;
                self.status_banner = Some("Settings validated and applied.".into());
                Ok(())
            }
            Err(e) => {
                self.error_banner =
                    Some(format!("Apply failed (previous config preserved): {}", e));
                Err(e)
            }
        }
    }

    /// Evaluates the Correction Laboratory input using the live engine.
    pub fn run_laboratory(&mut self, service: &Arc<AppService>) {
        let app = if self.lab_app_exe.trim().is_empty() {
            None
        } else {
            Some(self.lab_app_exe.trim())
        };
        self.lab_result = Some(service.analyze_lab_text(&self.lab_input, app));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ac_storage::PortablePaths;
    use tempfile::tempdir;

    #[test]
    fn staged_apply_cancel_and_validation_preserve_working_config() {
        let dir = tempdir().expect("tempdir");
        let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");
        let mut model = StagedSettingsModel::from_config(svc.config.read().clone());

        assert!(!model.has_unsaved_changes());
        model.draft.engine.suggestions_enabled = true;
        assert!(model.has_unsaved_changes());

        // Cancel reverts cleanly
        model.cancel();
        assert!(!model.has_unsaved_changes());
        assert!(!model.draft.engine.suggestions_enabled);

        // Invalid threshold fails Apply and preserves previous committed config
        model.draft.engine.high_confidence_threshold = 9.9;
        assert!(model.apply(&svc).is_err());
        assert!(model.error_banner.is_some());
        assert_eq!(
            svc.config.read().engine.high_confidence_threshold,
            AppConfig::default().engine.high_confidence_threshold
        );

        // Valid change commits cleanly
        model.cancel();
        model.draft.engine.suggestions_enabled = true;
        model.apply(&svc).expect("apply");
        assert!(!model.has_unsaved_changes());
        assert!(svc.config.read().engine.suggestions_enabled);
    }

    #[test]
    fn ahk_switch_stages_applies_cancels_and_resets_on_its_own() {
        let dir = tempdir().expect("tempdir");
        let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");
        let mut model = StagedSettingsModel::from_config(svc.config.read().clone());
        assert!(!model.draft.integrations.ahk_enabled, "off by default");

        model.draft.integrations.ahk_enabled = true;
        assert!(model.has_unsaved_changes());
        model.cancel();
        assert!(!model.draft.integrations.ahk_enabled);

        model.draft.integrations.ahk_enabled = true;
        model.apply(&svc).expect("apply");
        assert!(svc.config.read().integrations.ahk_enabled);
        let mut expected = AppConfig::default();
        expected.integrations.ahk_enabled = true;
        expected.general.first_run_prompt_completed =
            svc.config.read().general.first_run_prompt_completed;
        assert_eq!(*svc.config.read(), expected, "nothing else changed");

        // Resetting another section leaves the switch alone; resetting Advanced turns it off.
        model.active_section = SettingsSection::Languages;
        model.reset_active_section();
        assert!(model.draft.integrations.ahk_enabled);
        model.active_section = SettingsSection::Advanced;
        model.reset_active_section();
        assert!(!model.draft.integrations.ahk_enabled);
        model.apply(&svc).expect("apply");
        assert!(!svc.config.read().integrations.ahk_enabled);
    }
}
