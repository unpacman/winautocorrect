//! Optional one-shot local-only MCP (Model Context Protocol) dictionary server.
//!
//! Security & Lifecycle Invariants:
//! - **Disabled by default**: zero threads, zero sockets, zero memory overhead when off.
//! - **Explicit user authorization**: starts only when explicitly invoked by the user,
//!   minting a fresh 256-bit per-session bearer token.
//! - **Strictly scoped**: ONLY dictionary operations (`dict_inspect`, `dict_search`,
//!   `dict_stage_add_word`, `dict_stage_remove_word`, `dict_stage_add_rule`,
//!   `dict_stage_remove_rule`, `dict_check_conflicts`, `dict_preview`, `dict_commit`,
//!   `dict_finish_session`). Never executes arbitrary commands, accesses arbitrary files,
//!   or modifies binaries.
//! - **One-shot lifecycle**: shuts down completely on `dict_finish_session`, explicit stop,
//!   or application exit, leaving zero lingering listeners or background threads.

pub mod agent;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use thiserror::Error;

use ac_core::{detect_conflicts, ConflictReport, CorrectionRule, LayeredDictionary};

#[derive(Debug, Error)]
pub enum McpError {
    #[error("MCP server is already running")]
    AlreadyRunning,
    #[error("MCP server is not running")]
    NotRunning,
    #[error("Unauthorized MCP request")]
    Unauthorized,
    #[error("Request exceeds maximum allowed bytes ({0})")]
    RequestTooLarge(usize),
    #[error("Unknown or forbidden MCP tool '{0}'")]
    ForbiddenTool(String),
    #[error("Validation failed: {0}")]
    Validation(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type McpResult<T> = Result<T, McpError>;

/// Strictly allowlisted dictionary-only MCP operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum McpDictionaryRequest {
    DictInspect,
    DictSearch { query: String },
    DictStageAddWord { word: String },
    DictStageRemoveWord { word: String },
    DictStageAddRule { rule: CorrectionRule },
    DictStageRemoveRule { id: String },
    DictCheckConflicts,
    DictPreview,
    DictCommit,
    DictFinishSession,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthenticatedMcpEnvelope {
    pub token: String,
    pub request: McpDictionaryRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpResponse {
    pub ok: bool,
    pub message: String,
    pub payload: serde_json::Value,
    pub session_closed: bool,
}

/// Callback trait allowing `ac-mcp` to apply validated dictionary transactions
/// through the shared `ac-service` layer without circular dependencies.
pub trait DictionaryTransactionHost: Send + Sync {
    fn snapshot_dictionary(&self) -> LayeredDictionary;
    fn commit_dictionary_changes(
        &self,
        add_words: Vec<String>,
        remove_words: Vec<String>,
        add_rules: Vec<CorrectionRule>,
        remove_rule_ids: Vec<String>,
    ) -> Result<(), String>;
}

#[derive(Debug, Default)]
struct StagedChanges {
    add_words: Vec<String>,
    remove_words: Vec<String>,
    add_rules: Vec<CorrectionRule>,
    remove_rule_ids: Vec<String>,
}

/// Active one-shot MCP server handle. Dropping or calling `stop()` guarantees
/// full listener and worker thread teardown.
pub struct OneShotMcpServer {
    addr: SocketAddr,
    session_token: String,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl OneShotMcpServer {
    /// Starts a local-only (`127.0.0.1`) one-shot MCP server bound to `port` (0 = ephemeral).
    pub fn start(
        port: u16,
        max_request_bytes: usize,
        one_shot: bool,
        host: Arc<dyn DictionaryTransactionHost>,
    ) -> McpResult<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;

        let mut raw_token = [0u8; 32];
        // Fail closed: never start a session with a predictable token.
        getrandom::fill(&mut raw_token).map_err(std::io::Error::other)?;
        let session_token = URL_SAFE_NO_PAD.encode(raw_token);

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = Arc::clone(&shutdown);
        let token_clone = session_token.clone();
        let staged = Arc::new(Mutex::new(StagedChanges::default()));

        let handle = thread::Builder::new()
            .name("ac-mcp-oneshot".into())
            .spawn(move || {
                while !shutdown_clone.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, peer)) => {
                            if !peer.ip().is_loopback() {
                                continue;
                            }
                            // Windows: accepted sockets inherit the listener's non-blocking mode (Unix does not),
                            // which made read_line fail instantly and drop the client. Force blocking I/O.
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

                            let mut line = String::new();
                            // Strictly cap stream read BEFORE allocation to prevent OOM DoS
                            let mut limited =
                                (&stream).take((max_request_bytes as u64).saturating_add(1));
                            let mut reader = BufReader::new(&mut limited);
                            match reader.read_line(&mut line) {
                                Ok(n) if n > 0 && n <= max_request_bytes => {
                                    let resp = handle_json_line(
                                        &line,
                                        &token_clone,
                                        one_shot,
                                        &host,
                                        &staged,
                                        &shutdown_clone,
                                    );
                                    if let Ok(out) = serde_json::to_string(&resp) {
                                        let _ = stream.write_all(out.as_bytes());
                                        let _ = stream.write_all(b"\n");
                                        let _ = stream.flush();
                                    }
                                }
                                Ok(n) if n > max_request_bytes => {
                                    let resp = McpResponse {
                                        ok: false,
                                        message: format!(
                                            "Request exceeded {} byte limit",
                                            max_request_bytes
                                        ),
                                        payload: serde_json::Value::Null,
                                        session_closed: false,
                                    };
                                    if let Ok(out) = serde_json::to_string(&resp) {
                                        let _ = stream.write_all(out.as_bytes());
                                        let _ = stream.write_all(b"\n");
                                    }
                                }
                                _ => {}
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(25));
                        }
                        Err(_) => break,
                    }
                }
            })?;

        Ok(Self {
            addr,
            session_token,
            shutdown,
            handle: Some(handle),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn session_token(&self) -> &str {
        &self.session_token
    }

    pub fn is_running(&self) -> bool {
        !self.shutdown.load(Ordering::Acquire)
    }

    /// Cleanly terminates the listener and joins the worker thread.
    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for OneShotMcpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn handle_json_line(
    line: &str,
    expected_token: &str,
    one_shot: bool,
    host: &Arc<dyn DictionaryTransactionHost>,
    staged: &Arc<Mutex<StagedChanges>>,
    shutdown: &Arc<AtomicBool>,
) -> McpResponse {
    let env: AuthenticatedMcpEnvelope = match serde_json::from_str(line.trim()) {
        Ok(e) => e,
        Err(e) => {
            return McpResponse {
                ok: false,
                message: format!("Invalid MCP request JSON: {}", e),
                payload: serde_json::Value::Null,
                session_closed: false,
            };
        }
    };

    // Constant-time-style byte comparison for session bearer token
    if !constant_time_eq(env.token.as_bytes(), expected_token.as_bytes()) {
        return McpResponse {
            ok: false,
            message: "Unauthorized: invalid MCP session token.".into(),
            payload: serde_json::Value::Null,
            session_closed: false,
        };
    }

    match env.request {
        McpDictionaryRequest::DictInspect => {
            let dict = host.snapshot_dictionary();
            McpResponse {
                ok: true,
                message: "Dictionary summary retrieved.".into(),
                payload: serde_json::json!({
                    "built_in_vocab_count": dict.built_in_vocab.len(),
                    "built_in_rules_count": dict.built_in_rules.len(),
                    "user_words_count": dict.user_accepted_words.len(),
                    "user_rules_count": dict.user_rules.len(),
                    "user_exceptions_count": dict.user_exceptions.len(),
                }),
                session_closed: false,
            }
        }
        McpDictionaryRequest::DictSearch { query } => {
            let dict = host.snapshot_dictionary();
            let matches: Vec<_> = dict
                .search_rules(&query)
                .into_iter()
                .take(100)
                .map(|(layer, rule)| serde_json::json!({ "layer": layer, "rule": rule }))
                .collect();
            McpResponse {
                ok: true,
                message: format!("Found {} matching rule(s).", matches.len()),
                payload: serde_json::Value::Array(matches),
                session_closed: false,
            }
        }
        McpDictionaryRequest::DictStageAddWord { word } => {
            let clean = word.trim().to_string();
            if clean.is_empty() || clean.chars().count() > 64 {
                return McpResponse {
                    ok: false,
                    message: "Word must be 1..=64 characters.".into(),
                    payload: serde_json::Value::Null,
                    session_closed: false,
                };
            }
            let mut g = staged.lock();
            if g.add_words.len() >= 10_000 {
                return McpResponse {
                    ok: false,
                    message: "Staged word queue limit (10,000) reached.".into(),
                    payload: serde_json::Value::Null,
                    session_closed: false,
                };
            }
            g.add_words.push(clean.clone());
            McpResponse {
                ok: true,
                message: format!("Staged word '{}' for preview/commit.", clean),
                payload: serde_json::Value::Null,
                session_closed: false,
            }
        }
        McpDictionaryRequest::DictStageRemoveWord { word } => {
            staged.lock().remove_words.push(word.trim().to_string());
            McpResponse {
                ok: true,
                message: "Staged word removal.".into(),
                payload: serde_json::Value::Null,
                session_closed: false,
            }
        }
        McpDictionaryRequest::DictStageAddRule { rule } => {
            if rule.id.trim().is_empty()
                || rule.source.trim().is_empty()
                || rule.replacement.trim().is_empty()
            {
                return McpResponse {
                    ok: false,
                    message: "Rule id, source, and replacement must be non-empty.".into(),
                    payload: serde_json::Value::Null,
                    session_closed: false,
                };
            }
            let mut g = staged.lock();
            if g.add_rules.len() >= 10_000 {
                return McpResponse {
                    ok: false,
                    message: "Staged rule queue limit (10,000) reached.".into(),
                    payload: serde_json::Value::Null,
                    session_closed: false,
                };
            }
            g.add_rules.push(rule);
            McpResponse {
                ok: true,
                message: "Staged rule addition.".into(),
                payload: serde_json::Value::Null,
                session_closed: false,
            }
        }
        McpDictionaryRequest::DictStageRemoveRule { id } => {
            staged.lock().remove_rule_ids.push(id);
            McpResponse {
                ok: true,
                message: "Staged rule removal.".into(),
                payload: serde_json::Value::Null,
                session_closed: false,
            }
        }
        McpDictionaryRequest::DictCheckConflicts => {
            let report = build_staged_conflict_report(host, &staged.lock());
            McpResponse {
                ok: !report.has_errors(),
                message: format!(
                    "Conflict check complete: {} error(s), {} warning(s).",
                    report.error_count(),
                    report.warning_count()
                ),
                payload: serde_json::to_value(report).unwrap_or(serde_json::Value::Null),
                session_closed: false,
            }
        }
        McpDictionaryRequest::DictPreview => {
            let guard = staged.lock();
            let report = build_staged_conflict_report(host, &guard);
            McpResponse {
                ok: true,
                message: "Preview of staged dictionary transaction.".into(),
                payload: serde_json::json!({
                    "add_words": guard.add_words,
                    "remove_words": guard.remove_words,
                    "add_rules": guard.add_rules,
                    "remove_rule_ids": guard.remove_rule_ids,
                    "conflicts": report,
                }),
                session_closed: false,
            }
        }
        McpDictionaryRequest::DictCommit => {
            let guard = staged.lock();
            let report = build_staged_conflict_report(host, &guard);
            if report.has_errors() {
                return McpResponse {
                    ok: false,
                    message: "Commit blocked: staged rules contain conflict errors.".into(),
                    payload: serde_json::to_value(report).unwrap_or(serde_json::Value::Null),
                    session_closed: false,
                };
            }
            let add_words = guard.add_words.clone();
            let remove_words = guard.remove_words.clone();
            let add_rules = guard.add_rules.clone();
            let remove_rule_ids = guard.remove_rule_ids.clone();
            drop(guard);

            match host.commit_dictionary_changes(
                add_words,
                remove_words,
                add_rules,
                remove_rule_ids,
            ) {
                Ok(()) => {
                    let mut g = staged.lock();
                    g.add_words.clear();
                    g.remove_words.clear();
                    g.add_rules.clear();
                    g.remove_rule_ids.clear();
                    drop(g);
                    if one_shot {
                        shutdown.store(true, Ordering::Release);
                    }
                    McpResponse {
                        ok: true,
                        message: if one_shot {
                            "Dictionary transaction committed. One-shot MCP server shutting down."
                                .into()
                        } else {
                            "Dictionary transaction committed.".into()
                        },
                        payload: serde_json::Value::Null,
                        session_closed: one_shot,
                    }
                }
                Err(e) => McpResponse {
                    ok: false,
                    message: format!("Commit failed (staged changes preserved): {}", e),
                    payload: serde_json::Value::Null,
                    session_closed: false,
                },
            }
        }
        McpDictionaryRequest::DictFinishSession => {
            shutdown.store(true, Ordering::Release);
            McpResponse {
                ok: true,
                message: "MCP session closed cleanly.".into(),
                payload: serde_json::Value::Null,
                session_closed: true,
            }
        }
    }
}

fn build_staged_conflict_report(
    host: &Arc<dyn DictionaryTransactionHost>,
    staged: &StagedChanges,
) -> ConflictReport {
    let dict = host.snapshot_dictionary();
    let staged_ids: std::collections::HashSet<&str> =
        staged.add_rules.iter().map(|r| r.id.as_str()).collect();
    let mut rules: Vec<CorrectionRule> = dict
        .user_rules
        .into_iter()
        .filter(|r| !staged.remove_rule_ids.contains(&r.id) && !staged_ids.contains(r.id.as_str()))
        .collect();
    rules.extend(staged.add_rules.iter().cloned());
    detect_conflicts(&rules, Some(&dict.built_in_vocab))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
