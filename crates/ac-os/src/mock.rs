//! Realistic mock/simulator OS harness for cross-platform unit, integration,
//! race-condition, clipboard-interference, and stress testing.

use parking_lot::Mutex;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::traits::{
    ActiveWindowInfo, ClipboardGuard, ClipboardSnapshot, OsError, OsResult, StartupRegistrar,
    StartupStatus, TextInjector, WindowFocusProvider,
};

/// Simulated foreground window provider that tests can switch mid-operation.
#[derive(Debug)]
pub struct MockWindowFocus {
    current: Mutex<ActiveWindowInfo>,
}

impl Default for MockWindowFocus {
    fn default() -> Self {
        Self::new(ActiveWindowInfo::default())
    }
}

impl MockWindowFocus {
    pub fn new(info: ActiveWindowInfo) -> Self {
        Self {
            current: Mutex::new(info),
        }
    }

    pub fn set_window(&self, info: ActiveWindowInfo) {
        *self.current.lock() = info;
    }
}

impl WindowFocusProvider for MockWindowFocus {
    fn active_window(&self) -> OsResult<ActiveWindowInfo> {
        Ok(self.current.lock().clone())
    }
}

/// Simulated target text field receiving user keystrokes AND synthetic replacements.
#[derive(Debug, Default)]
pub struct SimulatedTextField {
    buffer: Mutex<String>,
    clipboard_ref: Mutex<Option<String>>,
    /// Ctrl/Alt/Win reads as held for this many more checks (simulates a shortcut being let go).
    modifier_held_checks: Mutex<usize>,
}

impl SimulatedTextField {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn type_char(&self, ch: char) {
        self.buffer.lock().push(ch);
    }

    pub fn press_backspace(&self) {
        self.buffer.lock().pop();
    }

    pub fn contents(&self) -> String {
        self.buffer.lock().clone()
    }

    pub fn set_paste_source(&self, text: Option<String>) {
        *self.clipboard_ref.lock() = text;
    }

    /// Makes Ctrl/Alt/Win read as held for the next `checks` checks.
    pub fn hold_modifiers_for(&self, checks: usize) {
        *self.modifier_held_checks.lock() = checks;
    }
}

impl TextInjector for SimulatedTextField {
    fn send_backspaces(&self, count: usize) -> OsResult<()> {
        let mut buf = self.buffer.lock();
        for _ in 0..count {
            buf.pop();
        }
        Ok(())
    }

    fn send_unicode_text(&self, text: &str) -> OsResult<()> {
        self.buffer.lock().push_str(text);
        Ok(())
    }

    fn command_modifier_held(&self) -> bool {
        let mut left = self.modifier_held_checks.lock();
        if *left > 0 {
            *left -= 1;
            true
        } else {
            false
        }
    }

    fn send_paste_shortcut(&self) -> OsResult<()> {
        let paste = self.clipboard_ref.lock().clone().unwrap_or_default();
        self.buffer.lock().push_str(&paste);
        Ok(())
    }
}

/// Simulated clipboard with sequence numbers and programmable interference.
#[derive(Debug)]
pub struct MockClipboard {
    seq: AtomicU32,
    text: Mutex<Option<String>>,
    non_text: Mutex<bool>,
    approx_bytes: Mutex<usize>,
    /// If true, simulates a clipboard manager bumping the sequence number on write.
    simulate_concurrent_interference: Mutex<bool>,
}

impl Default for MockClipboard {
    fn default() -> Self {
        Self::new(Some("user_saved_clip".to_string()))
    }
}

impl MockClipboard {
    pub fn new(initial: Option<String>) -> Self {
        let len = initial.as_ref().map(|s| s.len()).unwrap_or(0);
        Self {
            seq: AtomicU32::new(1),
            text: Mutex::new(initial),
            non_text: Mutex::new(false),
            approx_bytes: Mutex::new(len),
            simulate_concurrent_interference: Mutex::new(false),
        }
    }

    pub fn set_non_text_format(&self, non_text: bool) {
        *self.non_text.lock() = non_text;
        self.seq.fetch_add(1, Ordering::AcqRel);
    }

    pub fn set_external_user_copy(&self, text: &str) {
        *self.text.lock() = Some(text.to_string());
        *self.approx_bytes.lock() = text.len();
        self.seq.fetch_add(1, Ordering::AcqRel);
    }

    pub fn set_simulate_interference(&self, on: bool) {
        *self.simulate_concurrent_interference.lock() = on;
    }

    pub fn current_text(&self) -> Option<String> {
        self.text.lock().clone()
    }
}

impl ClipboardGuard for MockClipboard {
    fn sequence_number(&self) -> u32 {
        self.seq.load(Ordering::Acquire)
    }

    fn capture_snapshot(&self, _max_bytes: usize) -> OsResult<ClipboardSnapshot> {
        Ok(ClipboardSnapshot {
            sequence_number: self.sequence_number(),
            text: self.text.lock().clone(),
            has_non_text_formats: *self.non_text.lock(),
            approx_bytes: *self.approx_bytes.lock(),
        })
    }

    fn set_text(&self, text: &str) -> OsResult<u32> {
        *self.text.lock() = Some(text.to_string());
        *self.approx_bytes.lock() = text.len();
        let new_seq = self.seq.fetch_add(1, Ordering::AcqRel) + 1;
        if *self.simulate_concurrent_interference.lock() {
            // Another app overwrites clipboard right after us
            *self.text.lock() = Some("concurrent_user_copy".to_string());
            self.seq.fetch_add(1, Ordering::AcqRel);
        }
        Ok(new_seq)
    }

    fn restore_snapshot(&self, snapshot: &ClipboardSnapshot, expected_seq: u32) -> OsResult<()> {
        if self.sequence_number() != expected_seq {
            return Err(OsError::ClipboardUnsafe(
                "Concurrent clipboard change detected during restore".into(),
            ));
        }
        *self.text.lock() = snapshot.text.clone();
        *self.approx_bytes.lock() = snapshot.approx_bytes;
        self.seq.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

/// In-memory mock startup registrar for relocation and toggle testing.
#[derive(Debug, Default)]
pub struct MockStartupRegistrar {
    registered: Mutex<Option<String>>,
}

impl MockStartupRegistrar {
    pub fn new() -> Self {
        Self::default()
    }
}

impl StartupRegistrar for MockStartupRegistrar {
    fn inspect(&self, current_exe: &Path) -> OsResult<StartupStatus> {
        let expected = format!("\"{}\"", current_exe.display());
        match self.registered.lock().as_ref() {
            None => Ok(StartupStatus::Disabled),
            Some(reg) if reg == &expected => Ok(StartupStatus::EnabledCurrentPath(reg.clone())),
            Some(reg) => Ok(StartupStatus::EnabledStalePath {
                registered: reg.clone(),
                current: expected,
            }),
        }
    }

    fn enable(&self, current_exe: &Path) -> OsResult<()> {
        *self.registered.lock() = Some(format!("\"{}\"", current_exe.display()));
        Ok(())
    }

    fn disable(&self) -> OsResult<()> {
        *self.registered.lock() = None;
        Ok(())
    }
}
