//! Orchestrates one update run: fetch + verify manifest, then per language download, verify,
//! validate, additively merge, install, and activate. Failures are isolated per language and
//! never touch the installed state.

use std::path::{Path, PathBuf};

use ac_dictpack::{write_pack, CompressionCodec, LazyDictPack, PackContents};
use ac_storage::atomic_write;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::manifest::{
    parse_verified, LangEntry, Manifest, MAX_MANIFEST_BYTES, MAX_SIGNATURE_BYTES,
};
use crate::merge::{merge_additive, MergeReport};
use crate::store::UpdateStore;
use crate::transport::{resolve_url, url_allowed, Transport};
use crate::{UpdateError, UpdateResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LangOutcome {
    UpToDate {
        revision: u64,
    },
    Updated {
        from: u64,
        to: u64,
        words_added: usize,
        rules_added: usize,
        rules_replaced: usize,
        bigrams_added: usize,
        rejected_entries: usize,
    },
    Skipped(String),
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateReport {
    pub checked_at_unix: u64,
    pub outcomes: Vec<(String, LangOutcome)>,
}

impl UpdateReport {
    pub fn any_updated(&self) -> bool {
        self.outcomes
            .iter()
            .any(|(_, o)| matches!(o, LangOutcome::Updated { .. }))
    }

    pub fn updated_languages(&self) -> Vec<String> {
        self.outcomes
            .iter()
            .filter(|(_, o)| matches!(o, LangOutcome::Updated { .. }))
            .map(|(c, _)| c.clone())
            .collect()
    }
}

pub struct Updater<'a> {
    pub store: &'a UpdateStore,
    pub transport: &'a dyn Transport,
    pub trusted_keys: &'a [String],
    /// Test-only: permit http:// to loopback.
    pub allow_loopback_http: bool,
}

/// Revision encoded in a pack's `pack_version` (plain integer), else 0 (shipped packs).
fn revision_of(path: &Path) -> u64 {
    LazyDictPack::open(path, 64 * 1024)
        .ok()
        .and_then(|p| p.metadata().pack_version.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

impl<'a> Updater<'a> {
    fn fetch_manifest(&self, url: &str) -> UpdateResult<Manifest> {
        if !url_allowed(url, self.allow_loopback_http) {
            return Err(UpdateError::NotConfigured(
                "manifest URL must be https://".into(),
            ));
        }
        let body = self.transport.get(url, MAX_MANIFEST_BYTES)?;
        let sig = self
            .transport
            .get(&format!("{url}.sig"), MAX_SIGNATURE_BYTES)?;
        let sig = String::from_utf8(sig)
            .map_err(|_| UpdateError::Signature("signature is not text".into()))?;
        parse_verified(&body, sig.trim(), self.trusted_keys)
    }

    /// Runs the update. `shipped` maps a language code to the pack that ships with the app.
    pub fn run(
        &self,
        manifest_url: &str,
        shipped: &dyn Fn(&str) -> Option<PathBuf>,
        now_unix: u64,
        only: Option<&[String]>,
        include_optional: bool,
    ) -> UpdateResult<UpdateReport> {
        let manifest = self.fetch_manifest(manifest_url)?;
        let mut report = UpdateReport {
            checked_at_unix: now_unix,
            outcomes: Vec::new(),
        };
        for entry in &manifest.languages {
            if only.is_some_and(|o| !o.iter().any(|c| c == &entry.code)) {
                continue;
            }
            let outcome = if entry.optional_community && !include_optional {
                LangOutcome::Skipped("optional community pack (not requested)".into())
            } else {
                match self.update_language(manifest_url, entry, shipped) {
                    Ok(o) => o,
                    Err(e) => LangOutcome::Failed(e.to_string()),
                }
            };
            report.outcomes.push((entry.code.clone(), outcome));
        }
        let mut st = self.store.load_state();
        st.last_check_unix = Some(now_unix);
        st.next_retry_unix = None;
        st.last_result = Some(format!(
            "{} language(s) checked, {} updated",
            report.outcomes.len(),
            report.updated_languages().len()
        ));
        self.store.save_state(&st)?;
        Ok(report)
    }

    fn update_language(
        &self,
        manifest_url: &str,
        entry: &LangEntry,
        shipped: &dyn Fn(&str) -> Option<PathBuf>,
    ) -> UpdateResult<LangOutcome> {
        // Which pack is the merge base?
        let base: Option<(u64, PathBuf)> = self.store.active_pack(&entry.code).or_else(|| {
            shipped(&entry.code)
                .filter(|p| p.is_file())
                .map(|p| (revision_of(&p), p))
        });
        let current_rev = base.as_ref().map_or(0, |(r, _)| *r);
        if entry.revision <= current_rev {
            return Ok(LangOutcome::UpToDate {
                revision: current_rev,
            });
        }

        // 1. download with a hard size cap, then verify size + SHA-256 BEFORE parsing anything
        let url = resolve_url(manifest_url, &entry.pack_url);
        if !url_allowed(&url, self.allow_loopback_http) {
            return Err(UpdateError::Invalid("pack URL must be https://".into()));
        }
        let bytes = self.transport.get(&url, entry.size_bytes as usize)?;
        if bytes.len() as u64 != entry.size_bytes {
            return Err(UpdateError::Integrity(
                "size does not match the signed manifest".into(),
            ));
        }
        if !sha256_hex(&bytes).eq_ignore_ascii_case(&entry.sha256) {
            return Err(UpdateError::Integrity(
                "SHA-256 does not match the signed manifest".into(),
            ));
        }

        // 2. parse the untrusted pack from a private temp file (CRC + structure validated)
        std::fs::create_dir_all(self.store.dir())
            .map_err(|e| UpdateError::Storage(e.to_string()))?;
        let tmp_in = self
            .store
            .dir()
            .join(format!(".incoming-{}.tmp", entry.code));
        atomic_write(&tmp_in, &bytes).map_err(|e| UpdateError::Storage(e.to_string()))?;
        let incoming: Result<PackContents, UpdateError> = (|| {
            let p = LazyDictPack::open(&tmp_in, 1024 * 1024)
                .map_err(|e| UpdateError::Invalid(e.to_string()))?;
            if p.metadata().language_code != entry.code {
                return Err(UpdateError::Invalid(
                    "pack language does not match the manifest".into(),
                ));
            }
            if p.metadata().license != entry.license {
                return Err(UpdateError::Invalid(
                    "pack licence does not match the manifest".into(),
                ));
            }
            p.dump_all()
                .map_err(|e| UpdateError::Invalid(e.to_string()))
        })();
        let _ = std::fs::remove_file(&tmp_in);
        let incoming = incoming?;

        // 3. additive merge with what is installed
        let installed = match &base {
            Some((_, path)) => LazyDictPack::open(path, 1024 * 1024)
                .and_then(|p| p.dump_all())
                .map_err(|e| UpdateError::Invalid(format!("installed pack unreadable: {e}")))?,
            None => PackContents::default(),
        };
        let (mut merged, rep): (PackContents, MergeReport) =
            merge_additive(&installed, &incoming, &entry.removed_words);
        // defensive additive proof: nothing installed disappeared unless explicitly retired
        let merged_words: std::collections::HashSet<&str> =
            merged.vocab.iter().map(|(w, _)| w.as_str()).collect();
        let retired: std::collections::HashSet<String> = entry
            .removed_words
            .iter()
            .map(|w| w.to_lowercase())
            .collect();
        for (w, _) in &installed.vocab {
            let wl = w.to_lowercase();
            if !merged_words.contains(wl.as_str()) && !retired.contains(&wl) {
                return Err(UpdateError::Invalid(
                    "merge would remove installed words".into(),
                ));
            }
        }
        merged.metadata.language_code = entry.code.clone();
        merged.metadata.pack_version = entry.revision.to_string();
        merged.metadata.license = entry.license.clone();
        let mut sources = installed.metadata.sources.clone();
        for s in entry.sources.iter().chain(incoming.metadata.sources.iter()) {
            if !sources.contains(s) {
                sources.push(s.clone());
            }
        }
        merged.metadata.sources = sources;

        // 4. write the new revision as a NEW file (never touching one in use), validate, activate
        let file = UpdateStore::file_name(&entry.code, entry.revision);
        let final_path = self.store.path_of(&file)?;
        let tmp_out = self.store.dir().join(format!(".{file}.tmp"));
        write_pack(
            &tmp_out,
            &merged.metadata,
            CompressionCodec::Zlib,
            &merged.vocab,
            &merged.rules,
            &merged.bigrams,
            &merged.homograph_guards,
        )
        .map_err(|e| UpdateError::Storage(e.to_string()))?;
        let check = (|| -> UpdateResult<()> {
            let p = LazyDictPack::open(&tmp_out, 1024 * 1024)
                .map_err(|e| UpdateError::Invalid(e.to_string()))?;
            let full = p
                .dump_all()
                .map_err(|e| UpdateError::Invalid(e.to_string()))?;
            if full.vocab.len() != merged.vocab.len() || full.rules.len() != merged.rules.len() {
                return Err(UpdateError::Invalid(
                    "written pack failed read-back verification".into(),
                ));
            }
            Ok(())
        })();
        if let Err(e) = check {
            let _ = std::fs::remove_file(&tmp_out);
            return Err(e);
        }
        std::fs::rename(&tmp_out, &final_path).map_err(|e| UpdateError::Storage(e.to_string()))?;
        self.store.activate(&entry.code, entry.revision)?;
        Ok(LangOutcome::Updated {
            from: current_rev,
            to: entry.revision,
            words_added: rep.words_added,
            rules_added: rep.rules_added,
            rules_replaced: rep.rules_replaced,
            bigrams_added: rep.bigrams_added,
            rejected_entries: rep.rejected_entries,
        })
    }
}
