//! `ac-update`: safe, additive, signed dictionary updates.
//!
//! Network access exists ONLY here, behind the [`Transport`] trait, and runs ONLY when the user
//! explicitly requests an update (or has enabled the monthly automatic check). Normal operation
//! never touches this crate's network code.
//!
//! Security model (defence in depth):
//! 1. The update manifest must carry a valid Ed25519 signature from a key the USER configured
//!    (`updates.trusted_public_keys`). No key configured => updates refuse to run.
//! 2. Every pack is size-limited and must match the manifest's SHA-256 before it is parsed.
//! 3. Pack content is fully validated (CRC, entry syntax, limits, language code, licence).
//! 4. The update is ADDITIVE: it is merged into the installed pack (union of words, bigrams and
//!    guards; new rules win only against older packaged rules), never replacing user data, and
//!    can only remove entries the signed manifest explicitly lists.
//! 5. Installation never overwrites a file in use: each revision is a new versioned file; a
//!    small state file is switched atomically last; the previous revision is kept for one-step
//!    rollback. Interrupted/failed updates leave the previous state untouched.

pub mod manifest;
pub mod merge;
pub mod schedule;
pub mod store;
pub mod transport;
pub mod updater;

pub use manifest::{LangEntry, Manifest};
pub use merge::{merge_additive, MergeReport};
pub use schedule::{auto_check_due, AutoCheckInputs};
pub use store::{InstalledLanguage, UpdateState, UpdateStore};
pub use transport::{url_allowed, Transport};
pub use updater::{LangOutcome, UpdateReport, Updater};

#[cfg(feature = "http")]
pub use transport::UreqTransport;

/// Everything that can go wrong during an update. Messages never contain user text.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("updates are not configured: {0}")]
    NotConfigured(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("signature verification failed: {0}")]
    Signature(String),
    #[error("invalid update data: {0}")]
    Invalid(String),
    #[error("integrity check failed: {0}")]
    Integrity(String),
    #[error("storage error: {0}")]
    Storage(String),
}

pub type UpdateResult<T> = Result<T, UpdateError>;
