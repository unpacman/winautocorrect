//! Opt-in, privacy-preserving structured diagnostics.
//!
//! Disabled by default. NEVER records typed words, user text, passwords,
//! window titles, or clipboard contents — only structured operational/health
//! codes and performance/error metadata.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::atomic::atomic_write;
use crate::error::{StorageError, StorageResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticCategory {
    Lifecycle,
    KeyboardHook,
    Replacement,
    Dictionary,
    Config,
    Compatibility,
    Mcp,
    Performance,
    SelfTest,
}

/// Privacy-safe structured event (no user text or sensitive fields permitted).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticEvent {
    pub timestamp_unix_secs: u64,
    pub severity: DiagnosticSeverity,
    pub category: DiagnosticCategory,
    pub code: String,
    pub detail: String,
}

/// Bounded in-memory diagnostic ring buffer.
#[derive(Debug, Clone)]
pub struct DiagnosticsLog {
    enabled: bool,
    max_events: usize,
    events: VecDeque<DiagnosticEvent>,
}

impl DiagnosticsLog {
    pub fn new(enabled: bool, max_events: usize) -> Self {
        Self {
            enabled,
            max_events: max_events.max(1),
            events: VecDeque::new(),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn set_max_events(&mut self, max_events: usize) {
        self.max_events = max_events.max(1);
        while self.events.len() > self.max_events {
            self.events.pop_front();
        }
    }

    /// Records a privacy-safe event ONLY when diagnostics are enabled.
    pub fn record(
        &mut self,
        severity: DiagnosticSeverity,
        category: DiagnosticCategory,
        code: impl Into<String>,
        detail: impl Into<String>,
    ) {
        if !self.enabled {
            return;
        }
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if self.events.len() >= self.max_events {
            self.events.pop_front();
        }
        self.events.push_back(DiagnosticEvent {
            timestamp_unix_secs: ts,
            severity,
            category,
            code: code.into(),
            detail: detail.into(),
        });
    }

    pub fn query(&self, min_severity: Option<DiagnosticSeverity>) -> Vec<DiagnosticEvent> {
        self.events
            .iter()
            .filter(|e| min_severity.is_none_or(|min| e.severity >= min))
            .cloned()
            .collect()
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }

    /// Formats the export payload so the user can inspect it before saving/sharing.
    pub fn format_export_jsonl(&self) -> StorageResult<String> {
        let mut out = String::new();
        for ev in &self.events {
            let line = serde_json::to_string(ev)
                .map_err(|e| StorageError::Parse(format!("Failed to serialize event: {}", e)))?;
            out.push_str(&line);
            out.push('\n');
        }
        Ok(out)
    }

    pub fn export_to_path(&self, path: &Path) -> StorageResult<()> {
        let content = self.format_export_jsonl()?;
        atomic_write(path, content.as_bytes())
    }
}
