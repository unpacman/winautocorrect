//! Automation-friendly CLI with full parity to the GUI via shared `AppService`.
//!
//! Exit codes:
//! - `0`: Success
//! - `2`: Validation or usage error
//! - `3`: Rule conflict error
//! - `4`: Cryptography / authentication error
//! - `5`: Portable storage / I/O error
//! - `6`: Self-diagnostic check failed
//! - `7`: (`remote`) the running instance is not reachable: not running in this Windows session,
//!   AutoHotkey integration off, or access denied
//! - `8`: (`remote`) the running instance could not carry out the request

use clap::{Parser, Subcommand};
use std::io::{BufRead, IsTerminal};
use std::path::PathBuf;
use std::sync::Arc;
use zeroize::Zeroizing;

use ac_core::{CaseMode, CorrectionRule};
use ac_service::{AppService, ServiceError};
use ac_storage::{AppConfig, DiagnosticSeverity, ExportScope};

/// Categorised command overview shown at the bottom of `AutoCorrect --help`.
pub const HELP_INDEX: &str = "\
COMMANDS BY TASK
  Everyday
    status                 Show whether autocorrect is on, languages and counts
    toggle on|off          Turn autocorrect on or off
    settings [--section]   Open the Settings window
    lab                    Test what would be corrected in some text (changes nothing)
    version                Show the version
  Your words and rules
    dict                   Personal dictionary: list, add-word, remove-word, add-exception, remove-exception, add-rule, remove-rule, search, conflicts
    learning on|off        Keep a spelling after you undo its correction N times (opt-in)
    stats                  Local number-only usage statistics (opt-in)
  How aggressive
    aggressiveness [level] conservative | balanced | aggressive
    suggestions on|off     Optional suggestions popup (off by default; pick with Ctrl+1..3)
  Programs and shortcuts
    apps                   list | exclude <exe> | include <exe> | set <exe> full|conservative|off | rdp <mode>
    shortcuts              list | set toggle|pause|undo|settings <keys or off>
  Languages and dictionary packs (everything on by default; each can be switched off)
    languages              list | enable <code> | disable <code>   (a whole language)
    packs                  list | enable <code> | disable <code>   (one pack, e.g. en-US-rules)
    optional-packs         Same as 'packs', limited to Dictionaries/Optional
  Dictionaries and updates (the only network use; always optional)
    update-config          Set the signed update source, trusted key and monthly auto-check
    update                 Check for and install dictionary updates now
    update-status          Show installed dictionary revisions
    update-rollback <lang> Go back to the previous updated revision
    update-reset <lang>    Return to the dictionary that shipped with the app
  Memory and performance (all off by default)
    memory                 ram | scale-down | threshold | min-cache | status
    resources              Live RAM / CPU / handle usage and dictionary cache state
    benchmark              Measure decision latency
  Backups and portability
    backup                 create | list | restore <id> | delete <id> | keep-mcp <n>
    export / import        Move settings and dictionaries between PCs (optional password)
    config                 get [name] | set <name> <value> | validate | reset
  AutoHotkey (optional, off by default)
    ahk on|off|status      Let AutoHotkey scripts control the running app (local, current user only)
    remote <command>       ping | status | enable | disable | toggle | undo | pause-app | settings | quit
  AI agents
    mcp serve              Run the agent MCP server over stdio (what your AI client launches)
    mcp config             Print ready-to-paste configuration for AI clients
    mcp start|stop|status  Advanced one-shot local listener
  Troubleshooting
    diagnostics            on | off | status | view | clear | export (never records typed text)
    self-test              Run built-in health checks

EXAMPLES
  AutoCorrect status
  AutoCorrect aggressiveness conservative
  AutoCorrect dict add-word Zorblax
  AutoCorrect apps exclude code.exe
  AutoCorrect config set appearance.theme dark
  AutoCorrect update-config --url https://example.org/manifest.json --key <public-key>
  AutoCorrect update
  AutoCorrect backup list
  AutoCorrect mcp config

TIPS
  Add --json to any command for machine-readable output. Run `AutoCorrect help <command>` for details.
  Running AutoCorrect with no command starts system-wide autocorrect in the background (tray icon).
  Documentation: docs/UserGuide.md   |   Windows verification: docs/WINDOWS_TEST_CHECKLIST.md";

#[derive(Debug, Parser)]
#[command(
    name = "AutoCorrect",
    version,
    about = "Lightweight, portable, offline-first Windows autocorrect (English + Romanized Hindi)",
    long_about = "Lightweight, portable, offline-first Windows autocorrect for English and Romanized Hindi (Hinglish).\n\
Run with no command to start system-wide autocorrect in the background; use the commands below to configure it.\n\
Nothing is sent over the network unless you explicitly run `update` or enable the monthly automatic dictionary check.",
    after_help = HELP_INDEX,
    arg_required_else_help = false
)]
pub struct CliArgs {
    /// Emit structured JSON output for automation scripts.
    #[arg(long, global = true)]
    pub json: bool,

    /// Override portable root directory (defaults to executable directory).
    #[arg(long, global = true)]
    pub portable_root: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Open the Settings & Correction Laboratory window (runs as its own short-lived process).
    Settings {
        /// Start on a section: general, autocorrection, dictionary, languages, suggestions,
        /// exclusions, shortcuts, learning, appearance, startup, import-export, backups, mcp,
        /// diagnostics, advanced, about.
        #[arg(long)]
        section: Option<String>,
    },
    /// Display runtime and dictionary status.
    Status,
    /// Enable or disable system-wide autocorrection.
    Toggle {
        /// Set `on` or `off`.
        state: String,
    },
    /// Opt-in learning (off by default): keep a spelling permanently after you undo its
    /// correction N times.
    Learning {
        /// `on` or `off`.
        state: String,
        /// Undos of the same word before it is kept (2-10).
        #[arg(long)]
        threshold: Option<u8>,
    },
    /// Show or reset local, number-only usage statistics (no text is ever recorded).
    Stats {
        /// Turn statistics collection `on` or `off`.
        #[arg(long)]
        collect: Option<String>,
        /// Reset all counters to zero.
        #[arg(long)]
        reset: bool,
    },
    /// Show live resource usage (RAM, CPU time, handles) and dictionary memory state.
    Resources,
    /// Dictionary memory management. Everything is OFF by default; changes apply immediately.
    Memory {
        #[command(subcommand)]
        action: MemoryCmd,
    },
    /// Configure the (optional) dictionary update source and automatic monthly checks.
    UpdateConfig {
        /// HTTPS URL of the signed update manifest.
        #[arg(long)]
        url: Option<String>,
        /// Add a trusted base64 Ed25519 public key (repeatable).
        #[arg(long = "key")]
        keys: Vec<String>,
        /// Remove all trusted keys first.
        #[arg(long)]
        clear_keys: bool,
        /// Automatic monthly check while idle: `on` or `off` (independent of manual updates).
        #[arg(long)]
        auto: Option<String>,
        /// Days between automatic checks (7-90).
        #[arg(long)]
        interval_days: Option<u16>,
    },
    /// Check for and install dictionary updates NOW (the only command besides the optional
    /// monthly auto-check that uses the network).
    Update {
        /// Limit to these language codes (repeatable), e.g. --language en-US
        #[arg(long = "language")]
        languages: Vec<String>,
        /// Also install optional community packs (they carry their own licence terms).
        #[arg(long)]
        include_community: bool,
    },
    /// Show installed dictionary revisions and the last update check.
    UpdateStatus,
    /// Revert a language to its previous updated revision (run again to swap forward).
    UpdateRollback { language: String },
    /// Remove a language's update and return to the pack that shipped with the app.
    UpdateReset { language: String },
    /// Every dictionary pack (English base, extra rules, tech terms, Wikipedia list, Hinglish base,
    /// extended and ambiguity lists): list them, or switch each one off or on on its own.
    Packs {
        #[command(subcommand)]
        action: PackCmd,
    },
    /// English / Hinglish dictionaries: list them, or switch a whole language (all its packs) off or on.
    Languages {
        #[command(subcommand)]
        action: LanguageCmd,
    },
    /// Optional extra dictionaries (separate files with their own licences; ON by default, each can be switched off).
    OptionalPacks {
        #[command(subcommand)]
        action: OptionalCmd,
    },
    /// Show or set correction aggressiveness: conservative | balanced | aggressive.
    Aggressiveness {
        /// New level; omit to show the current one.
        level: Option<String>,
    },
    /// Enable or disable the optional suggestions popup (off by default; silent autocorrect is the default).
    Suggestions {
        /// Set `on` or `off`.
        state: String,
    },
    /// Manage configuration (`get`, `set`, `validate`, `reset`).
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },
    /// Manage dictionaries, rules, exceptions, and conflict checks.
    Dict {
        #[command(subcommand)]
        action: DictCmd,
    },
    /// Run the Correction Laboratory on a text snippet and inspect explanations.
    Lab {
        /// Text to evaluate through the correction engine.
        text: String,
        /// Optional simulated executable name (e.g. `notepad.exe`).
        #[arg(long)]
        app: Option<String>,
    },
    /// Export configuration and/or dictionaries (optionally encrypted with Argon2id + ChaCha20-Poly1305).
    Export {
        /// File to write (a plain name is saved in the portable Exports folder; never overwrites).
        #[arg(long)]
        out: PathBuf,
        /// Encrypt the bundle; read the passphrase from the first line of standard input
        /// (never accepted as a command-line argument, so it cannot leak via process lists
        /// or shell history). Example: `echo secret | AutoCorrect export --out b.json --password-stdin`.
        #[arg(long)]
        password_stdin: bool,
        /// Export only the settings.
        #[arg(long)]
        settings_only: bool,
        /// Export only your words, rules and exceptions.
        #[arg(long)]
        dict_only: bool,
    },
    /// Preview or transactionally import a configuration/dictionary bundle.
    Import {
        /// Bundle file created by `export` (or by the Settings window).
        #[arg(long)]
        file: PathBuf,
        /// Read the decryption passphrase from the first line of standard input
        /// (required only for encrypted bundles; ignored for plain bundles).
        #[arg(long)]
        password_stdin: bool,
        /// Apply the import after validation (omit to run non-mutating preview).
        #[arg(long)]
        apply: bool,
    },
    /// Create, list, or restore atomic backups.
    Backup {
        #[command(subcommand)]
        action: BackupCmd,
    },
    /// Control the optional one-shot local MCP dictionary server.
    Mcp {
        #[command(subcommand)]
        action: McpCmd,
    },
    /// Programs where autocorrect is off or limited (same as Settings > App Exclusions).
    Apps {
        #[command(subcommand)]
        action: AppsCmd,
    },
    /// Global keyboard shortcuts (same as Settings > Shortcuts). Take effect within a second.
    Shortcuts {
        #[command(subcommand)]
        action: ShortcutsCmd,
    },
    /// Inspect, clear, or export opt-in privacy-preserving diagnostics.
    Diagnostics {
        #[command(subcommand)]
        action: DiagnosticsCmd,
    },
    /// Run privacy-preserving Self-Diagnostic Mode.
    SelfTest,
    /// Run repeatable latency benchmark suite.
    Benchmark {
        /// How many words to time.
        #[arg(long, default_value_t = 1000)]
        iterations: usize,
    },
    /// Display version and build metadata.
    Version,
    /// Optional AutoHotkey integration (OFF by default): `on`, `off`, or `status` (default).
    /// When on, the running app accepts a few local commands from AHK scripts (see `remote`).
    Ahk {
        /// `on`, `off` or `status`.
        state: Option<String>,
    },
    /// Send one command to the running app over the AutoHotkey channel (needs `ahk on`):
    /// ping | version | status | enable | disable | toggle | undo | pause-app | settings [section] | quit.
    /// Exit code 0 = done, 2 = bad command, 7 = app not reachable, 8 = app could not do it.
    Remote {
        /// The command and its optional argument, e.g. `toggle` or `settings languages`.
        #[arg(required = true, num_args = 1..=2)]
        command: Vec<String>,
        /// How long to wait for the app, in milliseconds (100-10000).
        #[arg(long, default_value_t = 2000)]
        timeout_ms: u32,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCmd {
    /// Show the current settings as JSON (all of them, or one value by its dotted name).
    Get {
        /// Dotted setting name, e.g. `engine.suggestions_enabled` or `appearance.theme`.
        key: Option<String>,
    },
    /// Change one setting by its dotted name, e.g. `config set appearance.theme dark`.
    /// The value is JSON (true, 75, "text"); plain words are taken as text. The whole
    /// configuration is validated first and a backup is taken; nothing changes on error.
    Set {
        /// Dotted setting name as shown by `config get`.
        key: String,
        /// New value.
        value: String,
    },
    /// Check the settings file for problems without changing it.
    Validate,
    /// Reset all settings to their defaults (a backup is taken first).
    Reset,
}

#[derive(Debug, Subcommand)]
pub enum DictCmd {
    /// Add a word to your personal dictionary so it is never corrected.
    AddWord { word: String },
    /// Remove a word from your personal dictionary.
    RemoveWord { word: String },
    /// Keep a word exactly as typed even if a rule would change it.
    AddException { word: String },
    /// Add your own correction rule (rejected if it conflicts or changes a valid word).
    AddRule {
        /// A short unique name for the rule, e.g. `my-teh`.
        #[arg(long)]
        id: String,
        /// The misspelling to fix, e.g. `teh`.
        #[arg(long)]
        source: String,
        /// What it becomes, e.g. `the`.
        #[arg(long)]
        replacement: String,
        /// Match only this exact capitalisation (default: any capitalisation, case kept).
        #[arg(long)]
        case_sensitive: bool,
    },
    /// Remove one of your correction rules by id.
    RemoveRule { id: String },
    /// Remove a word from the keep-as-typed (exception) list.
    RemoveException { word: String },
    /// List your personal dictionary words and keep-as-typed exceptions.
    List,
    /// Search the built-in and personal dictionaries for a word.
    Search { query: String },
    /// List conflicts between your rules and the built-in data.
    Conflicts,
}

#[derive(Debug, Subcommand)]
pub enum AppsCmd {
    /// Show the program exclusions, per-program settings and defaults.
    List,
    /// Never autocorrect in a program, e.g. `apps exclude notepad.exe`.
    Exclude { exe: String },
    /// Remove a program from the exclusions and per-program settings (back to defaults).
    Include { exe: String },
    /// Set one program to `full`, `conservative` (explicit rules only) or `off`.
    Set { exe: String, mode: String },
    /// Behaviour in Remote Desktop / virtual machine windows: `full`, `conservative` or `off`.
    Rdp { mode: String },
}

#[derive(Debug, Subcommand)]
pub enum ShortcutsCmd {
    /// Show the shortcuts.
    List,
    /// Set a shortcut: toggle | pause | undo | settings, e.g. `shortcuts set undo Ctrl+Alt+Shift+Z`.
    /// Use `off` to switch a shortcut off.
    Set { name: String, keys: String },
}

#[derive(Debug, Subcommand)]
pub enum BackupCmd {
    /// Create a manual backup of settings, personal dictionaries and update state.
    Create {
        /// A label to recognise the backup by.
        #[arg(long, default_value = "manual_cli")]
        label: String,
    },
    /// List backups, newest first (labels starting with `mcp:` were taken before an MCP change).
    List,
    /// Restore a backup by id (a safety backup of the current state is taken first).
    Restore { id: String },
    /// Delete one backup.
    Delete { id: String },
    /// Set how many rolling backups are kept for changes made through the MCP server (1-50).
    KeepMcp { count: usize },
}

#[derive(Debug, Subcommand)]
pub enum McpCmd {
    /// Run the agent MCP server over stdio (this is what your AI client launches).
    /// It teaches the agent how the app works and keeps every change backed up and reversible.
    Serve,
    /// Print ready-to-paste configuration for common AI clients.
    Config,
    /// Show whether the one-shot local MCP listener is running.
    Status,
    /// Start the one-shot local MCP server and block until the session is
    /// closed (`dict_finish_session`), the timeout expires, or Ctrl-C is pressed.
    Start {
        /// Maximum seconds to keep the listener open (1..=3600).
        #[arg(
            long,
            default_value_t = DEFAULT_MCP_TIMEOUT_SECS,
            value_parser = clap::value_parser!(u64).range(1..=MAX_MCP_TIMEOUT_SECS)
        )]
        timeout_secs: u64,
    },
    /// Stop the one-shot local MCP listener.
    Stop,
}

/// `AutoCorrect optional-packs ...` actions.
#[derive(Subcommand, Debug, Clone)]
pub enum OptionalCmd {
    /// List optional packs found in Dictionaries/Optional with their licence and state.
    List,
    /// Turn an optional pack ON (read its licence first; shown by `list`).
    Enable { code: String },
    /// Turn an optional pack OFF.
    Disable { code: String },
}

/// `AutoCorrect packs ...` actions.
#[derive(Subcommand, Debug, Clone)]
pub enum PackCmd {
    /// List every pack with its language, licence, size and ON/off state.
    List,
    /// Turn one pack ON.
    Enable { code: String },
    /// Turn one pack OFF (other packs, including the rest of its language, are unaffected).
    Disable { code: String },
}

/// `AutoCorrect languages ...` actions.
#[derive(Subcommand, Debug, Clone)]
pub enum LanguageCmd {
    /// List the language dictionaries and whether each is ON.
    List,
    /// Turn a language (and the extra lists that extend it) ON.
    Enable { code: String },
    /// Turn a language (and the extra lists that extend it) OFF; other languages are unaffected.
    Disable { code: String },
}

/// `AutoCorrect memory ...` actions.
#[derive(Subcommand, Debug, Clone)]
pub enum MemoryCmd {
    /// Show the current memory-management settings and state.
    Status,
    /// Keep the entire dictionary decoded in RAM: `on` or `off`.
    Ram { state: String },
    /// Gradually shrink dictionary caches under memory pressure: `on` or `off`.
    ScaleDown { state: String },
    /// System memory-used percentage that triggers scale-down (30-95; suggested 75).
    Threshold { percent: u8 },
    /// Smallest per-pack cache in KiB that scale-down may reach (64-65536).
    MinCache { kib: u32 },
}

/// Default lifetime of a foreground `mcp start` session.
pub const DEFAULT_MCP_TIMEOUT_SECS: u64 = 300;
/// Hard upper bound on a foreground `mcp start` session.
pub const MAX_MCP_TIMEOUT_SECS: u64 = 3600;

/// Why a foreground MCP session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpWaitOutcome {
    /// The client closed the one-shot session (or the listener died).
    SessionClosed,
    /// The timeout elapsed first; the caller must stop the listener.
    TimedOut,
}

/// Blocks until the MCP listener stops running or `timeout` elapses.
///
/// Ctrl-C needs no handler here: the default console control handler
/// terminates the process, and the OS closes the loopback listener.
pub fn wait_for_mcp_session(
    service: &AppService,
    timeout: std::time::Duration,
    poll: std::time::Duration,
) -> McpWaitOutcome {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if !service.status().mcp_running {
            return McpWaitOutcome::SessionClosed;
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return McpWaitOutcome::TimedOut;
        }
        std::thread::sleep(poll.min(deadline - now));
    }
}

#[derive(Debug, Subcommand)]
pub enum DiagnosticsCmd {
    /// Show whether opt-in diagnostics are on and how many events are stored.
    Status,
    /// Turn opt-in diagnostics on (never records typed text, passwords or clipboard).
    On,
    /// Turn diagnostics off (stored events are kept until you `clear` them).
    Off,
    /// Show stored diagnostic events (never contains typed text).
    View {
        /// Only show warnings and errors.
        #[arg(long)]
        errors_only: bool,
    },
    /// Delete all stored diagnostic events.
    Clear,
    /// Save the diagnostic events to a file you can share when asking for help.
    Export {
        /// Destination file.
        #[arg(long)]
        out: PathBuf,
    },
}

/// Executes a parsed CLI command against the shared `AppService` and returns a semantic exit code.
pub fn run_command(service: &Arc<AppService>, cmd: Commands, json_mode: bool) -> i32 {
    match execute_inner(service, cmd, json_mode) {
        Ok(code) => code,
        Err(err) => {
            let code = exit_code_for_error(&err);
            if json_mode {
                let payload = serde_json::json!({
                    "ok": false,
                    "exit_code": code,
                    "error": err.to_string(),
                });
                println!("{}", payload);
            } else {
                eprintln!("Error: {}", err);
            }
            code
        }
    }
}

fn execute_inner(
    service: &Arc<AppService>,
    cmd: Commands,
    json_mode: bool,
) -> Result<i32, ServiceError> {
    match cmd {
        Commands::Settings { .. } => {
            // The window lives in `ac-app` (this crate has no GUI dependency).
            emit(
                &serde_json::json!({"ok": false, "error": "settings must be opened by AutoCorrect.exe"}),
                json_mode,
                || "The settings window can only be opened from AutoCorrect.exe.".to_string(),
            );
            Ok(2)
        }
        Commands::Status => {
            let st = service.status();
            emit(&st, json_mode, || {
                format!(
                    "WinAutoCorrect v{} | enabled={} | suggestions={} | vocab={} | rules={} | packs on={} off=[{}] | mcp_running={}",
                    st.version, st.enabled, st.suggestions_enabled, st.built_in_vocab_count, st.built_in_rules_count + st.user_rules_count, st.packs_on.len(), st.packs_off.join(","), st.mcp_running
                )
            });
            Ok(0)
        }
        Commands::Toggle { state } => {
            let on = parse_on_off(&state)?;
            service.set_enabled(on)?;
            emit(
                &serde_json::json!({"ok": true, "enabled": on}),
                json_mode,
                || {
                    format!(
                        "Autocorrect is now {}.",
                        if on { "ENABLED" } else { "DISABLED" }
                    )
                },
            );
            Ok(0)
        }
        Commands::UpdateConfig {
            url,
            keys,
            clear_keys,
            auto,
            interval_days,
        } => {
            let mut cfg = service.config.read().clone();
            if let Some(u) = url {
                cfg.updates.manifest_url = u.trim().to_string();
            }
            if clear_keys {
                cfg.updates.trusted_public_keys.clear();
            }
            for k in keys {
                let k = k.trim().to_string();
                if !cfg.updates.trusted_public_keys.contains(&k) {
                    cfg.updates.trusted_public_keys.push(k);
                }
            }
            if let Some(a) = auto {
                cfg.updates.auto_update_enabled = parse_on_off(&a)?;
            }
            if let Some(d) = interval_days {
                cfg.updates.check_interval_days = d;
            }
            if !cfg.updates.manifest_url.is_empty()
                && !ac_update::url_allowed(&cfg.updates.manifest_url, false)
            {
                return Err(ServiceError::InvalidInput(
                    "the update URL must start with https://".into(),
                ));
            }
            service.apply_config(cfg)?;
            let u = service.config.read().updates.clone();
            emit(
                &serde_json::json!({"ok": true, "updates": u}),
                json_mode,
                || {
                    format!(
                    "Update source: {} | trusted keys: {} | automatic monthly check: {} (every {} days)",
                    if u.manifest_url.is_empty() { "not set" } else { &u.manifest_url },
                    u.trusted_public_keys.len(),
                    if u.auto_update_enabled { "ON" } else { "off" },
                    u.check_interval_days
                )
                },
            );
            Ok(0)
        }
        Commands::Update {
            languages,
            include_community,
        } => {
            let transport = ac_update::UreqTransport::new();
            let only = if languages.is_empty() {
                None
            } else {
                Some(languages.as_slice())
            };
            let rep = service.dictionary_update(&transport, only, include_community)?;
            emit(
                &serde_json::to_value(&rep).unwrap_or_default(),
                json_mode,
                || {
                    let mut out = String::from("Dictionary update finished:");
                    for (code, o) in &rep.outcomes {
                        out.push_str(&format!("\n  {code}: {}", describe_outcome(o)));
                    }
                    out
                },
            );
            Ok(0)
        }
        Commands::UpdateStatus => {
            let st = service.update_state();
            let packs = service.language_packs();
            let aux = service.auxiliary_packs();
            emit(
                &serde_json::json!({"state": st, "mounted": packs, "auxiliary": aux}),
                json_mode,
                || {
                    let mut out = format!(
                        "Last check: {} | {}",
                        st.last_check_unix
                            .map_or("never".to_string(), |t| format!("unix {t}")),
                        st.last_result
                            .clone()
                            .unwrap_or_else(|| "no result yet".into())
                    );
                    for (code, l) in &st.languages {
                        out.push_str(&format!(
                            "\n  {code}: revision {} active{}",
                            l.active_revision,
                            l.previous_revision
                                .map_or(String::new(), |p| format!(" (previous: {p})"))
                        ));
                    }
                    if st.languages.is_empty() {
                        out.push_str("\n  using the dictionaries that shipped with the app");
                    }
                    out
                },
            );
            Ok(0)
        }
        Commands::UpdateRollback { language } => {
            let rev = service.dictionary_rollback(&language)?;
            emit(
                &serde_json::json!({"ok": true, "language": language, "active_revision": rev}),
                json_mode,
                || format!("{language} is now at revision {rev}."),
            );
            Ok(0)
        }
        Commands::UpdateReset { language } => {
            service.dictionary_reset_to_shipped(&language)?;
            emit(
                &serde_json::json!({"ok": true, "language": language}),
                json_mode,
                || format!("{language} now uses the dictionary that shipped with the app."),
            );
            Ok(0)
        }
        Commands::OptionalPacks { action } => {
            match action {
                OptionalCmd::List => {}
                OptionalCmd::Enable { ref code } | OptionalCmd::Disable { ref code } => {
                    let on = matches!(action, OptionalCmd::Enable { .. });
                    if !service
                        .list_optional_packs()
                        .iter()
                        .any(|p| &p.code == code)
                    {
                        return Err(ServiceError::InvalidInput(format!(
                            "no optional pack '{}' in Dictionaries/Optional (see: AutoCorrect optional-packs list)",
                            code.chars().take(32).collect::<String>()
                        )));
                    }
                    let mut cfg = service.config.read().clone();
                    cfg.disabled_packs.retain(|c| c != code);
                    if !on {
                        cfg.disabled_packs.push(code.clone());
                    }
                    service.apply_config(cfg)?;
                }
            }
            let list = service.list_optional_packs();
            emit(
                &serde_json::json!({"optional_packs": list}),
                json_mode,
                || {
                    if list.is_empty() {
                        "No optional packs installed (Dictionaries/Optional is empty).".to_string()
                    } else {
                        list.iter()
                            .map(|p| {
                                format!(
                                    "{} [{}]  licence: {}  ({} rules)  - {}",
                                    p.code,
                                    if p.enabled { "ON" } else { "off" },
                                    p.license,
                                    p.rules,
                                    p.display_name
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                },
            );
            Ok(0)
        }
        Commands::Packs { action } => {
            if let PackCmd::Enable { code } | PackCmd::Disable { code } = &action {
                let on = matches!(action, PackCmd::Enable { .. });
                if !service.list_packs().iter().any(|p| &p.code == code) {
                    return Err(ServiceError::InvalidInput(format!(
                        "unknown pack '{}' (see: AutoCorrect packs list)",
                        code.chars().take(32).collect::<String>()
                    )));
                }
                let mut cfg = service.config.read().clone();
                cfg.disabled_packs.retain(|c| c != code);
                if !on {
                    cfg.disabled_packs.push(code.clone());
                }
                service.apply_config(cfg)?;
            }
            let list = service.list_packs();
            emit(&serde_json::json!({"packs": list}), json_mode, || {
                list.iter()
                    .map(|p| {
                        format!(
                            "{:<14} [{}]  {}  ({} words, {} rules; licence {}){}",
                            p.code,
                            if p.enabled { "ON " } else { "off" },
                            p.display_name,
                            p.vocab_words,
                            p.rules,
                            p.license,
                            if p.auxiliary { "  protect-only" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            Ok(0)
        }
        Commands::Languages { action } => {
            if let LanguageCmd::Enable { code } | LanguageCmd::Disable { code } = &action {
                let on = matches!(action, LanguageCmd::Enable { .. });
                if !service.available_languages().contains(code) {
                    return Err(ServiceError::InvalidInput(format!(
                        "unknown language '{}' (see: AutoCorrect languages list)",
                        code.chars().take(32).collect::<String>()
                    )));
                }
                let mut cfg = service.config.read().clone();
                cfg.disabled_languages.retain(|c| c != code);
                if !on {
                    cfg.disabled_languages.push(code.clone());
                }
                service.apply_config(cfg)?;
            }
            let off = service.config.read().disabled_languages.clone();
            let langs: Vec<_> = service
                .available_languages()
                .into_iter()
                .map(|c| serde_json::json!({"code": c, "enabled": !off.contains(&c)}))
                .collect();
            emit(&serde_json::json!({"languages": langs}), json_mode, || {
                langs
                    .iter()
                    .map(|l| {
                        format!(
                            "{} [{}]",
                            l["code"].as_str().unwrap_or("?"),
                            if l["enabled"].as_bool().unwrap_or(false) {
                                "ON"
                            } else {
                                "off"
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            Ok(0)
        }
        Commands::Learning { state, threshold } => {
            let on = parse_on_off(&state)?;
            let mut cfg = service.config.read().clone();
            cfg.learning.learn_from_undo = on;
            if let Some(t) = threshold {
                cfg.learning.undo_learn_threshold = t;
            }
            service.apply_config(cfg)?;
            let l = service.config.read().learning.clone();
            emit(
                &serde_json::json!({"ok": true, "learn_from_undo": l.learn_from_undo, "undo_learn_threshold": l.undo_learn_threshold}),
                json_mode,
                || {
                    format!(
                        "Learning from undone corrections is {} (keep a spelling after {} undos).",
                        if l.learn_from_undo { "ON" } else { "off" },
                        l.undo_learn_threshold
                    )
                },
            );
            Ok(0)
        }
        Commands::Stats { collect, reset } => {
            if let Some(c) = collect {
                let on = parse_on_off(&c)?;
                let mut cfg = service.config.read().clone();
                cfg.learning.usage_statistics = on;
                service.apply_config(cfg)?;
            }
            if reset {
                service.reset_usage_stats();
            }
            let st = service.usage_stats();
            let on = service.config.read().learning.usage_statistics;
            emit(
                &serde_json::json!({"ok": true, "collecting": on, "stats": st}),
                json_mode,
                || {
                    format!(
                        "Statistics collection: {} | corrections applied: {} | undone: {} | words learned: {}",
                        if on { "ON" } else { "off" },
                        st.corrections_applied,
                        st.corrections_undone,
                        st.words_learned
                    )
                },
            );
            Ok(0)
        }
        Commands::Resources => {
            let rep = service.resource_report();
            emit(
                &serde_json::to_value(&rep).unwrap_or_default(),
                json_mode,
                || {
                    let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
                    let mut out = String::new();
                    match &rep.snapshot {
                        Some(s) => {
                            out.push_str(&format!(
                                "Process memory: {:.1} MB | System memory used: {:.0}% of {:.1} GB",
                                mb(s.process_memory_bytes),
                                s.system_used_percent,
                                s.system_total_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
                            ));
                            if let Some(c) = s.process_cpu_ms {
                                out.push_str(&format!(" | CPU time: {:.1} s", c as f64 / 1000.0));
                            }
                            if let Some(h) = s.handle_count {
                                out.push_str(&format!(" | Handles: {h}"));
                            }
                        }
                        None => out
                            .push_str("Process/system metrics are not available on this platform."),
                    }
                    out.push_str(&format!(
                    "\nDictionary cache: {:.1} MB / {:.1} MB per-pack budget | full-RAM mode: {} | scale: {}‰{}",
                    mb(rep.governor.cached_bytes as u64),
                    mb(rep.governor.per_pack_budget_bytes as u64),
                    if rep.governor.full_ram_active { "active" } else { "off" },
                    rep.governor.scale_permille,
                    if rep.governor.pressured { " (reduced: memory pressure)" } else { "" },
                ));
                    out
                },
            );
            Ok(0)
        }
        Commands::Memory { action } => {
            let mut res = service.config.read().resources.clone();
            match action {
                MemoryCmd::Status => {}
                MemoryCmd::Ram { state } => res.load_full_dictionary_in_ram = parse_on_off(&state)?,
                MemoryCmd::ScaleDown { state } => res.auto_scale_down = parse_on_off(&state)?,
                MemoryCmd::Threshold { percent } => res.memory_threshold_percent = percent,
                MemoryCmd::MinCache { kib } => res.min_cache_kib = kib,
            }
            service.set_resource_config(res)?;
            let rep = service.resource_report();
            emit(
                &serde_json::to_value(&rep).unwrap_or_default(),
                json_mode,
                || {
                    format!(
                    "full-RAM mode: {} | auto scale-down: {} (threshold {}%, floor {} KiB) | cache {} KiB",
                    if rep.settings.load_full_dictionary_in_ram { "ON" } else { "off" },
                    if rep.settings.auto_scale_down { "ON" } else { "off" },
                    rep.settings.memory_threshold_percent,
                    rep.settings.min_cache_kib,
                    rep.governor.cached_bytes / 1024
                )
                },
            );
            Ok(0)
        }
        Commands::Aggressiveness { level } => {
            if let Some(l) = level {
                let parsed = ac_core::Aggressiveness::parse(&l).ok_or_else(|| {
                    ServiceError::InvalidInput(format!(
                        "unknown level '{}': use conservative, balanced or aggressive",
                        l.chars().take(32).collect::<String>()
                    ))
                })?;
                service.set_aggressiveness(parsed)?;
            }
            let cur = service.config.read().engine.clone();
            emit(
                &serde_json::json!({
                    "ok": true,
                    "aggressiveness": cur.aggressiveness.label(),
                    "high_confidence_threshold": cur.high_confidence_threshold,
                    "ambiguity_margin": cur.ambiguity_margin,
                    "max_fuzzy_distance": cur.max_fuzzy_distance,
                    "informal_expansion": cur.allow_informal_expansion,
                    "uncertain_community_rules": cur.allow_uncertain_community_rules,
                }),
                json_mode,
                || {
                    format!(
                        "Aggressiveness: {} (threshold {:.2}, margin {:.2}, max edit distance {}, informal expansion {}, uncertain community rules {})",
                        cur.aggressiveness.label(),
                        cur.high_confidence_threshold,
                        cur.ambiguity_margin,
                        cur.max_fuzzy_distance,
                        if cur.allow_informal_expansion { "on" } else { "off" },
                        if cur.allow_uncertain_community_rules { "on" } else { "off" }
                    )
                },
            );
            Ok(0)
        }
        Commands::Suggestions { state } => {
            let on = parse_on_off(&state)?;
            service.set_suggestions_enabled(on)?;
            emit(
                &serde_json::json!({"ok": true, "suggestions_enabled": on}),
                json_mode,
                || {
                    format!(
                        "Optional suggestions are now {}.",
                        if on { "ENABLED" } else { "DISABLED" }
                    )
                },
            );
            Ok(0)
        }
        Commands::Config { action } => match action {
            ConfigCmd::Get { key } => {
                let cfg = service.config.read().clone();
                match key {
                    None => emit(&cfg, json_mode, || {
                        serde_json::to_string_pretty(&cfg).unwrap_or_default()
                    }),
                    Some(k) => {
                        let v = serde_json::to_value(&cfg).unwrap_or_default();
                        let found = config_path(&v, &k).cloned().ok_or_else(|| {
                            ServiceError::InvalidInput(format!(
                                "Unknown setting '{k}'. Run `AutoCorrect config get` to see the names."
                            ))
                        })?;
                        emit(&found, json_mode, || {
                            serde_json::to_string_pretty(&found).unwrap_or_default()
                        });
                    }
                }
                Ok(0)
            }
            ConfigCmd::Set { key, value } => {
                let new_cfg = config_with_value(&service.config.read(), &key, &value)?;
                service.apply_config(new_cfg)?;
                let shown = config_path(
                    &serde_json::to_value(&*service.config.read()).unwrap_or_default(),
                    &key,
                )
                .cloned()
                .unwrap_or_default();
                emit(
                    &serde_json::json!({"ok": true, "key": key, "value": shown}),
                    json_mode,
                    || format!("{key} = {shown} (saved; a backup was taken first)."),
                );
                Ok(0)
            }
            ConfigCmd::Validate => {
                service.config.read().validate()?;
                emit(
                    &serde_json::json!({"ok": true, "valid": true}),
                    json_mode,
                    || "Configuration is valid.".into(),
                );
                Ok(0)
            }
            ConfigCmd::Reset => {
                service.apply_config(AppConfig::default())?;
                emit(
                    &serde_json::json!({"ok": true, "reset": true}),
                    json_mode,
                    || "Configuration restored to defaults (pre-change backup created).".into(),
                );
                Ok(0)
            }
        },
        Commands::Dict { action } => match action {
            DictCmd::AddWord { word } => {
                service.add_user_word(&word)?;
                emit(
                    &serde_json::json!({"ok": true, "added_word": word}),
                    json_mode,
                    || format!("Added accepted word '{}'.", word),
                );
                Ok(0)
            }
            DictCmd::RemoveException { word } => {
                let removed = service.remove_exception(&word)?;
                emit(
                    &serde_json::json!({"ok": true, "removed": removed}),
                    json_mode,
                    || {
                        if removed {
                            format!("'{word}' is no longer kept exactly as typed.")
                        } else {
                            format!("'{word}' was not in the keep-as-typed list.")
                        }
                    },
                );
                Ok(0)
            }
            DictCmd::List => {
                let (words, exceptions) = service.personal_dictionary();
                emit(
                    &serde_json::json!({"words": words, "exceptions": exceptions}),
                    json_mode,
                    || {
                        format!(
                            "Personal words ({}): {}\nKept exactly as typed ({}): {}",
                            words.len(),
                            if words.is_empty() {
                                "none".into()
                            } else {
                                words.join(", ")
                            },
                            exceptions.len(),
                            if exceptions.is_empty() {
                                "none".into()
                            } else {
                                exceptions.join(", ")
                            }
                        )
                    },
                );
                Ok(0)
            }
            DictCmd::RemoveWord { word } => {
                let removed = service.remove_user_word(&word)?;
                emit(
                    &serde_json::json!({"ok": true, "removed": removed}),
                    json_mode,
                    || {
                        if removed {
                            format!("Removed word '{}'.", word)
                        } else {
                            format!("Word '{}' not found.", word)
                        }
                    },
                );
                Ok(0)
            }
            DictCmd::AddException { word } => {
                service.add_exception(&word)?;
                emit(
                    &serde_json::json!({"ok": true, "added_exception": word}),
                    json_mode,
                    || format!("Added exception '{}'.", word),
                );
                Ok(0)
            }
            DictCmd::AddRule {
                id,
                source,
                replacement,
                case_sensitive,
            } => {
                let mut rule = CorrectionRule::new(id.clone(), source, replacement);
                if case_sensitive {
                    rule.case_mode = CaseMode::CaseSensitive;
                }
                let report = service.add_user_rule(rule)?;
                emit(&report, json_mode, || {
                    format!(
                        "Added rule '{}' ({} warning(s)).",
                        id,
                        report.warning_count()
                    )
                });
                Ok(0)
            }
            DictCmd::RemoveRule { id } => {
                let removed = service.remove_user_rule(&id)?;
                emit(
                    &serde_json::json!({"ok": true, "removed": removed}),
                    json_mode,
                    || {
                        if removed {
                            format!("Removed rule '{}'.", id)
                        } else {
                            format!("Rule '{}' not found.", id)
                        }
                    },
                );
                Ok(0)
            }
            DictCmd::Search { query } => {
                let results = service.search_rules(&query);
                emit(&results, json_mode, || {
                    format!("Found {} matching rule(s) for '{}'.", results.len(), query)
                });
                Ok(0)
            }
            DictCmd::Conflicts => {
                let report = service.check_conflicts();
                let code = if report.has_errors() { 3 } else { 0 };
                emit(&report, json_mode, || {
                    format!(
                        "Conflicts: {} error(s), {} warning(s).",
                        report.error_count(),
                        report.warning_count()
                    )
                });
                Ok(code)
            }
        },
        Commands::Lab { text, app } => {
            let analysis = service.analyze_lab_text(&text, app.as_deref());
            emit(&analysis, json_mode, || {
                format!(
                    "Original : {}\nCorrected: {}",
                    analysis.original_text, analysis.corrected_text
                )
            });
            Ok(0)
        }
        Commands::Export {
            out,
            password_stdin,
            settings_only,
            dict_only,
        } => {
            let password = resolve_password(password_stdin)?;
            let scope = if settings_only {
                ExportScope {
                    include_settings: true,
                    include_user_words: false,
                    include_user_rules: false,
                    include_app_rules: false,
                    include_exceptions: false,
                }
            } else if dict_only {
                ExportScope {
                    include_settings: false,
                    include_user_words: true,
                    include_user_rules: true,
                    include_app_rules: true,
                    include_exceptions: true,
                }
            } else {
                ExportScope::default()
            };
            service.export_bundle(&out, scope, password.as_ref().map(|p| p.as_str()))?;
            emit(
                &serde_json::json!({"ok": true, "path": out.display().to_string(), "encrypted": password.is_some()}),
                json_mode,
                || format!("Exported bundle to '{}'.", out.display()),
            );
            Ok(0)
        }
        Commands::Import {
            file,
            password_stdin,
            apply,
        } => {
            let password = resolve_password(password_stdin)?;
            let pw = password.as_ref().map(|p| p.as_str());
            let preview = if apply {
                service.apply_import_file(&file, pw)?
            } else {
                service.preview_import_file(&file, pw)?
            };
            let code = if preview.conflict_report.has_errors() {
                3
            } else {
                0
            };
            emit(&preview, json_mode, || {
                format!(
                    "{}: +{} words, +{} rules, +{} exceptions, {} conflict error(s).",
                    if apply { "Imported" } else { "Preview" },
                    preview.new_words_count,
                    preview.new_rules_count,
                    preview.new_exceptions_count,
                    preview.conflict_report.error_count()
                )
            });
            Ok(code)
        }
        Commands::Backup { action } => {
            match action {
                BackupCmd::Create { label } => {
                    let m = service.create_backup(&label, true)?;
                    emit(&m, json_mode, || {
                        format!("Created manual backup '{}'.", m.id)
                    });
                    Ok(0)
                }
                BackupCmd::List => {
                    let list = service.list_backups()?;
                    emit(&list, json_mode, || {
                        if list.is_empty() {
                            "No backups yet.".to_string()
                        } else {
                            list.iter()
                                .map(|b| {
                                    format!(
                                        "{}  {}  ({} files, unix {})",
                                        b.id,
                                        b.label,
                                        b.files.len(),
                                        b.created_unix_secs
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        }
                    });
                    Ok(0)
                }
                BackupCmd::Delete { id } => {
                    service.delete_backup(&id)?;
                    emit(&serde_json::json!({"ok": true}), json_mode, || {
                        format!("Deleted backup {id}.")
                    });
                    Ok(0)
                }
                BackupCmd::KeepMcp { count } => {
                    let mut cfg = service.config.read().clone();
                    cfg.mcp.backups_to_keep = count;
                    service.apply_config(cfg)?;
                    emit(
                        &serde_json::json!({"ok": true, "mcp_backups_to_keep": count}),
                        json_mode,
                        || {
                            format!("Changes made through the MCP server keep the newest {count} backups.")
                        },
                    );
                    Ok(0)
                }
                BackupCmd::Restore { id } => {
                    let m = service.restore_backup(&id)?;
                    emit(&m, json_mode, || format!("Restored backup '{}'.", m.id));
                    Ok(0)
                }
            }
        }
        Commands::Mcp { action } => match action {
            McpCmd::Serve => {
                let host: &AppService = service;
                let server = ac_mcp::agent::AgentServer::new(host, env!("CARGO_PKG_VERSION"));
                let stdin = std::io::stdin();
                let stdout = std::io::stdout();
                serve_stdio(&server, stdin.lock(), stdout.lock());
                Ok(0)
            }
            McpCmd::Config => {
                let exe = std::env::current_exe()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| "AutoCorrect.exe".into());
                let exe_json = exe.replace('\\', "\\\\");
                let snippets = serde_json::json!({
                    "command": exe,
                    "args": ["mcp", "serve"],
                    "claude_desktop_or_cursor": format!("{{\n  \"mcpServers\": {{\n    \"winautocorrect\": {{\n      \"command\": \"{exe_json}\",\n      \"args\": [\"mcp\", \"serve\"]\n    }}\n  }}\n}}"),
                    "vscode_mcp_json": format!("{{\n  \"servers\": {{\n    \"winautocorrect\": {{\n      \"type\": \"stdio\",\n      \"command\": \"{exe_json}\",\n      \"args\": [\"mcp\", \"serve\"]\n    }}\n  }}\n}}"),
                    "claude_code_cli": format!("claude mcp add winautocorrect -- \"{exe}\" mcp serve"),
                });
                emit(&snippets, json_mode, || {
                    format!(
                        "Add this MCP server to your AI client (check your client's documentation for where the file lives):\n\n\
                         Claude Desktop / Cursor (mcpServers):\n{}\n\nVS Code (.vscode/mcp.json):\n{}\n\nClaude Code:\n  {}\n\n\
                         After connecting, just ask your agent what it can do - it receives the full guide automatically.",
                        snippets["claude_desktop_or_cursor"].as_str().unwrap_or(""),
                        snippets["vscode_mcp_json"].as_str().unwrap_or(""),
                        snippets["claude_code_cli"].as_str().unwrap_or("")
                    )
                });
                Ok(0)
            }
            McpCmd::Status => {
                let st = service.status();
                emit(
                    &serde_json::json!({"mcp_running": st.mcp_running, "mcp_addr": st.mcp_addr}),
                    json_mode,
                    || format!("MCP running: {}", st.mcp_running),
                );
                Ok(0)
            }
            McpCmd::Start { timeout_secs } => {
                let (addr, token) = service.start_mcp()?;
                emit(
                    &serde_json::json!({"ok": true, "addr": addr, "session_token": token, "one_shot": true, "timeout_secs": timeout_secs}),
                    json_mode,
                    || {
                        format!(
                            "Started one-shot local MCP server on {} (token: {}). Waiting up to {}s for the session to close; press Ctrl-C to abort.",
                            addr, token, timeout_secs
                        )
                    },
                );
                let outcome = wait_for_mcp_session(
                    service,
                    std::time::Duration::from_secs(timeout_secs),
                    std::time::Duration::from_millis(100),
                );
                let _ = service.stop_mcp();
                let timed_out = outcome == McpWaitOutcome::TimedOut;
                emit(
                    &serde_json::json!({"ok": true, "session_closed": !timed_out, "timed_out": timed_out}),
                    json_mode,
                    || {
                        if timed_out {
                            "MCP session timed out; server stopped.".to_string()
                        } else {
                            "MCP session closed; server stopped.".to_string()
                        }
                    },
                );
                Ok(0)
            }
            McpCmd::Stop => {
                let stopped = service.stop_mcp();
                emit(
                    &serde_json::json!({"ok": true, "stopped": stopped}),
                    json_mode,
                    || {
                        if stopped {
                            "Stopped MCP server.".into()
                        } else {
                            "MCP server was not running.".into()
                        }
                    },
                );
                Ok(0)
            }
        },
        Commands::Apps { action } => run_apps(service, action, json_mode),
        Commands::Shortcuts { action } => run_shortcuts(service, action, json_mode),
        Commands::Diagnostics { action } => match action {
            DiagnosticsCmd::On | DiagnosticsCmd::Off => {
                let on = matches!(action, DiagnosticsCmd::On);
                let mut cfg = service.config.read().clone();
                cfg.diagnostics.enabled = on;
                service.apply_config(cfg)?;
                emit(
                    &serde_json::json!({"ok": true, "diagnostics_enabled": on}),
                    json_mode,
                    || {
                        format!(
                            "Diagnostics {}.",
                            if on {
                                "on (never records typed text)"
                            } else {
                                "off"
                            }
                        )
                    },
                );
                Ok(0)
            }
            DiagnosticsCmd::Status => {
                let on = service.diagnostics.lock().is_enabled();
                emit(
                    &serde_json::json!({"diagnostics_enabled": on}),
                    json_mode,
                    || format!("Diagnostics enabled: {}", on),
                );
                Ok(0)
            }
            DiagnosticsCmd::View { errors_only } => {
                let min = if errors_only {
                    Some(DiagnosticSeverity::Error)
                } else {
                    None
                };
                let events = service.query_diagnostics(min);
                emit(&events, json_mode, || {
                    format!("{} diagnostic event(s).", events.len())
                });
                Ok(0)
            }
            DiagnosticsCmd::Clear => {
                service.clear_diagnostics();
                emit(
                    &serde_json::json!({"ok": true, "cleared": true}),
                    json_mode,
                    || "Diagnostic history cleared.".into(),
                );
                Ok(0)
            }
            DiagnosticsCmd::Export { out } => {
                service.diagnostics.lock().export_to_path(&out)?;
                emit(
                    &serde_json::json!({"ok": true, "path": out.display().to_string()}),
                    json_mode,
                    || format!("Exported diagnostics to '{}'.", out.display()),
                );
                Ok(0)
            }
        },
        Commands::SelfTest => {
            let report = service.run_self_diagnostics();
            let code = if report.all_passed { 0 } else { 6 };
            emit(&report, json_mode, || {
                format!(
                    "Self-Diagnostic Mode: {} ({} checks).",
                    if report.all_passed {
                        "PASSED"
                    } else {
                        "FAILED"
                    },
                    report.checks.len()
                )
            });
            Ok(code)
        }
        Commands::Benchmark { iterations } => {
            let report = service.run_benchmark(iterations);
            emit(&report, json_mode, || {
                format!(
                    "Benchmark ({} iters): rule_avg={:.1}us (<1ms={}), fuzzy_p95={:.1}us (<5ms={})",
                    report.iterations,
                    report.explicit_lookup_avg_us,
                    report.meets_1ms_rule_target,
                    report.fuzzy_decision_p95_us,
                    report.meets_5ms_p95_target
                )
            });
            Ok(0)
        }
        Commands::Ahk { state } => run_ahk(service, state.as_deref(), json_mode),
        Commands::Remote {
            command,
            timeout_ms,
        } => Ok(run_remote(&command, timeout_ms, json_mode)),
        Commands::Version => {
            let info = serde_json::json!({
                "name": "WinAutoCorrect",
                "version": env!("CARGO_PKG_VERSION"),
                "schema_version": ac_storage::CURRENT_CONFIG_SCHEMA,
            });
            emit(&info, json_mode, || {
                format!("WinAutoCorrect v{}", env!("CARGO_PKG_VERSION"))
            });
            Ok(0)
        }
    }
}

/// `ahk on|off|status`. Changing the switch only edits settings.json; a running background
/// instance picks it up within a second (same path as every other setting).
fn run_ahk(
    service: &Arc<AppService>,
    state: Option<&str>,
    json_mode: bool,
) -> Result<i32, ServiceError> {
    let state = state.unwrap_or("status");
    if !state.eq_ignore_ascii_case("status") {
        let on = parse_on_off(state)?;
        let mut cfg = service.config.read().clone();
        cfg.integrations.ahk_enabled = on;
        service.apply_config(cfg)?;
    }
    let enabled = service.config.read().integrations.ahk_enabled;
    // Only probe the pipe when the switch is on: with it off there is nothing to find.
    let reachable = enabled
        && ac_ahk::send(&ac_ahk::Request::Ping, 300)
            .map(|r| r.is_ok())
            .unwrap_or(false);
    let pipe = ac_ahk::own_pipe_name();
    emit(
        &serde_json::json!({
            "ok": true,
            "ahk_enabled": enabled,
            "pipe": pipe,
            "running_instance_reachable": reachable,
            "protocol_version": ac_ahk::PROTOCOL_VERSION,
            "this_process_elevated": ac_ahk::process_elevated(),
        }),
        json_mode,
        || {
            format!(
                "AutoHotkey integration: {}{}",
                if enabled { "ON" } else { "off (default)" },
                match (enabled, &pipe) {
                    (true, Some(p)) => format!(
                        " | pipe {p} | running app {}",
                        if reachable {
                            "answers"
                        } else {
                            "not reachable yet (start AutoCorrect, or wait a second)"
                        }
                    ),
                    _ => String::new(),
                }
            )
        },
    );
    Ok(0)
}

/// `remote <command>`: one request to the running instance. Needs no `AppService`, so
/// `AutoCorrect.exe` calls it before loading any dictionary (fast enough for hotkeys).
pub fn run_remote(command: &[String], timeout_ms: u32, json_mode: bool) -> i32 {
    let text = command.join(" ");
    let req = match ac_ahk::parse_request(text.as_bytes()) {
        Ok(r) => r,
        Err(e) => {
            let msg = format!("{} (try: AutoCorrect help remote)", e.message());
            return remote_fail(2, &msg, json_mode);
        }
    };
    match ac_ahk::send(&req, timeout_ms.clamp(100, 10_000)) {
        Ok(ac_ahk::Response::Ok(fields)) => {
            let map: serde_json::Map<String, serde_json::Value> = fields
                .iter()
                .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
                .collect();
            emit(
                &serde_json::json!({"ok": true, "command": req.verb(), "reply": map}),
                json_mode,
                || {
                    let kv: Vec<String> = fields.iter().map(|(k, v)| format!("{k}={v}")).collect();
                    format!("OK {}", kv.join(" ")).trim_end().to_string()
                },
            );
            0
        }
        Ok(ac_ahk::Response::Err { code, message }) => {
            let code = if code == 0 { 8 } else { i32::from(code) };
            remote_fail(code, &message, json_mode)
        }
        Err(e) => {
            let code = match e {
                ac_ahk::ClientError::Timeout | ac_ahk::ClientError::BadReply => 8,
                _ => 7,
            };
            remote_fail(code, &e.message(), json_mode)
        }
    }
}

fn remote_fail(code: i32, msg: &str, json_mode: bool) -> i32 {
    if json_mode {
        println!(
            "{}",
            serde_json::json!({"ok": false, "exit_code": code, "error": msg})
        );
    } else {
        eprintln!("Error: {msg}");
    }
    code
}

/// Maximum accepted passphrase length in bytes (excluding the line terminator).
const MAX_PASSWORD_BYTES: usize = 1024;

/// Reads a passphrase from the first line of `reader`.
///
/// - Reads at most `MAX_PASSWORD_BYTES` plus a line terminator, so unbounded input cannot exhaust memory.
/// - Strips one trailing `\n` or `\r\n` (and a leading UTF-8 BOM that some shells prepend); all other
///   whitespace is part of the passphrase.
/// - Rejects empty or non-UTF-8 input with a fixed message that never echoes the input.
/// - Buffers are zeroized on drop.
pub fn read_password_from<R: BufRead>(reader: R) -> Result<Zeroizing<String>, ServiceError> {
    // +3 = '\r' + '\n' + one extra byte so over-length lines are detected rather than truncated.
    let mut limited = reader.take(MAX_PASSWORD_BYTES as u64 + 3);
    let mut buf: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::new());
    limited.read_until(b'\n', &mut buf).map_err(|e| {
        ServiceError::InvalidInput(format!(
            "Failed to read passphrase from stdin: {}.",
            e.kind()
        ))
    })?;

    if buf.ends_with(b"\n") {
        buf.pop();
        if buf.ends_with(b"\r") {
            buf.pop();
        }
    }
    let bytes: &[u8] = buf.as_slice();
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes);

    if bytes.is_empty() {
        return Err(ServiceError::InvalidInput(
            "Passphrase from stdin is empty; provide it as the first line of standard input."
                .into(),
        ));
    }
    if bytes.len() > MAX_PASSWORD_BYTES {
        return Err(ServiceError::InvalidInput(format!(
            "Passphrase exceeds the {} byte limit.",
            MAX_PASSWORD_BYTES
        )));
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => Ok(Zeroizing::new(s.to_owned())),
        Err(_) => Err(ServiceError::InvalidInput(
            "Passphrase from stdin is not valid UTF-8.".into(),
        )),
    }
}

/// Resolves the optional passphrase for export/import. Returns `None` when `--password-stdin` is absent.
///
/// Refuses to read from an interactive terminal because the typed passphrase would be echoed;
/// use the GUI for interactive entry, or pipe the passphrase in.
fn resolve_password(password_stdin: bool) -> Result<Option<Zeroizing<String>>, ServiceError> {
    if !password_stdin {
        return Ok(None);
    }
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Err(ServiceError::InvalidInput(
            "--password-stdin requires the passphrase to be piped in (stdin is an interactive terminal, \
             where it would be echoed). Example: echo <passphrase> | AutoCorrect export --out bundle.json --password-stdin"
                .into(),
        ));
    }
    read_password_from(stdin.lock()).map(Some)
}

/// Looks up a dotted path (`engine.suggestions_enabled`) in a JSON value.
fn config_path<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    key.split('.')
        .filter(|p| !p.is_empty())
        .try_fold(v, |cur, part| cur.get(part))
}

/// Returns a copy of `cfg` with one dotted setting changed, fully validated.
fn config_with_value(cfg: &AppConfig, key: &str, raw: &str) -> Result<AppConfig, ServiceError> {
    const READ_ONLY: &[&str] = &["schema_version", "general.first_run_prompt_completed"];
    if READ_ONLY.contains(&key) || key.starts_with("startup.last_known_exe_path") {
        return Err(ServiceError::InvalidInput(format!(
            "'{key}' is managed by the app and cannot be set."
        )));
    }
    let mut v = serde_json::to_value(cfg).map_err(|e| ServiceError::InvalidInput(e.to_string()))?;
    let parts: Vec<&str> = key.split('.').collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Err(ServiceError::InvalidInput(format!(
            "Bad setting name '{key}'."
        )));
    }
    let slot = parts
        .iter()
        .try_fold(&mut v, |cur, part| cur.get_mut(*part))
        .ok_or_else(|| {
            ServiceError::InvalidInput(format!(
                "Unknown setting '{key}'. Run `AutoCorrect config get` to see the names."
            ))
        })?;
    let new_val: serde_json::Value =
        serde_json::from_str(raw).unwrap_or_else(|_| serde_json::Value::String(raw.to_string()));
    let kind = |x: &serde_json::Value| match x {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "true/false",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "text",
        serde_json::Value::Array(_) => "list",
        serde_json::Value::Object(_) => "group",
    };
    if slot.is_object() {
        return Err(ServiceError::InvalidInput(format!(
            "'{key}' is a group of settings; set one of its entries, e.g. {key}.<name>."
        )));
    }
    if !slot.is_null() && kind(slot) != kind(&new_val) {
        return Err(ServiceError::InvalidInput(format!(
            "'{key}' expects {}, got {}.",
            kind(slot),
            kind(&new_val)
        )));
    }
    *slot = new_val;
    let mut out: AppConfig = serde_json::from_value(v)
        .map_err(|e| ServiceError::InvalidInput(format!("Invalid value for '{key}': {e}")))?;
    out.migrate_legacy_values();
    out.validate()
        .map_err(|e| ServiceError::InvalidInput(e.to_string()))?;
    Ok(out)
}

fn parse_compat_mode(s: &str) -> Result<ac_storage::AppCompatMode, ServiceError> {
    match s.to_ascii_lowercase().as_str() {
        "full" | "on" | "normal" => Ok(ac_storage::AppCompatMode::Full),
        "conservative" | "safe" | "rules" => Ok(ac_storage::AppCompatMode::Conservative),
        "off" | "disabled" | "disable" => Ok(ac_storage::AppCompatMode::Disabled),
        _ => Err(ServiceError::InvalidInput(format!(
            "Expected full, conservative or off, got '{s}'."
        ))),
    }
}

fn compat_mode_word(m: ac_storage::AppCompatMode) -> &'static str {
    match m {
        ac_storage::AppCompatMode::Full => "full",
        ac_storage::AppCompatMode::Conservative => "conservative",
        ac_storage::AppCompatMode::Disabled => "off",
    }
}

fn exe_arg(raw: &str) -> Result<String, ServiceError> {
    let name = raw.trim().trim_matches('"');
    let name = name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_lowercase();
    let name = if !name.is_empty() && !name.contains('.') {
        format!("{name}.exe")
    } else {
        name
    };
    if ac_storage::is_valid_exe_name(&name) {
        Ok(name)
    } else {
        Err(ServiceError::InvalidInput(format!(
            "'{raw}' is not a program file name (e.g. notepad.exe)."
        )))
    }
}

fn run_apps(
    service: &Arc<AppService>,
    action: AppsCmd,
    json_mode: bool,
) -> Result<i32, ServiceError> {
    let mut cfg = service.config.read().clone();
    let msg = match action {
        AppsCmd::List => {
            let c = &cfg.compatibility;
            let mut overrides: Vec<(String, &'static str)> = c
                .exe_overrides
                .iter()
                .map(|(k, v)| (k.clone(), compat_mode_word(*v)))
                .collect();
            overrides.sort();
            let value = serde_json::json!({
                "excluded": c.excluded_exes,
                "per_program": overrides.iter().map(|(k, v)| serde_json::json!({"exe": k, "mode": v})).collect::<Vec<_>>(),
                "off_in_code_editors": c.disable_in_ides,
                "code_editors": if c.disable_in_ides { "off" } else { "careful" },
                "off_in_terminals": c.disable_in_terminals,
                "off_in_fullscreen_games": c.disable_in_fullscreen_games,
                "remote_desktop_and_vms": compat_mode_word(c.rdp_vm_mode),
                "password_fields_and_managers": "always off (cannot be changed)",
            });
            emit(&value, json_mode, || {
                let mut t = format!(
                    "Always off: {}\nPer-program: {}\nCode editors: {} | terminals: {} | fullscreen games: {} | Remote Desktop/VMs: {}\nPassword fields and password managers: always off",
                    if c.excluded_exes.is_empty() { "none".into() } else { c.excluded_exes.join(", ") },
                    if overrides.is_empty() { "none".into() } else { overrides.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ") },
                    if c.disable_in_ides { "off" } else { "careful" },
                    if c.disable_in_terminals { "off" } else { "on" },
                    if c.disable_in_fullscreen_games { "off" } else { "on" },
                    compat_mode_word(c.rdp_vm_mode),
                );
                t.push_str("\nChange the category defaults with `config set compatibility.disable_in_ides true` (code editors fully off) etc.");
                t
            });
            return Ok(0);
        }
        AppsCmd::Exclude { exe } => {
            let exe = exe_arg(&exe)?;
            if !cfg.compatibility.excluded_exes.contains(&exe) {
                cfg.compatibility.excluded_exes.push(exe.clone());
                cfg.compatibility.excluded_exes.sort();
            }
            format!("Autocorrect is now always off in {exe}.")
        }
        AppsCmd::Include { exe } => {
            let exe = exe_arg(&exe)?;
            cfg.compatibility.excluded_exes.retain(|e| *e != exe);
            cfg.compatibility.exe_overrides.remove(&exe);
            format!("{exe} follows the default behaviour again.")
        }
        AppsCmd::Set { exe, mode } => {
            let exe = exe_arg(&exe)?;
            let m = parse_compat_mode(&mode)?;
            cfg.compatibility.exe_overrides.insert(exe.clone(), m);
            format!("{exe}: {}.", compat_mode_word(m))
        }
        AppsCmd::Rdp { mode } => {
            let m = parse_compat_mode(&mode)?;
            cfg.compatibility.rdp_vm_mode = m;
            format!("Remote Desktop / VM windows: {}.", compat_mode_word(m))
        }
    };
    service.apply_config(cfg)?;
    emit(
        &serde_json::json!({"ok": true, "message": msg}),
        json_mode,
        || msg.clone(),
    );
    Ok(0)
}

fn run_shortcuts(
    service: &Arc<AppService>,
    action: ShortcutsCmd,
    json_mode: bool,
) -> Result<i32, ServiceError> {
    let mut cfg = service.config.read().clone();
    match action {
        ShortcutsCmd::List => {
            let sc = &cfg.shortcuts;
            let show = |s: &str| {
                if s.trim().is_empty() {
                    "off".to_string()
                } else {
                    s.to_string()
                }
            };
            let value = serde_json::json!({
                "toggle": show(&sc.toggle_enabled),
                "pause": show(&sc.pause_current_app),
                "undo": show(&sc.undo_last_correction),
                "settings": show(&sc.open_settings),
                "pick_suggestion": "Ctrl+1 / Ctrl+2 / Ctrl+3 (only while the suggestions box is visible)",
            });
            emit(&value, json_mode, || {
                format!(
                    "toggle   {}\npause    {}\nundo     {}\nsettings {}\nCtrl+1..3 pick a suggestion while the suggestions box is visible.",
                    show(&sc.toggle_enabled),
                    show(&sc.pause_current_app),
                    show(&sc.undo_last_correction),
                    show(&sc.open_settings)
                )
            });
            Ok(0)
        }
        ShortcutsCmd::Set { name, keys } => {
            let keys = if keys.eq_ignore_ascii_case("off") || keys.eq_ignore_ascii_case("none") {
                String::new()
            } else {
                match ac_storage::shortcuts::parse_hotkey(&keys) {
                    Ok(Some(h)) => h.canonical(),
                    Ok(None) => String::new(),
                    Err(e) => return Err(ServiceError::InvalidInput(e)),
                }
            };
            let slot = match name.to_ascii_lowercase().as_str() {
                "toggle" | "toggle_enabled" => &mut cfg.shortcuts.toggle_enabled,
                "pause" | "pause_current_app" => &mut cfg.shortcuts.pause_current_app,
                "undo" | "undo_last_correction" => &mut cfg.shortcuts.undo_last_correction,
                "settings" | "open_settings" => &mut cfg.shortcuts.open_settings,
                _ => {
                    return Err(ServiceError::InvalidInput(format!(
                        "Unknown shortcut '{name}': use toggle, pause, undo or settings."
                    )))
                }
            };
            *slot = keys.clone();
            cfg.validate()
                .map_err(|e| ServiceError::InvalidInput(e.to_string()))?;
            service.apply_config(cfg)?;
            let shown = if keys.is_empty() {
                "off".to_string()
            } else {
                keys
            };
            emit(
                &serde_json::json!({"ok": true, "name": name, "keys": shown}),
                json_mode,
                || {
                    format!("Shortcut '{name}' is now {shown} (active within a second if the app is running).")
                },
            );
            Ok(0)
        }
    }
}

fn parse_on_off(s: &str) -> Result<bool, ServiceError> {
    match s.to_ascii_lowercase().as_str() {
        "on" | "true" | "1" | "enable" => Ok(true),
        "off" | "false" | "0" | "disable" => Ok(false),
        _ => Err(ServiceError::InvalidInput(format!(
            "Expected 'on' or 'off', got '{}'.",
            s
        ))),
    }
}

/// Runs the JSON-RPC stdio loop: one message per line in, one response per line out. Messages
/// larger than the protocol limit are rejected without being buffered unboundedly. Only protocol
/// messages are ever written to `out`.
pub fn serve_stdio<R: std::io::BufRead, W: std::io::Write>(
    server: &ac_mcp::agent::AgentServer<'_>,
    mut input: R,
    mut out: W,
) {
    use std::io::Read;
    let limit = ac_mcp::agent::MAX_MESSAGE_BYTES as u64;
    loop {
        let mut buf = Vec::new();
        let n = match input.by_ref().take(limit + 1).read_until(b'\n', &mut buf) {
            Ok(n) => n,
            Err(_) => break,
        };
        if n == 0 {
            break; // EOF: the client closed the pipe
        }
        let too_big = buf.len() as u64 > limit && buf.last() != Some(&b'\n');
        if too_big {
            // drain the rest of the oversized line without storing it
            let mut sink = [0u8; 8192];
            loop {
                match input.fill_buf() {
                    Ok(b) if !b.is_empty() => {
                        let pos = b.iter().position(|c| *c == b'\n');
                        let consume = pos.map_or(b.len(), |p| p + 1);
                        input.consume(consume);
                        if pos.is_some() {
                            break;
                        }
                    }
                    _ => break,
                }
                let _ = &mut sink;
            }
            let resp = serde_json::json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"message too large"}});
            if writeln!(out, "{resp}").and_then(|_| out.flush()).is_err() {
                break;
            }
            continue;
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(resp) = server.handle(line) {
            if writeln!(out, "{resp}").and_then(|_| out.flush()).is_err() {
                break; // client went away
            }
        }
    }
}

fn describe_outcome(o: &ac_update::LangOutcome) -> String {
    use ac_update::LangOutcome::*;
    match o {
        UpToDate { revision } => format!("already up to date (revision {revision})"),
        Updated { from, to, words_added, rules_added, rules_replaced, bigrams_added, rejected_entries } => format!(
            "updated revision {from} -> {to}: +{words_added} words, +{rules_added} rules ({rules_replaced} refreshed), +{bigrams_added} word pairs, {rejected_entries} invalid entries ignored"
        ),
        Skipped(why) => format!("skipped: {why}"),
        Failed(why) => format!("FAILED (nothing was changed): {why}"),
    }
}

fn exit_code_for_error(err: &ServiceError) -> i32 {
    match err {
        ServiceError::InvalidInput(_) => 2,
        ServiceError::Conflict(_) => 3,
        ServiceError::Storage(ac_storage::StorageError::Crypto(_)) => 4,
        ServiceError::Storage(ac_storage::StorageError::Validation(_)) => 2,
        ServiceError::Storage(_) => 5,
        ServiceError::Mcp(_) | ServiceError::Os(_) => 5,
        ServiceError::Update(_) => 6,
    }
}

fn emit<T: serde::Serialize, F: FnOnce() -> String>(value: &T, json_mode: bool, human: F) {
    if json_mode {
        if let Ok(s) = serde_json::to_string_pretty(value) {
            println!("{}", s);
        }
    } else {
        println!("{}", human());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use std::io::Cursor;

    fn pw(input: &[u8]) -> Result<String, ServiceError> {
        read_password_from(Cursor::new(input.to_vec())).map(|z| z.as_str().to_owned())
    }

    #[test]
    fn clap_definition_is_internally_consistent() {
        CliArgs::command().debug_assert();
    }

    #[test]
    fn legacy_password_flag_is_rejected_on_export_and_import() {
        assert!(CliArgs::try_parse_from([
            "AutoCorrect",
            "export",
            "--out",
            "b.json",
            "--password",
            "x"
        ])
        .is_err());
        assert!(CliArgs::try_parse_from([
            "AutoCorrect",
            "import",
            "--file",
            "b.json",
            "--password",
            "x"
        ])
        .is_err());
        assert!(CliArgs::try_parse_from([
            "AutoCorrect",
            "export",
            "--out",
            "b.json",
            "--password=x"
        ])
        .is_err());
    }

    #[test]
    fn password_stdin_flag_parses() {
        let a = CliArgs::try_parse_from([
            "AutoCorrect",
            "export",
            "--out",
            "b.json",
            "--password-stdin",
        ])
        .unwrap();
        assert!(matches!(
            a.command,
            Some(Commands::Export {
                password_stdin: true,
                ..
            })
        ));
        let a = CliArgs::try_parse_from([
            "AutoCorrect",
            "import",
            "--file",
            "b.json",
            "--password-stdin",
            "--apply",
        ])
        .unwrap();
        assert!(matches!(
            a.command,
            Some(Commands::Import {
                password_stdin: true,
                apply: true,
                ..
            })
        ));
    }

    #[test]
    fn strips_exactly_one_line_terminator() {
        assert_eq!(pw(b"secret\n").unwrap(), "secret");
        assert_eq!(pw(b"secret\r\n").unwrap(), "secret");
        assert_eq!(pw(b"secret").unwrap(), "secret");
    }

    #[test]
    fn preserves_inner_and_edge_spaces_and_unicode() {
        assert_eq!(pw(b" pass phrase \n").unwrap(), " pass phrase ");
        assert_eq!(pw("पासवर्ड-é\n".as_bytes()).unwrap(), "पासवर्ड-é");
    }

    #[test]
    fn reads_only_first_line() {
        assert_eq!(pw(b"first\nsecond\n").unwrap(), "first");
    }

    #[test]
    fn strips_utf8_bom() {
        assert_eq!(pw(b"\xEF\xBB\xBFsecret\r\n").unwrap(), "secret");
    }

    #[test]
    fn rejects_empty_input() {
        for input in [&b""[..], &b"\n"[..], &b"\r\n"[..], &b"\xEF\xBB\xBF\n"[..]] {
            assert!(
                matches!(pw(input), Err(ServiceError::InvalidInput(_))),
                "input {:?}",
                input
            );
        }
    }

    #[test]
    fn enforces_length_limit_without_unbounded_read() {
        let ok = vec![b'a'; MAX_PASSWORD_BYTES];
        assert!(pw(&ok).is_ok());
        let mut ok_crlf = ok.clone();
        ok_crlf.extend_from_slice(b"\r\n");
        assert!(pw(&ok_crlf).is_ok());
        let too_long = vec![b'a'; MAX_PASSWORD_BYTES + 1];
        assert!(matches!(pw(&too_long), Err(ServiceError::InvalidInput(_))));
        // A huge stream with no newline must be rejected after a bounded read.
        let huge = vec![b'a'; 10 * 1024 * 1024];
        let mut cursor = Cursor::new(huge);
        assert!(read_password_from(&mut cursor).is_err());
        assert!(
            cursor.position() <= MAX_PASSWORD_BYTES as u64 + 3,
            "read {} bytes",
            cursor.position()
        );
    }

    #[test]
    fn invalid_utf8_is_rejected_and_never_echoed() {
        let err = pw(b"abc\xFF\xFEdef\n").unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, ServiceError::InvalidInput(_)));
        assert!(
            !msg.contains("abc") && !msg.contains("def"),
            "message leaked input: {}",
            msg
        );
    }

    #[test]
    fn absent_flag_means_no_password_and_reads_nothing() {
        assert!(resolve_password(false).unwrap().is_none());
    }

    fn temp_service() -> (tempfile::TempDir, Arc<AppService>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let svc = AppService::open(ac_storage::PortablePaths::from_root(
            dir.path().to_path_buf(),
        ))
        .expect("open service");
        (dir, svc)
    }

    #[test]
    fn mcp_start_parses_timeout_and_rejects_out_of_range() {
        let ok = CliArgs::try_parse_from(["AutoCorrect", "mcp", "start", "--timeout-secs", "5"])
            .expect("valid timeout");
        assert!(matches!(
            ok.command,
            Some(Commands::Mcp {
                action: McpCmd::Start { timeout_secs: 5 }
            })
        ));
        for bad in ["0", "3601", "-1", "abc"] {
            assert!(
                CliArgs::try_parse_from(["AutoCorrect", "mcp", "start", "--timeout-secs", bad])
                    .is_err(),
                "timeout {bad} must be rejected"
            );
        }
    }

    #[test]
    fn mcp_wait_times_out_and_listener_is_stopped() {
        let (_d, svc) = temp_service();
        svc.start_mcp().expect("start");
        let out = wait_for_mcp_session(
            &svc,
            std::time::Duration::from_millis(250),
            std::time::Duration::from_millis(20),
        );
        assert_eq!(out, McpWaitOutcome::TimedOut);
        assert!(svc.stop_mcp());
        assert!(!svc.status().mcp_running);
    }

    #[test]
    fn mcp_wait_returns_when_client_finishes_session() {
        use std::io::{Read, Write};
        let (_d, svc) = temp_service();
        let (addr, token) = svc.start_mcp().expect("start");
        let addr = addr.to_string();
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let mut s = std::net::TcpStream::connect(addr).expect("connect");
            let req =
                serde_json::json!({"token": token, "request": {"method": "dict_finish_session"}});
            writeln!(s, "{}", req).expect("write");
            let mut resp = String::new();
            s.read_to_string(&mut resp).ok();
            resp
        });
        let out = wait_for_mcp_session(
            &svc,
            std::time::Duration::from_secs(10),
            std::time::Duration::from_millis(20),
        );
        assert_eq!(out, McpWaitOutcome::SessionClosed);
        assert!(t.join().expect("client").contains("session_closed"));
        let _ = svc.stop_mcp();
    }

    #[test]
    fn aggressiveness_command_sets_persists_and_validates() {
        let (_d, svc) = temp_service();
        let code = run_command(
            &svc,
            Commands::Aggressiveness {
                level: Some("aggressive".into()),
            },
            true,
        );
        assert_eq!(code, 0);
        let cfg = svc.config.read().clone();
        assert_eq!(
            cfg.engine.aggressiveness,
            ac_core::Aggressiveness::Aggressive
        );
        assert!(cfg.engine.allow_informal_expansion);
        // survives a reload from disk (another process)
        let svc2 = AppService::open(svc.paths.clone()).expect("reopen");
        assert_eq!(
            svc2.config.read().engine.aggressiveness,
            ac_core::Aggressiveness::Aggressive
        );
        // invalid level is rejected and changes nothing
        let bad = run_command(
            &svc,
            Commands::Aggressiveness {
                level: Some("reckless".into()),
            },
            true,
        );
        assert_ne!(bad, 0);
        assert_eq!(
            svc.config.read().engine.aggressiveness,
            ac_core::Aggressiveness::Aggressive
        );
        assert_eq!(
            run_command(&svc, Commands::Aggressiveness { level: None }, true),
            0
        );
    }

    #[test]
    fn memory_commands_apply_immediately_persist_validate_and_default_off() {
        let (_d, svc) = temp_service();
        let def = svc.config.read().resources.clone();
        assert!(!def.load_full_dictionary_in_ram && !def.auto_scale_down);
        assert_eq!(def.memory_threshold_percent, 75);

        let run = |a: MemoryCmd| run_command(&svc, Commands::Memory { action: a }, true);
        assert_eq!(run(MemoryCmd::Ram { state: "on".into() }), 0);
        assert_eq!(run(MemoryCmd::ScaleDown { state: "on".into() }), 0);
        assert_eq!(run(MemoryCmd::Threshold { percent: 80 }), 0);
        assert_eq!(run(MemoryCmd::MinCache { kib: 256 }), 0);
        let c = svc.config.read().resources.clone();
        assert!(c.load_full_dictionary_in_ram && c.auto_scale_down);
        assert_eq!((c.memory_threshold_percent, c.min_cache_kib), (80, 256));
        // persisted for other processes
        let svc2 = AppService::open(svc.paths.clone()).expect("reopen");
        assert_eq!(svc2.config.read().resources, c);
        // out-of-range values are rejected and change nothing
        assert_ne!(run(MemoryCmd::Threshold { percent: 5 }), 0);
        assert_ne!(run(MemoryCmd::Threshold { percent: 99 }), 0);
        assert_ne!(run(MemoryCmd::MinCache { kib: 1 }), 0);
        assert_ne!(
            run(MemoryCmd::Ram {
                state: "maybe".into()
            }),
            0
        );
        assert_eq!(svc.config.read().resources, c);
        assert_eq!(run_command(&svc, Commands::Resources, true), 0);
        assert_eq!(run(MemoryCmd::Status), 0);
    }

    #[test]
    fn stdio_loop_serves_protocol_and_survives_garbage_and_oversize() {
        let (_d, svc) = temp_service();
        let host: &AppService = &svc;
        let server = ac_mcp::agent::AgentServer::new(host, "t");
        let big = "x".repeat(ac_mcp::agent::MAX_MESSAGE_BYTES + 10);
        let input = format!(
            "{}\n\n{}\n{}\n{}\n{}\n",
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
            "garbage",
            big,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        );
        let mut out = Vec::new();
        serve_stdio(&server, std::io::Cursor::new(input.into_bytes()), &mut out);
        let lines: Vec<serde_json::Value> = String::from_utf8(out)
            .expect("utf8")
            .lines()
            .map(|l| serde_json::from_str(l).expect("every output line is valid JSON"))
            .collect();
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(lines[0]["result"]["instructions"].is_string());
        assert_eq!(lines[1]["error"]["code"], -32700);
        assert_eq!(lines[2]["error"]["code"], -32600);
        assert!(lines[3]["result"]["tools"].as_array().expect("tools").len() >= 13);
    }

    #[test]
    fn mcp_config_command_prints_snippets() {
        let (_d, svc) = temp_service();
        assert_eq!(
            run_command(
                &svc,
                Commands::Mcp {
                    action: McpCmd::Config
                },
                true
            ),
            0
        );
    }

    #[test]
    fn help_overview_lists_every_command_and_renders() {
        use clap::CommandFactory;
        let cmd = CliArgs::command();
        for sub in cmd.get_subcommands() {
            let name = sub.get_name();
            if name == "help" {
                continue;
            }
            assert!(
                HELP_INDEX.contains(name),
                "command '{name}' is missing from HELP_INDEX"
            );
            assert!(
                sub.get_about().is_some(),
                "command '{name}' has no description"
            );
        }
        let long = cmd.clone().render_long_help().to_string();
        assert!(long.contains("COMMANDS BY TASK") && long.contains("EXAMPLES"));
        // every nested subcommand also has help text
        for sub in cmd.get_subcommands() {
            for inner in sub.get_subcommands() {
                assert!(
                    inner.get_about().is_some(),
                    "{} {} has no description",
                    sub.get_name(),
                    inner.get_name()
                );
            }
        }
    }
}
