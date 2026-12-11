//! Optional AutoHotkey (AHK) integration: a small, documented control channel that the running
//! `AutoCorrect.exe` exposes ONLY when the user switches it on (`integrations.ahk_enabled`,
//! off by default).
//!
//! Invariants:
//! - **Off = absent.** Nothing in this crate runs unless the background instance starts a
//!   [`PipeServer`]: no thread, no pipe, no handle, no allocation. The CLI client only runs when
//!   the user types `AutoCorrect remote ...` or `AutoCorrect ahk status`.
//! - **Local and current user only.** A named pipe (`\\.\pipe\WinAutoCorrect.AHK.<session>`)
//!   with `PIPE_REJECT_REMOTE_CLIENTS`, an access list that grants the current user only, and,
//!   when the app runs elevated, a High integrity label so a non-elevated process cannot drive an
//!   elevated instance. No TCP/UDP socket, no network exposure.
//! - **Strict allowlist.** One short printable-ASCII command per connection
//!   ([`protocol::Request`]); everything else is rejected. No command reads typed text.
//! - **Bounded.** One pipe instance, one request at a time, small fixed buffers, 2 s I/O timeouts,
//!   and a stop event so the thread ends promptly when the setting is switched off or the app exits.

pub mod protocol;

#[cfg(windows)]
mod pipe_win;

pub use protocol::{parse_request, pipe_name, ParseError, Request, Response, PROTOCOL_VERSION};

#[cfg(windows)]
pub use pipe_win::{call, current_session_id, is_elevated, PipeServer};

/// Why the CLI client could not get a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    /// No pipe: AutoCorrect is not running in this session, or the AHK integration is off.
    NotAvailable,
    /// The pipe exists but this process may not open it (for example AutoCorrect runs elevated
    /// and this process does not, or the pipe belongs to another user).
    AccessDenied,
    /// The instance did not answer in time.
    Timeout,
    /// The reply was not a valid protocol line.
    BadReply,
    /// The AHK channel exists only on Windows.
    Unsupported,
    /// Any other OS error code.
    Os(u32),
}

impl ClientError {
    pub fn message(&self) -> String {
        match self {
            Self::NotAvailable => "AutoCorrect is not running in this Windows session, or its AutoHotkey integration is off (turn it on with: AutoCorrect ahk on).".into(),
            Self::AccessDenied => "Access denied. If AutoCorrect runs as administrator, the calling script must run as administrator too.".into(),
            Self::Timeout => "AutoCorrect did not answer in time.".into(),
            Self::BadReply => "AutoCorrect sent an unexpected reply.".into(),
            Self::Unsupported => "The AutoHotkey integration is available on Windows only.".into(),
            Self::Os(c) => format!("Windows error {c}."),
        }
    }
}

/// Default client timeout in milliseconds (waiting for the pipe plus the reply).
pub const DEFAULT_TIMEOUT_MS: u32 = 2000;

/// Pipe name for the calling process's own session (Windows), or `None` elsewhere.
pub fn own_pipe_name() -> Option<String> {
    #[cfg(windows)]
    {
        current_session_id().map(pipe_name)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Whether this process runs elevated (administrator). The pipe of an elevated app accepts
/// elevated clients only.
pub fn process_elevated() -> bool {
    #[cfg(windows)]
    {
        is_elevated()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Sends one request to the running instance and returns its reply.
pub fn send(request: &Request, timeout_ms: u32) -> Result<Response, ClientError> {
    #[cfg(windows)]
    {
        let name = own_pipe_name().ok_or(ClientError::Os(0))?;
        let line = call(&name, request.encode().as_bytes(), timeout_ms)?;
        Response::decode(&line).ok_or(ClientError::BadReply)
    }
    #[cfg(not(windows))]
    {
        let _ = (request, timeout_ms);
        Err(ClientError::Unsupported)
    }
}
