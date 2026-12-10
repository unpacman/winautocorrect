//! Headless-testable state + logic for the Import / Export settings section.
//!
//! The egui layer only renders this model. All file/password handling lives here so
//! it can be unit-tested without a window:
//! - relative paths resolve inside the portable `Exports/` folder; absolute paths work;
//! - export never silently overwrites an existing file;
//! - import is always previewed first, and applying is blocked while there are
//!   unsaved staged settings (an import may replace settings);
//! - the password is optional, never echoed, and zeroized after every operation.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ac_service::AppService;
use ac_storage::{ExportScope, ImportPreview};
use zeroize::Zeroize;

/// Longest accepted path string (characters) in the GUI path field.
pub const MAX_PATH_CHARS: usize = 1024;

#[derive(Debug, Default)]
pub struct TransferPanel {
    pub path: String,
    /// Optional bundle password. Cleared + zeroized after every operation.
    pub password: String,
    pub include_settings: bool,
    pub include_user_words: bool,
    pub include_user_rules: bool,
    pub include_app_rules: bool,
    pub include_exceptions: bool,
    pub preview: Option<ImportPreview>,
    pub message: Option<String>,
    pub error: Option<String>,
}

impl TransferPanel {
    pub fn new() -> Self {
        Self {
            include_settings: true,
            include_user_words: true,
            include_user_rules: true,
            include_app_rules: true,
            include_exceptions: true,
            ..Self::default()
        }
    }

    fn scope(&self) -> ExportScope {
        ExportScope {
            include_settings: self.include_settings,
            include_user_words: self.include_user_words,
            include_user_rules: self.include_user_rules,
            include_app_rules: self.include_app_rules,
            include_exceptions: self.include_exceptions,
        }
    }

    fn resolve_path(&self, service: &AppService) -> Result<PathBuf, String> {
        let raw = self.path.trim();
        if raw.is_empty() {
            return Err("Enter a file name or path first.".into());
        }
        if raw.chars().count() > MAX_PATH_CHARS || raw.contains('\0') {
            return Err("Path is too long or contains invalid characters.".into());
        }
        let p = Path::new(raw);
        if p.is_absolute() {
            Ok(p.to_path_buf())
        } else {
            // Relative names stay inside the portable Exports folder; `..` is refused.
            if p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err("Relative paths may not contain '..'.".into());
            }
            Ok(service.paths.exports_dir.join(p))
        }
    }

    fn take_password(&mut self) -> Option<String> {
        let pw = if self.password.is_empty() {
            None
        } else {
            Some(self.password.clone())
        };
        self.password.zeroize();
        pw
    }

    fn fail(&mut self, msg: impl Into<String>) {
        self.error = Some(msg.into());
        self.message = None;
    }

    pub fn export(&mut self, service: &Arc<AppService>) {
        self.preview = None;
        let pw = self.take_password();
        let dest = match self.resolve_path(service) {
            Ok(p) => p,
            Err(e) => return self.fail(e),
        };
        let scope = self.scope();
        if !(scope.include_settings
            || scope.include_user_words
            || scope.include_user_rules
            || scope.include_app_rules
            || scope.include_exceptions)
        {
            return self.fail("Select at least one item to export.");
        }
        if dest.exists() {
            return self
                .fail("That file already exists. Choose a new name; nothing was overwritten.");
        }
        if let Some(parent) = dest.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                return self.fail(format!("Cannot create folder: {e}"));
            }
        }
        match service.export_bundle(&dest, scope, pw.as_deref()) {
            Ok(()) => {
                self.error = None;
                self.message = Some(format!(
                    "Exported{} to '{}'.",
                    if pw.is_some() { " (encrypted)" } else { "" },
                    dest.display()
                ));
            }
            Err(e) => self.fail(format!("Export failed: {e}")),
        }
    }

    pub fn preview_import(&mut self, service: &Arc<AppService>) {
        let pw = self.take_password();
        let src = match self.resolve_path(service) {
            Ok(p) => p,
            Err(e) => return self.fail(e),
        };
        match service.preview_import_file(&src, pw.as_deref()) {
            Ok(p) => {
                self.message = Some(format!(
                    "Preview: +{} words, +{} rules ({} updated), +{} exceptions, {} conflict error(s). Nothing has been changed yet.",
                    p.new_words_count,
                    p.new_rules_count,
                    p.updated_rules_count,
                    p.new_exceptions_count,
                    p.conflict_report.error_count()
                ));
                self.error = None;
                self.preview = Some(p);
            }
            Err(e) => {
                self.preview = None;
                self.fail(format!("Import preview failed: {e}"));
            }
        }
    }

    /// Applies the import. Returns `true` when the import changed state.
    /// The caller must refresh any staged settings afterwards.
    pub fn apply_import(&mut self, service: &Arc<AppService>, has_unsaved_changes: bool) -> bool {
        if self.preview.is_none() {
            self.fail("Run Preview first; apply is only available after a preview.");
            return false;
        }
        if has_unsaved_changes {
            self.fail("Apply or cancel your unsaved settings changes before importing.");
            return false;
        }
        let pw = self.take_password();
        let src = match self.resolve_path(service) {
            Ok(p) => p,
            Err(e) => {
                self.fail(e);
                return false;
            }
        };
        match service.apply_import_file(&src, pw.as_deref()) {
            Ok(p) => {
                self.message = Some(format!(
                    "Imported +{} words, +{} rules, +{} exceptions (a pre-import backup was created).",
                    p.new_words_count, p.new_rules_count, p.new_exceptions_count
                ));
                self.error = None;
                self.preview = None;
                true
            }
            Err(e) => {
                self.fail(format!("Import failed (nothing applied): {e}"));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ac_storage::PortablePaths;
    use tempfile::tempdir;

    fn svc() -> (tempfile::TempDir, Arc<AppService>) {
        let d = tempdir().expect("tempdir");
        let s = AppService::open(PortablePaths::from_root(d.path())).expect("open");
        (d, s)
    }

    #[test]
    fn export_then_preview_then_apply_roundtrip_with_password() {
        let (_d1, a) = svc();
        a.add_user_word("zorblax").expect("word");
        let mut p = TransferPanel::new();
        p.path = "bundle.json".into();
        p.password = "correct horse".into();
        p.export(&a);
        assert!(p.error.is_none(), "{:?}", p.error);
        assert!(p.password.is_empty(), "password must be cleared");
        assert!(a.paths.exports_dir.join("bundle.json").exists());

        let (_d2, b) = svc();
        let bundle = a.paths.exports_dir.join("bundle.json");
        let mut q = TransferPanel::new();
        q.path = bundle.display().to_string();
        // wrong password: preview fails cleanly, nothing changes
        q.password = "wrong".into();
        q.preview_import(&b);
        assert!(q.error.is_some() && q.preview.is_none());
        // apply without preview is refused
        assert!(!q.apply_import(&b, false));
        // right password
        q.password = "correct horse".into();
        q.preview_import(&b);
        assert!(q.preview.is_some(), "{:?}", q.error);
        // blocked while unsaved changes exist
        assert!(!q.apply_import(&b, true));
        q.password = "correct horse".into();
        assert!(q.apply_import(&b, false), "{:?}", q.error);
        assert!(b
            .engine
            .read()
            .dictionary
            .user_accepted_words
            .contains("zorblax"));
    }

    #[test]
    fn export_never_overwrites_and_rejects_bad_paths() {
        let (_d, a) = svc();
        let mut p = TransferPanel::new();
        p.path = "x.json".into();
        p.export(&a);
        assert!(p.error.is_none());
        let before = std::fs::read(a.paths.exports_dir.join("x.json")).expect("read");
        p.export(&a);
        assert!(p.error.as_deref().unwrap_or("").contains("already exists"));
        assert_eq!(
            before,
            std::fs::read(a.paths.exports_dir.join("x.json")).expect("read")
        );

        for bad in ["", "   ", "../escape.json", "a/../../b.json"] {
            let mut q = TransferPanel::new();
            q.path = bad.into();
            q.export(&a);
            assert!(q.error.is_some(), "path {bad:?} must be rejected");
        }
        let mut q = TransferPanel::new();
        q.path = "z".repeat(MAX_PATH_CHARS + 1);
        q.export(&a);
        assert!(q.error.is_some());

        let mut none = TransferPanel::new();
        none.include_settings = false;
        none.include_user_words = false;
        none.include_user_rules = false;
        none.include_app_rules = false;
        none.include_exceptions = false;
        none.path = "empty.json".into();
        none.export(&a);
        assert!(none.error.is_some());
    }

    #[test]
    fn error_text_never_contains_the_password() {
        let (_d, a) = svc();
        let mut p = TransferPanel::new();
        p.path = "enc.json".into();
        p.password = "S3cretPassw0rd!".into();
        p.export(&a);
        let mut q = TransferPanel::new();
        q.path = a.paths.exports_dir.join("enc.json").display().to_string();
        q.password = "Tr1ckyWrongPw".into();
        q.preview_import(&a);
        let shown = format!("{:?}{:?}", q.error, q.message);
        assert!(!shown.contains("Tr1ckyWrongPw") && !shown.contains("S3cretPassw0rd!"));
    }
}
