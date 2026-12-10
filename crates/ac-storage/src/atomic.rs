//! Crash-safe atomic write-then-rename persistence with bounded-size reads.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{StorageError, StorageResult};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Atomically writes `data` to `target`:
/// 1. Ensures parent directory exists.
/// 2. Writes to a unique temporary file in the same directory.
/// 3. Flushes and `sync_all()`s the file to disk.
/// 4. Atomically renames over `target` (never deleting `target` first, preserving
///    crash-safety; retries briefly on transient Windows AV/indexer locks).
pub fn atomic_write(target: &Path, data: &[u8]) -> StorageResult<()> {
    let parent = target.parent().ok_or_else(|| {
        StorageError::UnsafePath(format!(
            "Target '{}' has no parent directory",
            target.display()
        ))
    })?;
    fs::create_dir_all(parent).map_err(|e| StorageError::Io {
        path: parent.to_path_buf(),
        source: e,
    })?;

    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let tmp_path = parent.join(format!(".{}.{}.{}.tmp", file_name, pid, seq));

    {
        let mut f = File::create(&tmp_path).map_err(|e| StorageError::Io {
            path: tmp_path.clone(),
            source: e,
        })?;
        f.write_all(data).map_err(|e| StorageError::Io {
            path: tmp_path.clone(),
            source: e,
        })?;
        f.sync_all().map_err(|e| StorageError::Io {
            path: tmp_path.clone(),
            source: e,
        })?;
    }

    // Rename with brief retry on transient Windows antivirus/indexer sharing locks.
    // std::fs::rename uses MoveFileExW(MOVEFILE_REPLACE_EXISTING) on Windows.
    let mut last_err = None;
    for attempt in 0..5 {
        match fs::rename(&tmp_path, target) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(10 * (attempt + 1)));
                }
            }
        }
    }

    let _ = fs::remove_file(&tmp_path);
    Err(StorageError::Io {
        path: target.to_path_buf(),
        source: last_err.unwrap_or_else(|| std::io::Error::other("atomic rename failed")),
    })
}

/// Reads a file with a strict upper byte limit to prevent OOM on untrusted/malformed inputs.
pub fn read_bounded(path: &Path, max_bytes: usize) -> StorageResult<Vec<u8>> {
    let file = File::open(path).map_err(|e| StorageError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    let meta_len = file.metadata().map(|m| m.len()).unwrap_or(0) as usize;
    if meta_len > max_bytes {
        return Err(StorageError::PayloadTooLarge {
            actual: meta_len,
            limit: max_bytes,
        });
    }

    let mut buf = Vec::with_capacity(meta_len.min(max_bytes));
    let mut limited = file.take((max_bytes as u64).saturating_add(1));
    limited
        .read_to_end(&mut buf)
        .map_err(|e| StorageError::Io {
            path: path.to_path_buf(),
            source: e,
        })?;
    if buf.len() > max_bytes {
        return Err(StorageError::PayloadTooLarge {
            actual: buf.len(),
            limit: max_bytes,
        });
    }
    Ok(buf)
}
