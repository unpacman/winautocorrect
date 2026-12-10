//! Standards-based MCP server for AI agents ("agent server").
//!
//! * Speaks JSON-RPC 2.0 over stdio (newline-delimited). Supports BOTH the legacy handshake
//!   (`initialize` -> `instructions`, protocol versions 2024-11-05 .. 2025-11-25) and the
//!   stateless 2026-07-28 revision (`server/discover`, per-request `_meta`, `resultType`,
//!   `ttlMs`/`cacheScope`), so it works with whichever client the user has.
//! * Self-describing: server `instructions`, guide resources, and workflow prompts give an
//!   agent everything it needs on connect.
//! * Safe by construction: every modifying tool runs validate -> plan -> (preview) -> backup ->
//!   apply, fails closed if the backup fails, restores the backup automatically if the apply
//!   fails, skips backups for no-op calls, and is capped per session.
//!
//! The server knows nothing about the application; it talks to an [`AgentHost`].

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Map, Value};

pub const SUPPORTED_VERSIONS: [&str; 5] = [
    "2026-07-28",
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];
/// Newest revision that still uses the `initialize` handshake.
const LEGACY_LATEST: &str = "2025-11-25";
/// Hard cap on modifying calls per server process (runaway-agent protection).
pub const MAX_MUTATIONS_PER_SESSION: usize = 100;
/// Hard cap on one JSON-RPC message.
pub const MAX_MESSAGE_BYTES: usize = 512 * 1024;

const GUIDE_OVERVIEW: &str = include_str!("../guide/overview.md");
const GUIDE_WORKFLOWS: &str = include_str!("../guide/workflows.md");
const GUIDE_SETTINGS: &str = include_str!("../guide/settings.md");
const GUIDE_SAFETY: &str = include_str!("../guide/safety.md");
const GUIDE_MERGE: &str = include_str!("../guide/merge-policy.md");

pub const SERVER_INSTRUCTIONS: &str = "\
WinAutoCorrect is an offline, system-wide autocorrect app (English + Romanized Hindi). You are connected to its \
management server. FIRST call `autocorrect_get_started` (or read the `autocorrect://guide/*` resources) - it explains \
the app, the presets, the workflows and the safety rules. Key rules: (1) never change a correct word; (2) all changes are \
additive and merged into the user's existing settings, never overwriting them; (3) every change is backed up first \
(rolling, default 4) and can be undone with `autocorrect_restore_backup`; (4) risky tools preview first - show the user \
the diff and apply only after they agree; (5) use the network (dictionary updates) only when the user asks; (6) \
password/sensitive-app exclusions, update sources and keys cannot be changed through MCP.";

/// A modification an agent asked for.
#[derive(Debug, Clone)]
pub enum AgentOp {
    Settings(Map<String, Value>),
    AddWords(Vec<String>),
    RemoveWords(Vec<String>),
    AddRules(Vec<(String, String)>),
    UpdateDictionaries(Vec<String>),
    RollbackDictionary(String),
    RestoreBackup(String),
}

/// Result of validating an operation WITHOUT changing anything.
#[derive(Debug, Clone)]
pub struct Plan {
    /// Number of real changes the operation would make (0 = nothing to do, no backup needed).
    pub changes: usize,
    /// Human/agent-readable preview (diff, skipped items, conflicts).
    pub preview: Value,
}

/// Everything the server needs from the application.
pub trait AgentHost: Send + Sync {
    fn status(&self) -> Value;
    fn settings(&self) -> Value;
    fn check_text(&self, text: &str) -> Value;
    fn personal_dictionary(&self) -> Value;
    fn list_backups(&self) -> Value;
    /// Validates `op` without side effects. `Err` = invalid request (reported to the agent).
    fn plan(&self, op: &AgentOp) -> Result<Plan, String>;
    /// Takes the pre-change backup; returns its id. The server aborts the change if this fails.
    fn backup_before(&self, tool: &str) -> Result<String, String>;
    /// Performs the change (the plan was already validated and the backup taken).
    fn apply(&self, op: &AgentOp) -> Result<Value, String>;
    /// Restores a backup (used for the automatic undo of a failed apply).
    fn restore(&self, backup_id: &str) -> Result<(), String>;
}

pub struct AgentServer<'a> {
    host: &'a dyn AgentHost,
    version: String,
    mutations: AtomicUsize,
}

fn ok(id: &Value, mut result: Value) -> String {
    if let Some(o) = result.as_object_mut() {
        o.entry("resultType").or_insert(json!("complete"));
    }
    json!({"jsonrpc":"2.0","id":id,"result":result}).to_string()
}

fn err(id: &Value, code: i64, msg: &str, data: Option<Value>) -> String {
    let mut e = json!({"code":code,"message":msg});
    if let Some(d) = data {
        e["data"] = d;
    }
    json!({"jsonrpc":"2.0","id":id,"error":e}).to_string()
}

fn text_result(structured: Value, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(&structured).unwrap_or_else(|_| "{}".into());
    json!({
        "content": [{"type":"text","text": text}],
        "structuredContent": structured,
        "isError": is_error
    })
}

#[derive(Clone, Copy)]
struct Hints {
    read_only: bool,
    destructive: bool,
    idempotent: bool,
    open_world: bool,
}

impl Hints {
    const fn new(read_only: bool, destructive: bool, idempotent: bool, open_world: bool) -> Self {
        Self {
            read_only,
            destructive,
            idempotent,
            open_world,
        }
    }
}

fn tool_def(name: &str, title: &str, desc: &str, schema: Value, h: Hints) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": desc,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": h.read_only,
            "destructiveHint": h.destructive,
            "idempotentHint": h.idempotent,
            "openWorldHint": h.open_world
        }
    })
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":props,"required":required,"additionalProperties":false})
}

impl<'a> AgentServer<'a> {
    pub fn new(host: &'a dyn AgentHost, app_version: &str) -> Self {
        Self {
            host,
            version: app_version.to_string(),
            mutations: AtomicUsize::new(0),
        }
    }

    fn server_info(&self) -> Value {
        json!({"name":"winautocorrect","title":"WinAutoCorrect","version":self.version})
    }

    fn caps() -> Value {
        json!({"tools":{"listChanged":false},"resources":{"subscribe":false,"listChanged":false},"prompts":{"listChanged":false}})
    }

    fn cache_meta(&self, mut v: Value) -> Value {
        // Dynamic data: do not let intermediaries cache; short freshness hint only.
        v["ttlMs"] = json!(0);
        v["cacheScope"] = json!("private");
        v
    }

    pub fn tools(&self) -> Vec<Value> {
        let s = |d: &str| json!({"type":"string","description":d});
        let strs = |d: &str, max: usize| json!({"type":"array","items":{"type":"string"},"maxItems":max,"description":d});
        vec![
            tool_def("autocorrect_get_started", "Get started (read first)", "Returns how the app works, the presets, workflows and safety rules, plus the current state. Call this first.", obj(json!({}), &[]), Hints::new(true, false, true, false)),
            tool_def("autocorrect_get_status", "Get status", "Current status: enabled, languages and dictionary revisions, personal dictionary size, backups, last update check.", obj(json!({}), &[]), Hints::new(true, false, true, false)),
            tool_def("autocorrect_get_settings", "Get settings", "All current settings plus which keys agents may edit, with types and ranges.", obj(json!({}), &[]), Hints::new(true, false, true, false)),
            tool_def("autocorrect_check_text", "Check what would be corrected", "Dry-run the correction engine on text. Changes nothing. Shows corrected text and per-word decisions.", obj(json!({"text": s("Text to analyze (max 2000 characters)")}), &["text"]), Hints::new(true, false, true, false)),
            tool_def("autocorrect_list_personal_dictionary", "List personal dictionary", "The user's personal words and protected (keep-as-typed) spellings.", obj(json!({}), &[]), Hints::new(true, false, true, false)),
            tool_def("autocorrect_list_backups", "List backups", "Available backups, newest first. Backups labelled mcp:* were taken before an agent change.", obj(json!({}), &[]), Hints::new(true, false, true, false)),
            tool_def("autocorrect_add_words", "Add words to the personal dictionary", "Additively add words the user wants kept exactly as typed (names, brands, jargon, slang). Existing entries are skipped. A backup is taken first. Applies immediately unless apply=false.", obj(json!({"words": strs("Words to add (max 200, each 2-40 letters)", 200), "apply": {"type":"boolean","default":true,"description":"false = preview only"}}), &["words"]), Hints::new(false, false, true, false)),
            tool_def("autocorrect_remove_words", "Remove words from the personal dictionary", "Remove words from the user's personal dictionary only (never built-in data). Backup first.", obj(json!({"words": strs("Words to remove (max 200)", 200), "apply": {"type":"boolean","default":true}}), &["words"]), Hints::new(false, true, true, false)),
            tool_def("autocorrect_add_rules", "Add personal correction rules", "Additively add typo/shortcut rules {from,to}. Existing rules are never overwritten (conflicts are reported); rules whose 'from' is a valid word are rejected. Backup first.", obj(json!({"rules": {"type":"array","maxItems":100,"items": obj(json!({"from": s("Text to replace (one word)"), "to": s("Replacement")}), &["from","to"])}, "apply": {"type":"boolean","default":true}}), &["rules"]), Hints::new(false, false, true, false)),
            tool_def("autocorrect_update_settings", "Change settings (preview first)", "Patch allow-listed settings; every other setting stays as is. DEFAULT IS PREVIEW (apply=false): show the user the diff and call again with apply=true after they agree. Backup first. See autocorrect://guide/settings.", obj(json!({"changes": {"type":"object","description":"Dotted key -> new value, e.g. {\"aggressiveness\":\"conservative\"}"}, "apply": {"type":"boolean","default":false}}), &["changes"]), Hints::new(false, false, true, false)),
            tool_def("autocorrect_update_dictionaries", "Update dictionaries (uses the network)", "Check for and install signed, additive dictionary updates. Only when the user asked. Without apply=true and confirm_network=true it only returns a plan. Backup first; applied live; one-step rollback available.", obj(json!({"languages": strs("Limit to these language codes, e.g. en-US", 32), "apply": {"type":"boolean","default":false}, "confirm_network": {"type":"boolean","default":false,"description":"The user agreed that the app may contact the update server"}}), &[]), Hints::new(false, false, true, true)),
            tool_def("autocorrect_rollback_dictionary", "Roll back a dictionary update", "Revert a language to its previous updated revision (run again to move forward). Preview by default.", obj(json!({"language": s("Language code, e.g. en-US"), "apply": {"type":"boolean","default":false}}), &["language"]), Hints::new(false, false, true, false)),
            tool_def("autocorrect_restore_backup", "Restore a backup", "Restore settings and personal dictionaries from a backup. Preview by default; a safety backup of the current state is taken first so the restore can be undone.", obj(json!({"backup_id": s("Id from autocorrect_list_backups"), "apply": {"type":"boolean","default":false}}), &["backup_id"]), Hints::new(false, true, false, false)),
        ]
    }

    fn resource_list() -> Vec<Value> {
        let md = |uri: &str, name: &str, title: &str, desc: &str, prio: f64| json!({"uri":uri,"name":name,"title":title,"description":desc,"mimeType":"text/markdown","annotations":{"audience":["assistant"],"priority":prio}});
        vec![
            md(
                "autocorrect://guide/overview",
                "overview",
                "How WinAutoCorrect works",
                "Pipeline, data layers, presets. Read first.",
                1.0,
            ),
            md(
                "autocorrect://guide/workflows",
                "workflows",
                "Common workflows",
                "Step-by-step recipes (add words, fix a correction, update dictionaries...).",
                0.9,
            ),
            md(
                "autocorrect://guide/settings",
                "settings",
                "Settings reference",
                "Editable keys, ranges, defaults, and what is protected.",
                0.8,
            ),
            md(
                "autocorrect://guide/safety",
                "safety",
                "Safety rules for agents",
                "Do / do not list.",
                1.0,
            ),
            md(
                "autocorrect://guide/merge-policy",
                "merge-policy",
                "How changes merge",
                "Additive merging, conflicts, backups.",
                0.8,
            ),
            json!({"uri":"autocorrect://state/status","name":"status","title":"Current status","description":"Live status (JSON).","mimeType":"application/json","annotations":{"audience":["assistant"],"priority":0.7}}),
            json!({"uri":"autocorrect://state/backups","name":"backups","title":"Backups","description":"Available backups (JSON).","mimeType":"application/json","annotations":{"audience":["assistant"],"priority":0.5}}),
        ]
    }

    fn read_resource(&self, uri: &str) -> Option<(String, &'static str)> {
        Some(match uri {
            "autocorrect://guide/overview" => (GUIDE_OVERVIEW.to_string(), "text/markdown"),
            "autocorrect://guide/workflows" => (GUIDE_WORKFLOWS.to_string(), "text/markdown"),
            "autocorrect://guide/settings" => (GUIDE_SETTINGS.to_string(), "text/markdown"),
            "autocorrect://guide/safety" => (GUIDE_SAFETY.to_string(), "text/markdown"),
            "autocorrect://guide/merge-policy" => (GUIDE_MERGE.to_string(), "text/markdown"),
            "autocorrect://state/status" => (self.host.status().to_string(), "application/json"),
            "autocorrect://state/backups" => {
                (self.host.list_backups().to_string(), "application/json")
            }
            _ => return None,
        })
    }

    pub fn prompts() -> Vec<Value> {
        let p = |n: &str, t: &str, d: &str, args: Value| json!({"name":n,"title":t,"description":d,"arguments":args});
        vec![
            p(
                "first_time_setup",
                "First-time setup",
                "Walk a new user through checking the app and choosing sensible settings.",
                json!([]),
            ),
            p(
                "update_dictionaries",
                "Update dictionaries",
                "Safely update the English/Hinglish dictionaries (network, with consent).",
                json!([]),
            ),
            p(
                "add_my_vocabulary",
                "Add my vocabulary",
                "Add names/brands/jargon so they are never corrected.",
                json!([{"name":"words","description":"Words to add (comma separated)","required":true}]),
            ),
            p(
                "stop_a_wrong_correction",
                "Stop a wrong correction",
                "Find out why a word is being changed and stop it safely.",
                json!([{"name":"text","description":"Sentence where the wrong correction happens","required":true}]),
            ),
            p(
                "tune_aggressiveness",
                "Tune aggressiveness",
                "Pick conservative/balanced/aggressive with a preview.",
                json!([{"name":"goal","description":"e.g. 'fewer unwanted changes' or 'fix more typos'","required":false}]),
            ),
            p(
                "reduce_memory_use",
                "Reduce memory use",
                "Configure memory scale-down safely.",
                json!([]),
            ),
            p(
                "undo_recent_changes",
                "Undo recent agent changes",
                "Review backups and restore a previous state.",
                json!([]),
            ),
        ]
    }

    fn prompt_text(name: &str, args: &Map<String, Value>) -> Option<String> {
        let arg = |k: &str| {
            args.get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(500)
                .collect::<String>()
        };
        Some(match name {
            "first_time_setup" => "Help me set up WinAutoCorrect. 1) Call autocorrect_get_started and summarize in plain language what the app does and its current state. 2) Call autocorrect_get_settings. 3) Explain the three aggressiveness presets and recommend one for me, but change nothing without showing me the preview and getting my OK. 4) Ask whether I have names/jargon to add to my personal dictionary.".to_string(),
            "update_dictionaries" => "Update my dictionaries safely. 1) Call autocorrect_get_status to see revisions and whether an update source is configured. 2) Call autocorrect_update_dictionaries with no arguments to get the plan and tell me which server would be contacted. 3) Only after I confirm, call it with apply=true and confirm_network=true. 4) Summarize what was added. 5) If something looks wrong, offer autocorrect_rollback_dictionary. Never invent URLs or keys.".to_string(),
            "add_my_vocabulary" => format!("Add these words to my personal dictionary so they are never corrected: {}. First use autocorrect_check_text to see which are currently changed, then call autocorrect_add_words, then verify with autocorrect_check_text, and tell me the backup id.", arg("words")),
            "stop_a_wrong_correction" => format!("This text gets wrongly corrected: \"{}\". Use autocorrect_check_text to find which word is changed and why. Propose the smallest fix (usually autocorrect_add_words for that word), apply it after telling me, then re-check and report the backup id.", arg("text")),
            "tune_aggressiveness" => format!("My goal: {}. Call autocorrect_get_settings, recommend a preset, call autocorrect_update_settings with apply=false and show me the diff. Apply only after I agree.", arg("goal")),
            "reduce_memory_use" => "Help me reduce memory use. Call autocorrect_get_settings, explain resources.auto_scale_down and memory_threshold_percent (all off by default), preview a change with autocorrect_update_settings, and apply only after I agree.".to_string(),
            "undo_recent_changes" => "Help me undo recent changes. Call autocorrect_list_backups, explain which mcp:* backups exist and what each was for, preview a restore with autocorrect_restore_backup (apply=false), and restore only after I choose one.".to_string(),
            _ => return None,
        })
    }

    /// Handles one JSON-RPC message line. Returns the response line, or `None` for notifications.
    pub fn handle(&self, line: &str) -> Option<String> {
        if line.len() > MAX_MESSAGE_BYTES {
            return Some(err(&Value::Null, -32600, "message too large", None));
        }
        let v: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => return Some(err(&Value::Null, -32700, "parse error", None)),
        };
        let Some(o) = v.as_object() else {
            return Some(err(
                &Value::Null,
                -32600,
                "batch or non-object requests are not supported",
                None,
            ));
        };
        let id = o.get("id").cloned();
        let Some(method) = o.get("method").and_then(Value::as_str) else {
            return id.map(|i| err(&i, -32600, "missing method", None));
        };
        let Some(id) = id else {
            return None; // notification (initialized, cancelled, ...): no response
        };
        let params = o.get("params").cloned().unwrap_or(Value::Null);

        // 2026-07-28: every request may carry its protocol version in _meta.
        if let Some(pv) = params
            .pointer("/_meta/io.modelcontextprotocol~1protocolVersion")
            .and_then(Value::as_str)
        {
            if !SUPPORTED_VERSIONS.contains(&pv) {
                return Some(err(
                    &id,
                    -32022,
                    "UnsupportedProtocolVersion",
                    Some(json!({"supported": SUPPORTED_VERSIONS, "requested": pv})),
                ));
            }
        }

        let meta = json!({"io.modelcontextprotocol/serverInfo": self.server_info()});
        let with_meta = |mut r: Value| {
            r["_meta"] = meta.clone();
            r
        };

        let out = match method {
            "initialize" => {
                let requested = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
                let chosen = if SUPPORTED_VERSIONS.contains(&requested) { requested } else { LEGACY_LATEST };
                with_meta(json!({"protocolVersion": chosen, "capabilities": Self::caps(), "serverInfo": self.server_info(), "instructions": SERVER_INSTRUCTIONS}))
            }
            "server/discover" => with_meta(self.cache_meta(json!({"supportedVersions": SUPPORTED_VERSIONS, "capabilities": Self::caps(), "serverInfo": self.server_info(), "instructions": SERVER_INSTRUCTIONS}))),
            "ping" => json!({}),
            "tools/list" => with_meta(self.cache_meta(json!({"tools": self.tools()}))),
            "resources/list" => with_meta(self.cache_meta(json!({"resources": Self::resource_list()}))),
            "resources/templates/list" => with_meta(self.cache_meta(json!({"resourceTemplates": []}))),
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
                match self.read_resource(uri) {
                    Some((text, mime)) => with_meta(self.cache_meta(json!({"contents":[{"uri":uri,"mimeType":mime,"text":text}]}))),
                    None => return Some(err(&id, -32602, "resource not found", Some(json!({"uri": uri})))),
                }
            }
            "prompts/list" => with_meta(self.cache_meta(json!({"prompts": Self::prompts()}))),
            "prompts/get" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let empty = Map::new();
                let args = params.get("arguments").and_then(Value::as_object).unwrap_or(&empty);
                match Self::prompt_text(name, args) {
                    Some(t) => with_meta(json!({"description": name, "messages":[{"role":"user","content":{"type":"text","text":t}}]})),
                    None => return Some(err(&id, -32602, "unknown prompt", Some(json!({"name": name})))),
                }
            }
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let empty = Map::new();
                let args = params.get("arguments").and_then(Value::as_object).unwrap_or(&empty);
                with_meta(self.call_tool(name, args))
            }
            _ => return Some(err(&id, -32601, "method not found", Some(json!({"method": method})))),
        };
        Some(ok(&id, out))
    }

    fn get_started(&self) -> Value {
        json!({
            "read_this_first": "WinAutoCorrect agent guide",
            "overview": GUIDE_OVERVIEW,
            "workflows": GUIDE_WORKFLOWS,
            "safety_rules": GUIDE_SAFETY,
            "merge_policy": GUIDE_MERGE,
            "settings_reference": "see resource autocorrect://guide/settings or call autocorrect_get_settings",
            "current_status": self.host.status(),
        })
    }

    fn bad(msg: impl Into<String>) -> Value {
        text_result(json!({"ok": false, "error": msg.into()}), true)
    }

    fn str_list(args: &Map<String, Value>, key: &str, max: usize) -> Result<Vec<String>, String> {
        let arr = args
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("'{key}' must be an array of strings"))?;
        if arr.is_empty() || arr.len() > max {
            return Err(format!("'{key}' must contain 1..={max} items"));
        }
        arr.iter()
            .map(|x| x.as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s.chars().count() <= 64 && !s.chars().any(char::is_control)).ok_or_else(|| format!("'{key}' items must be non-empty text (max 64 chars, no control characters)")))
            .collect()
    }

    fn flag(args: &Map<String, Value>, key: &str, default: bool) -> bool {
        args.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    /// The safety pipeline shared by every modifying tool.
    fn run_mutation(
        &self,
        tool: &str,
        op: AgentOp,
        apply: bool,
        extra_gate: Option<&str>,
    ) -> Value {
        let plan = match self.host.plan(&op) {
            Ok(p) => p,
            Err(e) => return Self::bad(e),
        };
        if !apply {
            return text_result(
                json!({"ok": true, "applied": false, "preview": plan.preview, "changes": plan.changes, "next_step": "Show the user this preview. Call the same tool again with apply=true once they agree."}),
                false,
            );
        }
        if let Some(gate) = extra_gate {
            return Self::bad(gate);
        }
        if plan.changes == 0 {
            return text_result(
                json!({"ok": true, "applied": false, "changes": 0, "message": "Nothing to change; no backup was taken.", "details": plan.preview}),
                false,
            );
        }
        if self.mutations.fetch_add(1, Ordering::SeqCst) >= MAX_MUTATIONS_PER_SESSION {
            return Self::bad(
                "mutation limit for this session reached; ask the user to start a new session",
            );
        }
        let backup_id = match self.host.backup_before(tool) {
            Ok(b) => b,
            Err(e) => {
                return Self::bad(format!(
                    "no change was made because the safety backup failed: {e}"
                ))
            }
        };
        match self.host.apply(&op) {
            Ok(result) => text_result(
                json!({"ok": true, "applied": true, "changes": plan.changes, "result": result, "backup_id": backup_id, "undo": format!("autocorrect_restore_backup with backup_id \"{backup_id}\" (apply=true) restores the previous state; the app's Settings -> Backups does the same with one click.")}),
                false,
            ),
            Err(e) => {
                let restored = self.host.restore(&backup_id).is_ok();
                text_result(
                    json!({"ok": false, "error": e, "rolled_back_automatically": restored, "backup_id": backup_id}),
                    true,
                )
            }
        }
    }

    pub fn call_tool(&self, name: &str, args: &Map<String, Value>) -> Value {
        match name {
            "autocorrect_get_started" => text_result(self.get_started(), false),
            "autocorrect_get_status" => text_result(self.host.status(), false),
            "autocorrect_get_settings" => text_result(self.host.settings(), false),
            "autocorrect_list_backups" => text_result(self.host.list_backups(), false),
            "autocorrect_list_personal_dictionary" => {
                text_result(self.host.personal_dictionary(), false)
            }
            "autocorrect_check_text" => match args.get("text").and_then(Value::as_str) {
                Some(t) if t.chars().count() <= 2000 => text_result(self.host.check_text(t), false),
                _ => Self::bad("'text' is required (max 2000 characters)"),
            },
            "autocorrect_add_words" => match Self::str_list(args, "words", 200) {
                Ok(w) => self.run_mutation(
                    name,
                    AgentOp::AddWords(w),
                    Self::flag(args, "apply", true),
                    None,
                ),
                Err(e) => Self::bad(e),
            },
            "autocorrect_remove_words" => match Self::str_list(args, "words", 200) {
                Ok(w) => self.run_mutation(
                    name,
                    AgentOp::RemoveWords(w),
                    Self::flag(args, "apply", true),
                    None,
                ),
                Err(e) => Self::bad(e),
            },
            "autocorrect_add_rules" => {
                let Some(arr) = args
                    .get("rules")
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty() && a.len() <= 100)
                else {
                    return Self::bad("'rules' must be an array of 1..=100 {from,to} objects");
                };
                let mut rules = Vec::new();
                for r in arr {
                    let (Some(f), Some(t)) = (
                        r.get("from").and_then(Value::as_str),
                        r.get("to").and_then(Value::as_str),
                    ) else {
                        return Self::bad("each rule needs text 'from' and 'to'");
                    };
                    rules.push((f.trim().to_string(), t.trim().to_string()));
                }
                self.run_mutation(
                    name,
                    AgentOp::AddRules(rules),
                    Self::flag(args, "apply", true),
                    None,
                )
            }
            "autocorrect_update_settings" => match args.get("changes").and_then(Value::as_object) {
                Some(c) if !c.is_empty() && c.len() <= 20 => self.run_mutation(
                    name,
                    AgentOp::Settings(c.clone()),
                    Self::flag(args, "apply", false),
                    None,
                ),
                _ => Self::bad("'changes' must be an object with 1..=20 keys"),
            },
            "autocorrect_update_dictionaries" => {
                let langs = match args.get("languages") {
                    None => Vec::new(),
                    Some(_) => match Self::str_list(args, "languages", 32) {
                        Ok(l) => l,
                        Err(e) => return Self::bad(e),
                    },
                };
                let apply = Self::flag(args, "apply", false);
                let gate = (apply && !Self::flag(args, "confirm_network", false)).then_some("apply=true requires confirm_network=true: ask the user whether the app may contact the update server");
                self.run_mutation(name, AgentOp::UpdateDictionaries(langs), apply, gate)
            }
            "autocorrect_rollback_dictionary" => match args.get("language").and_then(Value::as_str)
            {
                Some(l) => self.run_mutation(
                    name,
                    AgentOp::RollbackDictionary(l.trim().to_string()),
                    Self::flag(args, "apply", false),
                    None,
                ),
                None => Self::bad("'language' is required"),
            },
            "autocorrect_restore_backup" => match args.get("backup_id").and_then(Value::as_str) {
                Some(b) => self.run_mutation(
                    name,
                    AgentOp::RestoreBackup(b.trim().to_string()),
                    Self::flag(args, "apply", false),
                    None,
                ),
                None => Self::bad("'backup_id' is required"),
            },
            other => Self::bad(format!("unknown tool '{other}'")),
        }
    }
}
