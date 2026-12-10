//! Automatic pre-change backups, rotation, manual restore points, and atomic recovery.

use serde::{Deserialize, Serialize};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::atomic::{atomic_write, read_bounded};
use crate::error::{StorageError, StorageResult};
use crate::portable::{safe_join, PortablePaths};

const MAX_BACKUP_FILE_BYTES: usize = 8 * 1024 * 1024;

/// Metadata describing a single backup snapshot stored under `Backups/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupManifest {
    pub id: String,
    pub label: String,
    pub created_unix_secs: u64,
    pub manual: bool,
    pub files: Vec<String>,
    /// Tracked files that did NOT exist when the backup was taken. Restoring deletes them so the
    /// restore returns to exactly that state (older backups lack this field: nothing is deleted).
    #[serde(default)]
    pub absent: Vec<String>,
}

/// Manages snapshot creation, rotation, listing, and atomic restoration.
#[derive(Debug, Clone)]
pub struct BackupManager {
    paths: PortablePaths,
    max_rotated: usize,
}

impl BackupManager {
    pub fn new(paths: PortablePaths, max_rotated: usize) -> Self {
        Self {
            paths,
            max_rotated: max_rotated.max(1),
        }
    }

    /// Creates a backup snapshot of settings and user dictionaries.
    pub fn create_backup(&self, label: &str, manual: bool) -> StorageResult<BackupManifest> {
        fs::create_dir_all(&self.paths.backups_dir).map_err(|e| StorageError::Io {
            path: self.paths.backups_dir.clone(),
            source: e,
        })?;

        let dur = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let now = dur.as_secs();
        let nanos = dur.subsec_nanos();
        let prefix = if manual { "manual" } else { "auto" };
        let id = format!("{}_{}_{:09}", prefix, now, nanos);
        let snap_dir = safe_join(&self.paths.backups_dir, &id)?;
        fs::create_dir_all(&snap_dir).map_err(|e| StorageError::Io {
            path: snap_dir.clone(),
            source: e,
        })?;

        let tracked = [
            ("settings.json", self.paths.settings_file()),
            ("words.json", self.paths.user_words_file()),
            ("rules.json", self.paths.user_rules_file()),
            ("app_rules.json", self.paths.app_rules_file()),
            ("exceptions.json", self.paths.user_exceptions_file()),
            ("update_state.json", self.paths.update_state_file()),
        ];

        let mut saved_files = Vec::new();
        let mut absent_files = Vec::new();
        for (name, src_path) in tracked {
            if !src_path.exists() {
                absent_files.push(name.to_string());
            }
            if src_path.exists() {
                let bytes = read_bounded(&src_path, MAX_BACKUP_FILE_BYTES)?;
                let dst = snap_dir.join(name);
                atomic_write(&dst, &bytes)?;
                saved_files.push(name.to_string());
            }
        }

        let manifest = BackupManifest {
            id: id.clone(),
            label: label.to_string(),
            created_unix_secs: now,
            manual,
            files: saved_files,
            absent: absent_files,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| {
            StorageError::Parse(format!("Failed to serialize backup manifest: {}", e))
        })?;
        atomic_write(&snap_dir.join("manifest.json"), &manifest_bytes)?;

        if !manual {
            self.rotate_auto_backups()?;
        }

        Ok(manifest)
    }

    /// Lists all valid backups sorted newest-first.
    pub fn list_backups(&self) -> StorageResult<Vec<BackupManifest>> {
        if !self.paths.backups_dir.exists() {
            return Ok(Vec::new());
        }
        let mut manifests = Vec::new();
        let entries = fs::read_dir(&self.paths.backups_dir).map_err(|e| StorageError::Io {
            path: self.paths.backups_dir.clone(),
            source: e,
        })?;

        for entry in entries.flatten() {
            let mpath = entry.path().join("manifest.json");
            if mpath.is_file() {
                if let Ok(bytes) = read_bounded(&mpath, 256 * 1024) {
                    if let Ok(manifest) = serde_json::from_slice::<BackupManifest>(&bytes) {
                        manifests.push(manifest);
                    }
                }
            }
        }
        manifests.sort_by(|a, b| {
            b.created_unix_secs
                .cmp(&a.created_unix_secs)
                .then_with(|| b.id.cmp(&a.id))
        });
        Ok(manifests)
    }

    /// Atomically restores a backup by ID (creating a safety backup first).
    pub fn restore_backup(&self, backup_id: &str) -> StorageResult<BackupManifest> {
        let snap_dir = safe_join(&self.paths.backups_dir, backup_id)?;
        let mpath = snap_dir.join("manifest.json");
        if !mpath.is_file() {
            return Err(StorageError::BackupNotFound(backup_id.to_string()));
        }
        let manifest_bytes = read_bounded(&mpath, 256 * 1024)?;
        let manifest: BackupManifest = serde_json::from_slice(&manifest_bytes)
            .map_err(|e| StorageError::Parse(format!("Corrupt backup manifest: {}", e)))?;

        // Read all target backup payloads into memory BEFORE creating the safety snapshot,
        // preventing auto-backup rotation (e.g., max_rotated == 1) from deleting `snap_dir` mid-restore!
        let mut staged_payloads = Vec::new();
        for name in &manifest.files {
            let src = safe_join(&snap_dir, name)?;
            let target = match name.as_str() {
                "settings.json" => self.paths.settings_file(),
                "words.json" => self.paths.user_words_file(),
                "rules.json" => self.paths.user_rules_file(),
                "app_rules.json" => self.paths.app_rules_file(),
                "exceptions.json" => self.paths.user_exceptions_file(),
                "update_state.json" => self.paths.update_state_file(),
                _ => continue,
            };
            if src.is_file() {
                let bytes = read_bounded(&src, MAX_BACKUP_FILE_BYTES)?;
                staged_payloads.push((target, bytes));
            }
        }

        // Safety snapshot before overwriting live state
        let _ = self.create_backup("pre_restore_safety", false);

        for (target, bytes) in staged_payloads {
            atomic_write(&target, &bytes)?;
        }
        // Files that did not exist at backup time must not exist afterwards either.
        for name in &manifest.absent {
            let target = match name.as_str() {
                "settings.json" => self.paths.settings_file(),
                "words.json" => self.paths.user_words_file(),
                "rules.json" => self.paths.user_rules_file(),
                "app_rules.json" => self.paths.app_rules_file(),
                "exceptions.json" => self.paths.user_exceptions_file(),
                "update_state.json" => self.paths.update_state_file(),
                _ => continue,
            };
            if target.is_file() {
                let _ = fs::remove_file(&target);
            }
        }

        Ok(manifest)
    }

    /// Keeps only the newest `keep` backups whose label starts with `label_prefix`
    /// (regardless of the manual flag), deleting older ones. Returns how many were removed.
    pub fn prune_labeled(&self, label_prefix: &str, keep: usize) -> StorageResult<usize> {
        let keep = keep.max(1);
        let matching: Vec<BackupManifest> = self
            .list_backups()?
            .into_iter()
            .filter(|b| b.label.starts_with(label_prefix))
            .collect(); // newest first
        let mut removed = 0;
        for old in matching.into_iter().skip(keep) {
            if let Ok(dir) = safe_join(&self.paths.backups_dir, &old.id) {
                if fs::remove_dir_all(dir).is_ok() {
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    /// Deletes one backup by id.
    pub fn delete_backup(&self, backup_id: &str) -> StorageResult<()> {
        let dir = safe_join(&self.paths.backups_dir, backup_id)?;
        if !dir.join("manifest.json").is_file() {
            return Err(StorageError::BackupNotFound(backup_id.to_string()));
        }
        fs::remove_dir_all(&dir).map_err(|e| StorageError::Io {
            path: dir,
            source: e,
        })
    }

    fn rotate_auto_backups(&self) -> StorageResult<()> {
        let mut autos: Vec<BackupManifest> = self
            .list_backups()?
            .into_iter()
            .filter(|b| !b.manual)
            .collect();
        if autos.len() <= self.max_rotated {
            return Ok(());
        }
        for old in autos.drain(self.max_rotated..) {
            if let Ok(dir) = safe_join(&self.paths.backups_dir, &old.id) {
                let _ = fs::remove_dir_all(dir);
            }
        }
        Ok(())
    }
}
