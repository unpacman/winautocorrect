//! Portable-first directory layout and strict path-traversal protection.
//!
//! All mutable user data resides in clean, human-readable subdirectories
//! adjacent to the executable. Portable mode NEVER silently falls back to
//! `%APPDATA%` or `%PROGRAMDATA%`.

use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::{StorageError, StorageResult};

/// Windows reserved device filenames that must be rejected in untrusted paths.
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Canonical portable directory tree rooted adjacent to `AutoCorrect.exe`.
#[derive(Debug, Clone)]
pub struct PortablePaths {
    pub root: PathBuf,
    pub config_dir: PathBuf,
    pub profiles_dir: PathBuf,
    pub dictionaries_dir: PathBuf,
    pub dict_builtin_dir: PathBuf,
    pub dict_user_dir: PathBuf,
    pub dict_languages_dir: PathBuf,
    pub dict_exceptions_dir: PathBuf,
    pub data_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub exports_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub diagnostics_dir: PathBuf,
    pub licenses_dir: PathBuf,
}

impl PortablePaths {
    /// Constructs the portable layout under `root` (typically the executable's directory).
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let config_dir = root.join("Config");
        let profiles_dir = config_dir.join("profiles");
        let dictionaries_dir = root.join("Dictionaries");
        let dict_builtin_dir = dictionaries_dir.join("BuiltIn");
        let dict_user_dir = dictionaries_dir.join("User");
        let dict_languages_dir = dictionaries_dir.join("Languages");
        let dict_exceptions_dir = dictionaries_dir.join("Exceptions");
        let data_dir = root.join("Data");
        let backups_dir = root.join("Backups");
        let exports_dir = root.join("Exports");
        let logs_dir = root.join("Logs");
        let diagnostics_dir = root.join("Diagnostics");
        let licenses_dir = root.join("LICENSES");

        Self {
            root,
            config_dir,
            profiles_dir,
            dictionaries_dir,
            dict_builtin_dir,
            dict_user_dir,
            dict_languages_dir,
            dict_exceptions_dir,
            data_dir,
            backups_dir,
            exports_dir,
            logs_dir,
            diagnostics_dir,
            licenses_dir,
        }
    }

    /// Resolves the directory containing the currently running executable.
    pub fn adjacent_to_current_exe() -> StorageResult<Self> {
        let exe = std::env::current_exe().map_err(|e| StorageError::Io {
            path: PathBuf::from("<current_exe>"),
            source: e,
        })?;
        let parent = exe
            .parent()
            .ok_or_else(|| StorageError::UnsafePath("Executable has no parent directory".into()))?;
        Ok(Self::from_root(parent.to_path_buf()))
    }

    /// Creates only the essential directories needed for V1 operation and verifies writability.
    pub fn ensure_initialized(&self) -> StorageResult<()> {
        let dirs = [
            &self.config_dir,
            &self.dict_user_dir,
            &self.dict_exceptions_dir,
            &self.backups_dir,
            &self.exports_dir,
            &self.diagnostics_dir,
        ];
        for dir in dirs {
            fs::create_dir_all(dir).map_err(|e| StorageError::Io {
                path: dir.clone(),
                source: e,
            })?;
        }
        self.check_writable()
    }

    /// Probes whether the portable root/config directory is writable without
    /// leaving behind temporary probe files.
    pub fn check_writable(&self) -> StorageResult<()> {
        let probe = self.config_dir.join(".write_probe.tmp");
        match fs::write(&probe, b"ok") {
            Ok(()) => {
                let _ = fs::remove_file(&probe);
                Ok(())
            }
            Err(_) => Err(StorageError::DirectoryNotWritable(self.config_dir.clone())),
        }
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    pub fn user_words_file(&self) -> PathBuf {
        self.dict_user_dir.join("words.json")
    }

    pub fn user_rules_file(&self) -> PathBuf {
        self.dict_user_dir.join("rules.json")
    }

    pub fn app_rules_file(&self) -> PathBuf {
        self.dict_user_dir.join("app_rules.json")
    }

    /// State file of the signed dictionary updater (which updated pack revision is active).
    pub fn update_state_file(&self) -> PathBuf {
        self.root
            .join("Dictionaries")
            .join("Updates")
            .join("state.json")
    }

    pub fn user_exceptions_file(&self) -> PathBuf {
        self.dict_exceptions_dir.join("exceptions.json")
    }

    pub fn diagnostics_file(&self) -> PathBuf {
        self.diagnostics_dir.join("events.jsonl")
    }
}

/// Safely joins an untrusted relative path onto `base`, rejecting path traversal
/// (`..`), absolute paths, drive prefixes, NUL bytes, and Windows reserved device names.
pub fn safe_join(base: &Path, untrusted_rel: &str) -> StorageResult<PathBuf> {
    if untrusted_rel.is_empty() || untrusted_rel.contains('\0') {
        return Err(StorageError::UnsafePath(untrusted_rel.to_string()));
    }
    // Reject backslashes pretending to traverse or UNC paths
    if untrusted_rel.starts_with("\\\\") || untrusted_rel.contains(':') {
        return Err(StorageError::UnsafePath(untrusted_rel.to_string()));
    }

    let normalized = untrusted_rel.replace('\\', "/");
    let rel_path = Path::new(&normalized);
    let mut result = base.to_path_buf();
    let mut pushed_any = false;

    for comp in rel_path.components() {
        match comp {
            Component::Normal(os_str) => {
                let s = os_str.to_string_lossy();
                // Reject control chars, invalid Windows filename chars, and trailing dots/spaces
                if s.chars()
                    .any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
                    || s.ends_with('.')
                    || s.ends_with(' ')
                {
                    return Err(StorageError::UnsafePath(untrusted_rel.to_string()));
                }
                let stem = s
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .trim_end_matches(' ')
                    .to_ascii_uppercase();
                if WINDOWS_RESERVED_NAMES.contains(&stem.as_str()) {
                    return Err(StorageError::UnsafePath(untrusted_rel.to_string()));
                }
                result.push(os_str);
                pushed_any = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(StorageError::UnsafePath(untrusted_rel.to_string()));
            }
        }
    }

    if !pushed_any {
        return Err(StorageError::UnsafePath(untrusted_rel.to_string()));
    }

    Ok(result)
}
