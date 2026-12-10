//! Signed update manifest: format, strict validation, and Ed25519 verification.

use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::{UpdateError, UpdateResult};

pub const MANIFEST_FORMAT: u32 = 1;
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub const MAX_SIGNATURE_BYTES: usize = 1024;
pub const MAX_PACK_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_LANGUAGES: usize = 32;
pub const MAX_REMOVED_WORDS: usize = 5_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LangEntry {
    /// BCP-47-ish language code, e.g. `en-US`, `hi-Latn`.
    pub code: String,
    /// Monotonic revision; an update applies only when it is newer than what is installed.
    pub revision: u64,
    /// Absolute https URL, or a path relative to the manifest URL.
    pub pack_url: String,
    /// Lowercase hex SHA-256 of the pack file.
    pub sha256: String,
    pub size_bytes: u64,
    pub license: String,
    #[serde(default)]
    pub sources: Vec<String>,
    /// Words the signed manifest explicitly retires (the only way an update may remove entries).
    #[serde(default)]
    pub removed_words: Vec<String>,
    /// Community packs with share-alike/non-commercial terms must be flagged; they are never
    /// installed silently and never replace a default pack.
    #[serde(default)]
    pub optional_community: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub generated_at: String,
    #[serde(default)]
    pub languages: Vec<LangEntry>,
}

pub fn valid_language_code(code: &str) -> bool {
    let mut parts = code.split('-');
    let Some(lang) = parts.next() else {
        return false;
    };
    let ok_lang = (2..=3).contains(&lang.len()) && lang.chars().all(|c| c.is_ascii_lowercase());
    ok_lang
        && parts.all(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
        && code.len() <= 16
}

fn license_needs_opt_in(license: &str) -> bool {
    let up = license.to_ascii_uppercase();
    up.contains("-SA") || up.contains("-NC") || up.contains("GPL") || up.contains("SHARE")
}

impl LangEntry {
    pub fn validate(&self) -> UpdateResult<()> {
        let bad = |m: &str| Err(UpdateError::Invalid(format!("{}: {m}", self.code)));
        if !valid_language_code(&self.code) {
            return Err(UpdateError::Invalid("bad language code".into()));
        }
        if self.revision == 0 || self.revision > 1 << 40 {
            return bad("revision out of range");
        }
        if self.pack_url.is_empty()
            || self.pack_url.len() > 2048
            || self.pack_url.contains(['\0', '\n', '\r'])
        {
            return bad("bad pack_url");
        }
        if self.sha256.len() != 64 || !self.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return bad("sha256 must be 64 hex chars");
        }
        if self.size_bytes == 0 || self.size_bytes > MAX_PACK_BYTES {
            return bad("size_bytes out of range");
        }
        if self.license.is_empty() || self.license.len() > 256 {
            return bad("licence missing or longer than 256 characters");
        }
        if license_needs_opt_in(&self.license) && !self.optional_community {
            return bad("share-alike/non-commercial/GPL licence requires optional_community");
        }
        if self.removed_words.len() > MAX_REMOVED_WORDS || self.sources.len() > 64 {
            return bad("too many removed_words/sources");
        }
        Ok(())
    }
}

impl Manifest {
    /// Parses and validates a manifest. Does NOT check the signature (see [`parse_verified`]).
    pub fn parse(bytes: &[u8]) -> UpdateResult<Manifest> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(UpdateError::Invalid("manifest too large".into()));
        }
        let m: Manifest = serde_json::from_slice(bytes)
            .map_err(|e| UpdateError::Invalid(format!("manifest JSON: {e}")))?;
        if m.format != MANIFEST_FORMAT {
            return Err(UpdateError::Invalid(format!(
                "unsupported manifest format {}",
                m.format
            )));
        }
        if m.languages.len() > MAX_LANGUAGES {
            return Err(UpdateError::Invalid("too many languages".into()));
        }
        let mut seen = std::collections::HashSet::new();
        for l in &m.languages {
            l.validate()?;
            if !seen.insert(l.code.as_str()) {
                return Err(UpdateError::Invalid(format!(
                    "duplicate language {}",
                    l.code
                )));
            }
        }
        Ok(m)
    }
}

fn decode_b64(s: &str, expect_len: usize, what: &str) -> UpdateResult<Vec<u8>> {
    let v = base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .map_err(|_| UpdateError::Signature(format!("{what} is not valid base64")))?;
    if v.len() != expect_len {
        return Err(UpdateError::Signature(format!(
            "{what} has the wrong length"
        )));
    }
    Ok(v)
}

/// Verifies `signature_b64` (raw 64-byte Ed25519 signature, base64) over the EXACT manifest
/// bytes against any of the user's trusted public keys (raw 32-byte keys, base64), then parses.
pub fn parse_verified(
    manifest_bytes: &[u8],
    signature_b64: &str,
    trusted_keys_b64: &[String],
) -> UpdateResult<Manifest> {
    if trusted_keys_b64.is_empty() {
        return Err(UpdateError::NotConfigured(
            "no trusted public key configured (updates.trusted_public_keys)".into(),
        ));
    }
    if signature_b64.len() > MAX_SIGNATURE_BYTES {
        return Err(UpdateError::Signature("signature too large".into()));
    }
    let sig_bytes = decode_b64(signature_b64, 64, "signature")?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| UpdateError::Signature("bad signature".into()))?;
    let sig = Signature::from_bytes(&sig_arr);
    let mut last_err = String::from("no key matched");
    for k in trusted_keys_b64 {
        let key_bytes = match decode_b64(k, 32, "public key") {
            Ok(b) => b,
            Err(e) => {
                last_err = e.to_string();
                continue;
            }
        };
        let arr: [u8; 32] = key_bytes
            .try_into()
            .map_err(|_| UpdateError::Signature("bad key".into()))?;
        match VerifyingKey::from_bytes(&arr) {
            Ok(vk) if vk.verify_strict(manifest_bytes, &sig).is_ok() => {
                return Manifest::parse(manifest_bytes);
            }
            Ok(_) => last_err = "signature does not match".into(),
            Err(_) => last_err = "invalid public key".into(),
        }
    }
    Err(UpdateError::Signature(last_err))
}
