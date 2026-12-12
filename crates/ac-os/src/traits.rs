//! Platform-agnostic OS boundary traits.
//!
//! All Windows-specific interactions (keyboard hook, active window/focus,
//! text injection, clipboard safety, startup registration, system tray) sit
//! strictly behind these traits so the entire input/replacement/undo pipeline
//! can be deterministically and concurrently stress-tested without live Win32 GUI.

use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

/// Sentinel value placed in `KEYBDINPUT.dwExtraInfo` on synthetic keystrokes
/// so the low-level keyboard hook immediately ignores our own injected events.
pub const SYNTHETIC_EVENT_TAG: usize = 0xAC00_7E57;
/// Only honoured when built with the `ci-inject` feature (CI live tests).
pub const CI_INJECT_TAG: usize = 0xC1_1E57;

/// Tag on keys the hook held while a word was being fixed and then sent again (see
/// [`crate::input_hold`]). The hook treats them as the user's own typing.
pub const REPLAY_EVENT_TAG: usize = 0xAC00_7E58;

/// Like [`REPLAY_EVENT_TAG`], for held keys that other software had injected: they stay
/// untrackable when they come back.
pub const REPLAY_FOREIGN_EVENT_TAG: usize = 0xAC00_7E59;

#[derive(Debug, Error)]
pub enum OsError {
    #[error("Keyboard hook initialization failed: {0}")]
    HookInit(String),

    #[error("Active window/focus query failed: {0}")]
    FocusQuery(String),

    #[error("Text replacement aborted safely: {0}")]
    ReplacementAborted(String),

    #[error("Clipboard safety check failed (aborted without data loss): {0}")]
    ClipboardUnsafe(String),

    #[error("Startup registration failed: {0}")]
    Startup(String),

    #[error("Platform operation unsupported on this OS")]
    UnsupportedPlatform,
}

pub type OsResult<T> = Result<T, OsError>;

/// Normalized keystroke event pushed from the non-blocking hook into the bounded queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyEventKind {
    /// Printable Unicode character typed by the user.
    Char(char),
    /// Word-boundary delimiter (Space, Tab, Enter, punctuation), already passed to the app.
    Delimiter(char),
    /// Enter or Tab that the hook held back: the app receives it only after the word before it
    /// has been handled. A fix then edits just the word, before the key can send a chat line or
    /// move the caret to another field. Only Enter (`'\n'`) and Tab (`'\t'`) are held.
    HeldDelimiter(char),
    /// Backspace key.
    Backspace,
    /// Caret navigation or selection key (arrows, Home, End, PgUp, PgDn, Esc, Delete, Ctrl+combos).
    NavigationOrReset,
    /// Mouse click or focus change that invalidates the current word buffer and undo state.
    FocusOrMouseReset,
    /// A keystroke whose resulting text cannot be tracked exactly: a dead key or composed
    /// character, an IME key, a key producing several/non-BMP chars, or a key injected by other
    /// software. The word in progress is abandoned and is NOT corrected, so the pipeline can never
    /// delete the wrong number of characters. Tracking resumes at the next delimiter.
    Untrackable,
}

/// Sequenced input event emitted by the keyboard hook callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequencedKeyEvent {
    pub seq_id: u64,
    pub timestamp_ms: u64,
    pub kind: KeyEventKind,
}

/// Active window & control metadata used for compatibility & security gating.
/// Intentionally omits window titles to uphold privacy invariants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveWindowInfo {
    pub window_id: u64,
    pub process_name: String,
    pub window_class: String,
    /// True if the focused control is a password field (`ES_PASSWORD` or UIA `IsPassword`).
    pub is_password_field: bool,
    /// True if the target is off-limits across the UAC boundary: it runs elevated while this app does
    /// not, or its token cannot be inspected. (An elevated app may type into elevated windows.)
    pub is_elevated: bool,
    /// True if the foreground window occupies the full monitor (e.g., fullscreen game/video).
    pub is_fullscreen: bool,
}

impl Default for ActiveWindowInfo {
    fn default() -> Self {
        Self {
            window_id: 1,
            process_name: "notepad.exe".to_string(),
            window_class: "Edit".to_string(),
            is_password_field: false,
            is_elevated: false,
            is_fullscreen: false,
        }
    }
}

/// Provides live foreground window & focused control metadata.
pub trait WindowFocusProvider: Send + Sync {
    /// Cheap query used for per-keystroke gating. Implementations may cache expensive
    /// probes (e.g. UI Automation) for a very short time.
    fn active_window(&self) -> OsResult<ActiveWindowInfo>;

    /// Authoritative, never-cached query used immediately before any text is injected.
    /// Defaults to `active_window` for providers that have no cache.
    fn active_window_verified(&self) -> OsResult<ActiveWindowInfo> {
        self.active_window()
    }
}

/// Strategy used to inject text into the active window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InjectionMethod {
    UnicodeSendInput,
    GuardedClipboard,
}

/// Low-level text injector (non-clipboard primary, guarded clipboard fallback).
pub trait TextInjector: Send + Sync {
    /// Sends `count` synthetic Backspace keystrokes tagged with `SYNTHETIC_EVENT_TAG`.
    fn send_backspaces(&self, count: usize) -> OsResult<()>;

    /// Injects `text` using Unicode synthetic keystrokes (`KEYEVENTF_UNICODE`).
    fn send_unicode_text(&self, text: &str) -> OsResult<()>;

    /// Sends Ctrl+V paste (used only by guarded clipboard fallback).
    fn send_paste_shortcut(&self) -> OsResult<()>;

    /// True while Ctrl, Alt or a Windows key is physically held: synthetic Backspaces would then
    /// arrive as Ctrl+Backspace, Alt+Backspace and so on, which many editors treat differently.
    fn command_modifier_held(&self) -> bool {
        false
    }

    /// Erases `backspaces` characters and types `text` as ONE batch, so no other keystroke
    /// (the user's next key, another program's injected input) can land in between and leave
    /// the word half-replaced. The default sends the two parts separately.
    fn send_replacement(&self, backspaces: usize, text: &str) -> OsResult<()> {
        if backspaces > 0 {
            self.send_backspaces(backspaces)?;
        }
        self.send_unicode_text(text)
    }
}

/// Snapshot of plain-text clipboard contents with sequence number for race detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    pub sequence_number: u32,
    pub text: Option<String>,
    pub has_non_text_formats: bool,
    pub approx_bytes: usize,
}

/// Safe clipboard guard protecting user clipboard data against concurrent modification.
pub trait ClipboardGuard: Send + Sync {
    fn sequence_number(&self) -> u32;
    fn capture_snapshot(&self, max_bytes: usize) -> OsResult<ClipboardSnapshot>;
    fn set_text(&self, text: &str) -> OsResult<u32>;
    fn restore_snapshot(&self, snapshot: &ClipboardSnapshot, expected_seq: u32) -> OsResult<()>;
}

/// Windows startup registration status (HKCU Run key, zero admin elevation required).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartupStatus {
    Disabled,
    EnabledCurrentPath(String),
    /// Portable folder was moved; existing registry entry points to a stale path.
    EnabledStalePath {
        registered: String,
        current: String,
    },
}

/// Manages opt-in Windows login startup and portable relocation repair.
pub trait StartupRegistrar: Send + Sync {
    fn inspect(&self, current_exe: &Path) -> OsResult<StartupStatus>;
    fn enable(&self, current_exe: &Path) -> OsResult<()>;
    fn disable(&self) -> OsResult<()>;
}

/// Tray status visual state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayStatus {
    Active,
    Disabled,
    PausedInApp,
    McpActive,
    Error,
}

/// Actions triggered by the Windows notification-area system tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayMenuAction {
    ToggleEnabled,
    ToggleSuggestions,
    PauseInCurrentApp,
    /// Undo from the tray menu (the two menu clicks are tolerated).
    UndoLastCorrection,
    /// Undo from the global shortcut (nothing may have been typed or clicked since).
    UndoLastCorrectionShortcut,
    /// Ctrl+1..Ctrl+3 while the suggestions popup is visible (0-based index).
    AcceptSuggestion(u8),
    OpenSettings,
    OpenDictionaryManager,
    OpenLaboratory,
    /// Settings window, About page.
    OpenAbout,
    ShowDiagnosticsStatus,
    ToggleStartWithWindows,
    ExportConfig,
    Exit,
}
