//! Error types for `ac-storage`.

use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("I/O error at '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Directory '{0}' is not writable; portable mode will not silently write to AppData.")]
    DirectoryNotWritable(PathBuf),

    #[error("Path traversal or unsafe path rejected: '{0}'")]
    UnsafePath(String),

    #[error("Payload exceeds maximum allowed size ({actual} bytes > {limit} bytes)")]
    PayloadTooLarge { actual: usize, limit: usize },

    #[error("Serialization/parsing failed: {0}")]
    Parse(String),

    #[error("Schema version {found} is not supported (expected <= {supported})")]
    UnsupportedSchemaVersion { found: u32, supported: u32 },

    #[error("Validation error: {0}")]
    Validation(String),

    #[error("Cryptographic error: {0}")]
    Crypto(String),

    #[error("Backup not found: {0}")]
    BackupNotFound(String),
}

pub type StorageResult<T> = Result<T, StorageError>;
