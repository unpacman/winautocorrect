//! Versioned update storage with an atomically switched state file and one-step rollback.
//!
//! Layout (inside the portable root):
//!   Dictionaries/Updates/<code>-r<revision>.acpack   one immutable file per installed revision
//!   Dictionaries/Updates/state.json                   which revision is active / previous
//! A file in use is never overwritten or deleted while active; only the state file changes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ac_storage::{atomic_write, read_bounded};
use serde::{Deserialize, Serialize};

use crate::{UpdateError, UpdateResult};

const STATE_FILE: &str = "state.json";
const MAX_STATE_BYTES: usize = 256 * 1024;
/// Revisions older than "previous" are garbage-collected after a successful update.
const KEEP_REVISIONS: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct InstalledLanguage {
    pub active_revision: u64,
    pub active_file: String,
    #[serde(default)]
    pub previous_revision: Option<u64>,
    #[serde(default)]
    pub previous_file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UpdateState {
    #[serde(default)]
    pub languages: BTreeMap<String, InstalledLanguage>,
    #[serde(default)]
    pub last_check_unix: Option<u64>,
    #[serde(default)]
    pub next_retry_unix: Option<u64>,
    #[serde(default)]
    pub last_result: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpdateStore {
    dir: PathBuf,
}

fn safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.ends_with(".acpack")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.contains("..")
}

impl UpdateStore {
    pub fn new(portable_root: &Path) -> Self {
        Self {
            dir: portable_root.join("Dictionaries").join("Updates"),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn file_name(code: &str, revision: u64) -> String {
        format!("{code}-r{revision}.acpack")
    }

    pub fn path_of(&self, file: &str) -> UpdateResult<PathBuf> {
        if !safe_file_name(file) {
            return Err(UpdateError::Storage(
                "unsafe file name in update state".into(),
            ));
        }
        Ok(self.dir.join(file))
    }

    pub fn load_state(&self) -> UpdateState {
        match read_bounded(&self.dir.join(STATE_FILE), MAX_STATE_BYTES) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => UpdateState::default(),
        }
    }

    pub fn save_state(&self, st: &UpdateState) -> UpdateResult<()> {
        let json =
            serde_json::to_vec_pretty(st).map_err(|e| UpdateError::Storage(e.to_string()))?;
        atomic_write(&self.dir.join(STATE_FILE), &json)
            .map_err(|e| UpdateError::Storage(e.to_string()))
    }

    /// Path of the active updated pack for `code`, if one is installed and its file exists.
    pub fn active_pack(&self, code: &str) -> Option<(u64, PathBuf)> {
        let st = self.load_state();
        let l = st.languages.get(code)?;
        let p = self.path_of(&l.active_file).ok()?;
        p.is_file().then_some((l.active_revision, p))
    }

    /// Records a freshly written (already validated) revision as active; the old active revision
    /// becomes the rollback target. The state switch is a single atomic file replace.
    pub fn activate(&self, code: &str, revision: u64) -> UpdateResult<()> {
        let mut st = self.load_state();
        let file = Self::file_name(code, revision);
        self.path_of(&file)?;
        let entry = st.languages.entry(code.to_string()).or_default();
        let old_rev = entry.active_revision;
        let old_file = std::mem::take(&mut entry.active_file);
        if !old_file.is_empty() && old_rev != revision {
            entry.previous_revision = Some(old_rev);
            entry.previous_file = Some(old_file);
        }
        entry.active_revision = revision;
        entry.active_file = file;
        self.save_state(&st)?;
        self.collect_garbage(&st);
        Ok(())
    }

    /// Swaps active <-> previous. Returns the revision now active.
    pub fn rollback(&self, code: &str) -> UpdateResult<u64> {
        let mut st = self.load_state();
        let entry = st
            .languages
            .get_mut(code)
            .ok_or_else(|| UpdateError::Invalid(format!("no update installed for {code}")))?;
        let (Some(prev_rev), Some(prev_file)) =
            (entry.previous_revision, entry.previous_file.clone())
        else {
            return Err(UpdateError::Invalid(format!(
                "no previous revision for {code}"
            )));
        };
        if !self.path_of(&prev_file)?.is_file() {
            return Err(UpdateError::Invalid(
                "previous revision file is missing".into(),
            ));
        }
        let (cur_rev, cur_file) = (entry.active_revision, entry.active_file.clone());
        entry.active_revision = prev_rev;
        entry.active_file = prev_file;
        entry.previous_revision = Some(cur_rev);
        entry.previous_file = Some(cur_file);
        let now_active = entry.active_revision;
        self.save_state(&st)?;
        Ok(now_active)
    }

    /// Removes the update for `code` entirely (falls back to the shipped pack).
    pub fn clear(&self, code: &str) -> UpdateResult<()> {
        let mut st = self.load_state();
        st.languages.remove(code);
        self.save_state(&st)
    }

    fn collect_garbage(&self, st: &UpdateState) {
        let keep: std::collections::HashSet<&str> = st
            .languages
            .values()
            .flat_map(|l| [Some(l.active_file.as_str()), l.previous_file.as_deref()])
            .flatten()
            .collect();
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut candidates: Vec<(String, PathBuf)> = Vec::new();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if safe_file_name(&name) && !keep.contains(name.as_str()) {
                candidates.push((name, e.path()));
            }
        }
        // keep at most KEEP_REVISIONS per language via state; everything else is stale
        let _ = KEEP_REVISIONS;
        for (_, p) in candidates {
            let _ = std::fs::remove_file(p);
        }
        // stale temp files from interrupted updates
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().ends_with(".tmp") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}
