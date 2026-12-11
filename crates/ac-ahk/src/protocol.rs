//! Wire protocol of the AutoHotkey control channel (version 1). Pure code, no I/O, so every rule
//! is unit-tested on any platform.
//!
//! One request per connection: a single line of printable ASCII, at most
//! [`MAX_REQUEST_BYTES`] bytes, `VERB [ARG]`, verbs case-insensitive, an optional trailing
//! `\r\n` / `\n`. One reply line: `OK key=value ...` or `ERR <code> <message>`.
//! Values only ever contain `[A-Za-z0-9._-]`, so a reply can be split on spaces and `=`.
//! The channel never carries typed text: no verb reads keystrokes, buffers or clipboard.

/// Bumped only on an incompatible change. Additive verbs keep version 1.
pub const PROTOCOL_VERSION: u32 = 1;
/// Longest accepted request in bytes (the longest valid request is far shorter).
pub const MAX_REQUEST_BYTES: usize = 128;
/// Longest reply in bytes.
pub const MAX_RESPONSE_BYTES: usize = 512;
/// Pipe name prefix; the Windows session id is appended so each signed-in user session has its own.
pub const PIPE_PREFIX: &str = r"\\.\pipe\WinAutoCorrect.AHK.";

/// Error codes in `ERR` replies. They match the CLI exit codes where the meaning is the same.
pub mod code {
    /// Malformed request, unknown verb or bad argument.
    pub const USAGE: u8 = 2;
    /// The running instance could not act on the request (busy or the action failed).
    pub const FAILED: u8 = 8;
}

/// Full pipe path for a Windows session.
pub fn pipe_name(session_id: u32) -> String {
    format!("{PIPE_PREFIX}{session_id}")
}

/// Every action the channel can perform. There is deliberately no verb that reads text,
/// changes files other than the settings the tray can already change, or runs programs other
/// than this app's own Settings window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Liveness check.
    Ping,
    /// App and protocol version.
    Version,
    /// On/off state and a few counters (no text).
    Status,
    /// Turn autocorrect on.
    Enable,
    /// Turn autocorrect off.
    Disable,
    /// Flip autocorrect on/off.
    Toggle,
    /// Undo the last correction (same as the tray item / hotkey).
    Undo,
    /// Pause or resume autocorrect in the app that has the keyboard focus.
    PauseApp,
    /// Open the Settings window, optionally on a section (`general`, `languages`, ...).
    Settings(Option<String>),
    /// Exit the background instance (same as tray > Exit).
    Quit,
}

impl Request {
    /// Canonical verb, as written in the docs.
    pub fn verb(&self) -> &'static str {
        match self {
            Self::Ping => "PING",
            Self::Version => "VERSION",
            Self::Status => "STATUS",
            Self::Enable => "ENABLE",
            Self::Disable => "DISABLE",
            Self::Toggle => "TOGGLE",
            Self::Undo => "UNDO",
            Self::PauseApp => "PAUSE-APP",
            Self::Settings(_) => "SETTINGS",
            Self::Quit => "QUIT",
        }
    }

    /// Wire form of the request (no line terminator).
    pub fn encode(&self) -> String {
        match self {
            Self::Settings(Some(s)) => format!("SETTINGS {s}"),
            other => other.verb().to_string(),
        }
    }
}

/// Why a request was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    TooLong,
    /// Bytes outside printable ASCII (control characters, NUL, non-ASCII).
    NotPrintableAscii,
    UnknownVerb,
    /// The verb takes no argument, or the argument is malformed.
    BadArgument,
}

impl ParseError {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Empty => "empty request",
            Self::TooLong => "request too long",
            Self::NotPrintableAscii => "request must be printable ASCII",
            Self::UnknownVerb => "unknown command",
            Self::BadArgument => "bad or unexpected argument",
        }
    }
}

/// Parses one request message.
pub fn parse_request(bytes: &[u8]) -> Result<Request, ParseError> {
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(ParseError::TooLong);
    }
    let mut b = bytes;
    if let Some(rest) = b.strip_suffix(b"\n") {
        b = rest;
    }
    if let Some(rest) = b.strip_suffix(b"\r") {
        b = rest;
    }
    if !b.iter().all(|c| (0x20..0x7f).contains(c)) {
        return Err(ParseError::NotPrintableAscii);
    }
    // Safe: printable ASCII is valid UTF-8.
    let text = std::str::from_utf8(b).map_err(|_| ParseError::NotPrintableAscii)?;
    let mut parts = text.split_ascii_whitespace();
    let verb = parts.next().ok_or(ParseError::Empty)?.to_ascii_uppercase();
    let arg = parts.next();
    if parts.next().is_some() {
        return Err(ParseError::BadArgument);
    }
    let no_arg = |r: Request| {
        if arg.is_some() {
            Err(ParseError::BadArgument)
        } else {
            Ok(r)
        }
    };
    match verb.as_str() {
        "PING" => no_arg(Request::Ping),
        "VERSION" => no_arg(Request::Version),
        "STATUS" => no_arg(Request::Status),
        "ENABLE" | "ON" => no_arg(Request::Enable),
        "DISABLE" | "OFF" => no_arg(Request::Disable),
        "TOGGLE" => no_arg(Request::Toggle),
        "UNDO" => no_arg(Request::Undo),
        "PAUSE-APP" => no_arg(Request::PauseApp),
        "QUIT" | "EXIT" => no_arg(Request::Quit),
        "SETTINGS" => match arg {
            None => Ok(Request::Settings(None)),
            Some(a) if is_section_name(a) => Ok(Request::Settings(Some(a.to_ascii_lowercase()))),
            Some(_) => Err(ParseError::BadArgument),
        },
        _ => Err(ParseError::UnknownVerb),
    }
}

/// Settings section names are short lowercase words with dashes.
fn is_section_name(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|c| c.is_ascii_alphabetic() || c == b'-')
}

/// A reply line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    Ok(Vec<(String, String)>),
    Err { code: u8, message: String },
}

impl Response {
    pub fn ok() -> Self {
        Self::Ok(Vec::new())
    }

    /// Adds a `key=value` field; both are reduced to the safe character set.
    pub fn with(mut self, key: &str, value: impl ToString) -> Self {
        if let Self::Ok(fields) = &mut self {
            fields.push((sanitize_token(key), sanitize_token(&value.to_string())));
        }
        self
    }

    pub fn err(code: u8, message: &str) -> Self {
        Self::Err {
            code,
            message: message.to_string(),
        }
    }

    pub fn from_parse_error(e: &ParseError) -> Self {
        Self::err(code::USAGE, e.message())
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }

    /// Looks up a field of an `OK` reply.
    pub fn field(&self, key: &str) -> Option<&str> {
        match self {
            Self::Ok(f) => f.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()),
            Self::Err { .. } => None,
        }
    }

    /// Wire form, newline-terminated, never longer than [`MAX_RESPONSE_BYTES`].
    pub fn encode(&self) -> String {
        let mut s = match self {
            Self::Ok(fields) => {
                let mut s = String::from("OK");
                for (k, v) in fields {
                    s.push(' ');
                    s.push_str(k);
                    s.push('=');
                    s.push_str(v);
                }
                s
            }
            Self::Err { code, message } => {
                let msg: String = message
                    .chars()
                    .map(|c| if (' '..='~').contains(&c) { c } else { ' ' })
                    .collect();
                format!("ERR {code} {}", msg.trim())
            }
        };
        if s.len() > MAX_RESPONSE_BYTES - 1 {
            s.truncate(MAX_RESPONSE_BYTES - 1);
        }
        s.push('\n');
        s
    }

    /// Parses a reply line (used by the CLI client and the tests).
    pub fn decode(line: &str) -> Option<Self> {
        let line = line.trim_end_matches(['\r', '\n']);
        if line == "OK" {
            return Some(Self::Ok(Vec::new()));
        }
        if let Some(rest) = line.strip_prefix("OK ") {
            let mut fields = Vec::new();
            for tok in rest.split(' ').filter(|t| !t.is_empty()) {
                let (k, v) = tok.split_once('=')?;
                fields.push((k.to_string(), v.to_string()));
            }
            return Some(Self::Ok(fields));
        }
        let rest = line.strip_prefix("ERR ")?;
        let (c, msg) = rest.split_once(' ').unwrap_or((rest, ""));
        Some(Self::Err {
            code: c.parse().ok()?,
            message: msg.to_string(),
        })
    }
}

/// Keeps `[A-Za-z0-9._-]`, maps anything else to `_`, caps the length at 64.
pub fn sanitize_token(s: &str) -> String {
    let t: String = s
        .chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if t.is_empty() {
        "_".into()
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_verb_case_insensitively_with_line_endings() {
        let cases: &[(&[u8], Request)] = &[
            (b"PING", Request::Ping),
            (b"ping\n", Request::Ping),
            (b"Version\r\n", Request::Version),
            (b"status", Request::Status),
            (b"enable", Request::Enable),
            (b"on", Request::Enable),
            (b"DISABLE", Request::Disable),
            (b"off", Request::Disable),
            (b"toggle", Request::Toggle),
            (b"undo", Request::Undo),
            (b"pause-app", Request::PauseApp),
            (b"settings", Request::Settings(None)),
            (
                b"SETTINGS Languages",
                Request::Settings(Some("languages".into())),
            ),
            (
                b"  settings   import-export  ",
                Request::Settings(Some("import-export".into())),
            ),
            (b"quit", Request::Quit),
            (b"exit", Request::Quit),
        ];
        for (raw, want) in cases {
            assert_eq!(parse_request(raw).as_ref(), Ok(want), "{raw:?}");
        }
    }

    #[test]
    fn encode_round_trips() {
        for r in [
            Request::Ping,
            Request::Version,
            Request::Status,
            Request::Enable,
            Request::Disable,
            Request::Toggle,
            Request::Undo,
            Request::PauseApp,
            Request::Settings(None),
            Request::Settings(Some("general".into())),
            Request::Quit,
        ] {
            assert_eq!(parse_request(r.encode().as_bytes()), Ok(r));
        }
    }

    #[test]
    fn rejects_hostile_or_malformed_input() {
        assert_eq!(parse_request(b""), Err(ParseError::Empty));
        assert_eq!(parse_request(b"   \r\n"), Err(ParseError::Empty));
        assert_eq!(
            parse_request(&[b'a'; MAX_REQUEST_BYTES + 1]),
            Err(ParseError::TooLong)
        );
        assert_eq!(parse_request(b"PING\0"), Err(ParseError::NotPrintableAscii));
        assert_eq!(
            parse_request(b"PING\nPING"),
            Err(ParseError::NotPrintableAscii)
        );
        assert_eq!(
            parse_request("STATUS \u{e9}".as_bytes()),
            Err(ParseError::NotPrintableAscii)
        );
        assert_eq!(
            parse_request(b"\x1b[2J"),
            Err(ParseError::NotPrintableAscii)
        );
        assert_eq!(parse_request(b"RUN calc.exe"), Err(ParseError::UnknownVerb));
        assert_eq!(parse_request(b"TYPE hello"), Err(ParseError::UnknownVerb));
        assert_eq!(parse_request(b"PING extra"), Err(ParseError::BadArgument));
        assert_eq!(parse_request(b"QUIT now"), Err(ParseError::BadArgument));
        assert_eq!(
            parse_request(b"SETTINGS ..\\..\\x"),
            Err(ParseError::BadArgument)
        );
        assert_eq!(parse_request(b"SETTINGS a b"), Err(ParseError::BadArgument));
        // A section can never look like a command-line flag of the Settings process.
        assert_eq!(
            parse_request(b"SETTINGS --portable-root"),
            Err(ParseError::BadArgument)
        );
        let long = format!("SETTINGS {}", "a".repeat(33));
        assert_eq!(parse_request(long.as_bytes()), Err(ParseError::BadArgument));
    }

    #[test]
    fn exhaustive_single_byte_fuzz_never_panics() {
        for b in 0u8..=255 {
            let _ = parse_request(&[b]);
            let _ = parse_request(&[b'P', b'I', b'N', b'G', b]);
        }
        // Pseudo-random byte strings (deterministic LCG; no dependency).
        let mut x: u32 = 12345;
        for len in 0..=MAX_REQUEST_BYTES + 3 {
            let v: Vec<u8> = (0..len)
                .map(|_| {
                    x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    (x >> 16) as u8
                })
                .collect();
            let _ = parse_request(&v);
        }
    }

    #[test]
    fn responses_are_single_safe_lines() {
        let r = Response::ok()
            .with("enabled", 1)
            .with("app", "evil app.exe\nERR 2 x")
            .with("", "");
        let line = r.encode();
        assert_eq!(line.matches('\n').count(), 1);
        assert!(line.ends_with('\n'));
        assert_eq!(line, "OK enabled=1 app=evil_app.exe_ERR_2_x _=_\n");
        assert_eq!(Response::decode(&line), Some(r.clone()));
        assert_eq!(r.field("enabled"), Some("1"));

        let e = Response::err(code::USAGE, "bad\r\nthing\u{7}");
        assert_eq!(e.encode(), "ERR 2 bad  thing\n");
        assert_eq!(
            Response::decode("ERR 2 bad  thing\n"),
            Some(Response::err(2, "bad  thing"))
        );

        let big = Response::ok().with("a", "x".repeat(1000));
        assert!(big.encode().len() <= MAX_RESPONSE_BYTES);
        let mut many = Response::ok();
        for i in 0..100 {
            many = many.with(&format!("k{i}"), "v".repeat(60));
        }
        assert!(many.encode().len() <= MAX_RESPONSE_BYTES);
        assert_eq!(Response::decode("garbage"), None);
        assert_eq!(Response::decode("OK novalue"), None);
        assert_eq!(Response::decode("OK"), Some(Response::ok()));
    }

    #[test]
    fn pipe_name_is_per_session() {
        assert_eq!(pipe_name(1), r"\\.\pipe\WinAutoCorrect.AHK.1");
        assert_ne!(pipe_name(1), pipe_name(2));
    }
}
