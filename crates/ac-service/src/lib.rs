//! Shared Core Application Service Layer (`AppService`).
//!
//! Single source of truth invoked identically by the GUI, CLI, System Tray,
//! and optional one-shot MCP server — zero duplicated business logic.

use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use thiserror::Error;

use ac_core::{
    build_default_dictionary, ConflictReport, CorrectionEngine, CorrectionRule, LabAnalysis,
    LayeredDictionary, RuleLayer,
};
pub mod agent_host;
pub mod learning;
pub mod resources;
use ac_dictpack::{CacheStats, MultiPackManager, PackMetadata, DEFAULT_CACHE_BUDGET_BYTES};
use ac_mcp::{DictionaryTransactionHost, OneShotMcpServer};
use ac_os::{CompatManager, StartupRegistrar, StartupStatus};
use ac_storage::{
    atomic_write, preview_import, read_bounded, read_export_file, write_export_file, AppConfig,
    BackupManager, BackupManifest, DiagnosticCategory, DiagnosticEvent, DiagnosticSeverity,
    DiagnosticsLog, ExportBundle, ExportScope, ImportPreview, PortablePaths, StorageError,
    CURRENT_CONFIG_SCHEMA,
};

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("update: {0}")]
    Update(String),
    #[error("Storage error: {0}")]
    Storage(#[from] StorageError),

    #[error("Rule conflict error: {0}")]
    Conflict(String),

    #[error("MCP error: {0}")]
    Mcp(String),

    #[error("OS error: {0}")]
    Os(#[from] ac_os::OsError),

    #[error("Invalid input: {0}")]
    InvalidInput(String),
}

pub type ServiceResult<T> = Result<T, ServiceError>;

/// Whether a mounted pack is a language the user can select or an auxiliary resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackRole {
    /// A correction-capable language dictionary (for example `en-US`, `hi-Latn`).
    Language,
    /// A protect-only spelling tier that extends a language (for example `hi-Latn-ext`).
    Auxiliary,
}

/// A mounted pack as shown to users, the CLI, the GUI and agents.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LoadedPackInfo {
    pub code: String,
    pub display_name: String,
    pub revision: String,
    pub license: String,
    pub role: PackRole,
    /// For auxiliary packs: the language they extend, e.g. `hi-Latn` for `hi-Latn-ext`.
    pub parent_language: Option<String>,
}

/// Pack names as shown to people. The shipped `hi-Latn-ambig` pack still calls itself
/// "opt-in" from before every pack became on by default; the label is corrected here so
/// the Settings window, CLI and About page do not contradict the real (ON) default.
pub fn shown_pack_name(raw: &str) -> String {
    raw.replace("(opt-in, protect-only)", "(protect-only)")
}

/// `hi-Latn-ext` -> `hi-Latn` (language-script prefix of a three-part auxiliary code).
pub fn auxiliary_parent(code: &str) -> Option<String> {
    let parts: Vec<&str> = code.split('-').collect();
    (parts.len() >= 3).then(|| parts[..2].join("-"))
}

/// Language a pack belongs to: `hi-Latn-ext` / `en-US-msp` -> `hi-Latn` / `en-US`; a plain
/// two-part code is its own language. English and Hinglish therefore switch on and off independently.
pub fn pack_language(code: &str) -> String {
    auxiliary_parent(code).unwrap_or_else(|| code.to_string())
}

/// Pack switch rule shared by start-up and live changes: a pack is on unless it, or its whole
/// language, is listed as off in the settings.
pub fn pack_enabled_in(cfg: &ac_storage::AppConfig, code: &str) -> bool {
    !cfg.disabled_packs.iter().any(|c| c == code)
        && !cfg.disabled_languages.contains(&pack_language(code))
}

/// A dictionary pack found on disk (`Dictionaries/Languages` or `Dictionaries/Optional`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct PackInfo {
    pub code: String,
    /// Language the pack belongs to (`hi-Latn-ext` -> `hi-Latn`).
    pub language: String,
    pub display_name: String,
    pub license: String,
    pub vocab_words: usize,
    pub rules: usize,
    /// Effective state: neither this pack nor its whole language is switched off.
    pub enabled: bool,
    /// The language's main dictionary (as opposed to an extra list that extends it).
    pub base: bool,
    /// Protect-only helper list (never used to correct text).
    pub auxiliary: bool,
    /// Lives in `Dictionaries/Optional` (separate licence terms) rather than `Languages`.
    pub optional: bool,
}

/// Former name of [`PackInfo`] (optional packs only).
pub type OptionalPackInfo = PackInfo;

/// Combined resource view for the CLI/GUI.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ResourceReport {
    pub snapshot: Option<resources::ResourceSnapshot>,
    pub governor: resources::GovernorReport,
    pub settings: ac_storage::ResourceConfig,
    pub pack_cache: std::collections::HashMap<String, CacheStats>,
}

/// High-level runtime status snapshot returned by `status` (GUI, Tray, CLI).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppStatus {
    pub version: String,
    pub enabled: bool,
    pub suggestions_enabled: bool,
    pub portable_mode: bool,
    pub portable_root: String,
    pub built_in_vocab_count: usize,
    pub built_in_rules_count: usize,
    pub user_words_count: usize,
    pub user_rules_count: usize,
    pub user_exceptions_count: usize,
    pub mcp_running: bool,
    pub mcp_addr: Option<String>,
    pub diagnostics_enabled: bool,
    /// Dictionary packs currently switched on / off (by code).
    #[serde(default)]
    pub packs_on: Vec<String>,
    #[serde(default)]
    pub packs_off: Vec<String>,
}

/// Individual check item inside the Self-Diagnostic Mode report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfCheckItem {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

/// Complete Self-Diagnostic Mode report (privacy-safe: captures zero typed text).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfDiagnosticReport {
    pub all_passed: bool,
    pub checks: Vec<SelfCheckItem>,
}

/// Repeatable benchmark summary targeting the spec's latency goals (<1ms rule lookup, <5ms p95 decision).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkReport {
    pub iterations: usize,
    pub explicit_lookup_avg_us: f64,
    pub fuzzy_decision_p50_us: f64,
    pub fuzzy_decision_p95_us: f64,
    pub meets_1ms_rule_target: bool,
    pub meets_5ms_p95_target: bool,
}

/// Shared application service coordinating config, engine, backups, MCP, and lifecycle.
pub struct AppService {
    pub paths: PortablePaths,
    pub config: Arc<RwLock<AppConfig>>,
    pub engine: Arc<RwLock<CorrectionEngine>>,
    pub compat: Arc<CompatManager>,
    pub diagnostics: Arc<Mutex<DiagnosticsLog>>,
    pub dict_packs: Arc<MultiPackManager>,
    /// Always-on (independent of the opt-in diagnostics log) record of packs that failed to
    /// load: file name and error only, never typed text. Shown by `status`.
    pack_problems: Mutex<Vec<String>>,
    mcp_server: Mutex<Option<OneShotMcpServer>>,
    shutting_down: AtomicBool,
    /// Fingerprint of the on-disk settings/dictionary files as last loaded, used by
    /// `reload_from_disk_if_changed` so a long-running background process picks up
    /// edits made by the separate Settings / CLI processes.
    disk_fingerprint: Mutex<DiskFingerprint>,
    governor: Mutex<resources::Governor>,
    learning: Mutex<learning::LearningState>,
    probe: Mutex<Arc<dyn resources::ResourceProbe>>,
    last_governor_tick: Mutex<Option<std::time::Instant>>,
}

/// Mounts the active updated pack of each language over the shipped one. A pack that fails to
/// open or validate is ignored (the shipped pack stays mounted); messages describe each failure.
fn mount_updated_packs(paths: &PortablePaths, packs: &MultiPackManager) -> Vec<String> {
    let store = ac_update::UpdateStore::new(&paths.root);
    let mut problems = Vec::new();
    for code in store.load_state().languages.keys() {
        if let Some((_rev, path)) = store.active_pack(code) {
            if let Err(e) = packs.mount(&path, DEFAULT_CACHE_BUDGET_BYTES) {
                problems.push(format!(
                    "updated pack for '{code}' rejected, using shipped pack: {e}"
                ));
            }
        }
    }
    problems
}

type DiskFingerprint = Vec<Option<(std::time::SystemTime, u64)>>;

fn fingerprint_paths(paths: &PortablePaths) -> DiskFingerprint {
    [
        paths.settings_file(),
        paths.user_words_file(),
        paths.user_rules_file(),
        paths.app_rules_file(),
        paths.user_exceptions_file(),
    ]
    .iter()
    .map(|p| {
        std::fs::metadata(p)
            .ok()
            .and_then(|m| m.modified().ok().map(|t| (t, m.len())))
    })
    .collect()
}

impl AppService {
    /// Opens or initializes the portable workspace rooted at `paths`, loading
    /// settings and user dictionaries with automatic recovery from corrupt files.
    pub fn open(paths: PortablePaths) -> ServiceResult<Arc<Self>> {
        paths.ensure_initialized()?;

        let config = match AppConfig::load_from_path(&paths.settings_file()) {
            Ok(c) => c,
            Err(_) => {
                // Attempt recovery from latest backup if settings.json is missing or corrupted
                let bm = BackupManager::new(paths.clone(), 10);
                let mut recovered = None;
                if let Ok(list) = bm.list_backups() {
                    if let Some(latest) = list.first() {
                        if bm.restore_backup(&latest.id).is_ok() {
                            recovered = AppConfig::load_from_path(&paths.settings_file()).ok();
                        }
                    }
                }
                let cfg = recovered.unwrap_or_default();
                let _ = cfg.save_to_path(&paths.settings_file());
                cfg
            }
        };

        let mut dict = build_default_dictionary();
        load_user_dictionary_files(&paths, &mut dict);
        dict.rebuild_indices();

        let mut diag =
            DiagnosticsLog::new(config.diagnostics.enabled, config.diagnostics.max_events);
        let dict_packs = Arc::new(MultiPackManager::new());
        let mut pack_problems: Vec<String> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&paths.dict_languages_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                let stem = p
                    .file_stem()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_string();
                if p.extension().and_then(|e| e.to_str()) == Some("acpack")
                    && pack_enabled_in(&config, &stem)
                {
                    if let Err(e) = dict_packs.mount(&p, DEFAULT_CACHE_BUDGET_BYTES) {
                        pack_problems.push(format!(
                            "{}: {}",
                            p.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                            e
                        ));
                        diag.record(
                            DiagnosticSeverity::Warn,
                            DiagnosticCategory::Dictionary,
                            "PACK_MOUNT_FAILED",
                            format!("Failed to mount language pack '{}': {}", p.display(), e),
                        );
                    }
                }
            }
        }
        for msg in mount_updated_packs(&paths, &dict_packs) {
            diag.record(
                DiagnosticSeverity::Warn,
                DiagnosticCategory::Dictionary,
                "UPDATED_PACK_REJECTED",
                msg,
            );
        }
        // `Arc::clone(&x)` would infer `T = dyn Trait` from the annotation and fail;
        // the method form clones the concrete Arc and then unsize-coerces it.
        let external_provider: Arc<dyn ac_core::extensions::ExternalDictProvider> =
            dict_packs.clone();
        let engine = CorrectionEngine::new(dict, config.engine.clone())
            .with_external_packs(external_provider);

        let disk_fingerprint = Mutex::new(fingerprint_paths(&paths));
        let svc = Arc::new(Self {
            paths,
            config: Arc::new(RwLock::new(config)),
            engine: Arc::new(RwLock::new(engine)),
            compat: Arc::new(CompatManager::new()),
            diagnostics: Arc::new(Mutex::new(diag)),
            pack_problems: Mutex::new(pack_problems),
            dict_packs,
            mcp_server: Mutex::new(None),
            shutting_down: AtomicBool::new(false),
            disk_fingerprint,
            governor: Mutex::new(resources::Governor::new()),
            learning: Mutex::new(learning::LearningState::default()),
            probe: Mutex::new(Arc::new(resources::SystemProbe)),
            last_governor_tick: Mutex::new(None),
        });
        svc.sync_optional_packs();
        Ok(svc)
    }

    pub fn status(&self) -> AppStatus {
        let (packs_on, packs_off): (Vec<_>, Vec<_>) =
            self.list_packs().into_iter().partition(|p| p.enabled);
        let cfg = self.config.read();
        let eng = self.engine.read();
        let mcp = self.mcp_server.lock();
        let mcp_running = mcp.as_ref().is_some_and(|s| s.is_running());
        let mcp_addr = mcp
            .as_ref()
            .filter(|s| s.is_running())
            .map(|s| s.local_addr().to_string());

        AppStatus {
            version: env!("CARGO_PKG_VERSION").to_string(),
            enabled: cfg.general.enabled,
            suggestions_enabled: cfg.engine.suggestions_enabled,
            portable_mode: cfg.general.portable_mode,
            portable_root: self.paths.root.display().to_string(),
            built_in_vocab_count: eng.dictionary.built_in_vocab.len(),
            built_in_rules_count: eng.dictionary.built_in_rules.len(),
            user_words_count: eng.dictionary.user_accepted_words.len(),
            user_rules_count: eng.dictionary.user_rules.len(),
            user_exceptions_count: eng.dictionary.user_exceptions.len(),
            mcp_running,
            mcp_addr,
            diagnostics_enabled: cfg.diagnostics.enabled,
            packs_on: packs_on.into_iter().map(|p| p.code).collect(),
            packs_off: packs_off.into_iter().map(|p| p.code).collect(),
        }
    }

    /// Transactionally validates, backs up, persists, and hot-reloads a new `AppConfig`.
    pub fn apply_config(&self, new_cfg: AppConfig) -> ServiceResult<()> {
        new_cfg.validate()?;

        if self.config.read().backups.auto_backup_before_changes {
            let bm = BackupManager::new(self.paths.clone(), new_cfg.backups.max_rotated_backups);
            let _ = bm.create_backup("pre_config_apply", false);
        }

        new_cfg.save_to_path(&self.paths.settings_file())?;

        // Hot-reload in-memory engine policy and diagnostics state
        {
            let mut eng = self.engine.write();
            eng.policy = new_cfg.engine.clone();
        }
        {
            let mut diag = self.diagnostics.lock();
            diag.set_enabled(new_cfg.diagnostics.enabled);
            diag.set_max_events(new_cfg.diagnostics.max_events);
            diag.record(
                DiagnosticSeverity::Info,
                DiagnosticCategory::Config,
                "CFG_APPLIED",
                "Configuration validated and applied transactionally.",
            );
        }
        *self.config.write() = new_cfg;
        self.sync_optional_packs();
        // Memory/RAM-mode changes take effect immediately (no restart).
        self.resource_tick_now();
        // A lowered MCP backup limit takes effect immediately.
        {
            let (keep, max_rot) = {
                let c = self.config.read();
                (c.mcp.backups_to_keep, c.backups.max_rotated_backups)
            };
            let _ = BackupManager::new(self.paths.clone(), max_rot).prune_labeled("mcp:", keep);
        }
        Ok(())
    }

    pub fn set_enabled(&self, enabled: bool) -> ServiceResult<()> {
        let mut cfg = self.config.read().clone();
        cfg.general.enabled = enabled;
        self.apply_config(cfg)
    }

    /// Validates and applies new resource settings immediately (persisted; no restart).
    pub fn set_resource_config(&self, res: ac_storage::ResourceConfig) -> ServiceResult<()> {
        let mut cfg = self.config.read().clone();
        cfg.resources = res;
        self.apply_config(cfg)
    }

    // ---------------- dictionary updates (explicit or monthly-automatic only) ----------------

    fn update_inputs(&self) -> ServiceResult<(String, Vec<String>)> {
        let u = self.config.read().updates.clone();
        if u.manifest_url.trim().is_empty() {
            return Err(ServiceError::Update(
                "no update source configured (set it with: AutoCorrect update-config --url <https URL> --key <public key>)".into(),
            ));
        }
        Ok((u.manifest_url, u.trusted_public_keys))
    }

    fn shipped_pack_path(&self, code: &str) -> Option<std::path::PathBuf> {
        let p = self.paths.dict_languages_dir.join(format!("{code}.acpack"));
        p.is_file().then_some(p)
    }

    fn now_unix() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    /// Checks for and installs dictionary updates using `transport`. Additive and signed; a
    /// pre-update backup is taken; running typing/corrections are never interrupted because the
    /// new pack is swapped in atomically after full validation. Returns the per-language report.
    pub fn dictionary_update(
        &self,
        transport: &dyn ac_update::Transport,
        only: Option<&[String]>,
        include_optional: bool,
    ) -> ServiceResult<ac_update::UpdateReport> {
        let (url, keys) = self.update_inputs()?;
        if self.config.read().backups.auto_backup_before_changes {
            let _ = self.create_backup("pre_dictionary_update", false);
        }
        let store = ac_update::UpdateStore::new(&self.paths.root);
        let updater = ac_update::Updater {
            store: &store,
            transport,
            trusted_keys: &keys,
            allow_loopback_http: false,
        };
        let shipped = |c: &str| self.shipped_pack_path(c);
        let report = updater
            .run(&url, &shipped, Self::now_unix(), only, include_optional)
            .map_err(|e| ServiceError::Update(e.to_string()))?;
        if report.any_updated() {
            for msg in mount_updated_packs(&self.paths, &self.dict_packs) {
                self.diagnostics.lock().record(
                    DiagnosticSeverity::Warn,
                    DiagnosticCategory::Dictionary,
                    "UPDATED_PACK_REJECTED",
                    msg,
                );
            }
            self.resource_tick_now();
        }
        Ok(report)
    }

    /// Reverts one language to its previous updated revision (or swaps forward again).
    pub fn dictionary_rollback(&self, language: &str) -> ServiceResult<u64> {
        let store = ac_update::UpdateStore::new(&self.paths.root);
        let rev = store
            .rollback(language)
            .map_err(|e| ServiceError::Update(e.to_string()))?;
        mount_updated_packs(&self.paths, &self.dict_packs);
        Ok(rev)
    }

    /// Removes the update for a language, returning to the pack that shipped with the app.
    pub fn dictionary_reset_to_shipped(&self, language: &str) -> ServiceResult<()> {
        let store = ac_update::UpdateStore::new(&self.paths.root);
        store
            .clear(language)
            .map_err(|e| ServiceError::Update(e.to_string()))?;
        if let Some(p) = self.shipped_pack_path(language) {
            let _ = self.dict_packs.mount(&p, DEFAULT_CACHE_BUDGET_BYTES);
        }
        Ok(())
    }

    fn optional_dir(&self) -> std::path::PathBuf {
        self.paths.dictionaries_dir.join("Optional")
    }

    /// Whether a pack is switched on: neither the pack itself nor its whole language is off.
    pub fn pack_enabled(&self, code: &str) -> bool {
        pack_enabled_in(&self.config.read(), code)
    }

    /// Every pack found on disk (shipped `Languages/` and `Optional/`), with its effective state.
    /// A pack whose code differs from its file name, or an optional pack that reuses a shipped
    /// code, is ignored: an optional pack can never replace a default dictionary.
    pub fn list_packs(&self) -> Vec<PackInfo> {
        let cfg = self.config.read().clone();
        let mut out = Vec::new();
        for (dir, optional) in [
            (self.paths.dict_languages_dir.clone(), false),
            (self.optional_dir(), true),
        ] {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                let path = e.path();
                let Some(stem) = path
                    .file_stem()
                    .and_then(|x| x.to_str())
                    .map(str::to_string)
                else {
                    continue;
                };
                if path.extension().and_then(|x| x.to_str()) != Some("acpack")
                    || (optional && self.shipped_pack_path(&stem).is_some())
                {
                    continue;
                }
                let Ok(p) = ac_dictpack::LazyDictPack::open(&path, 64 * 1024) else {
                    continue;
                };
                let m = p.metadata();
                if m.language_code != stem {
                    continue;
                }
                out.push(PackInfo {
                    enabled: pack_enabled_in(&cfg, &stem),
                    language: pack_language(&stem),
                    base: auxiliary_parent(&stem).is_none(),
                    code: stem,
                    display_name: shown_pack_name(&m.display_name),
                    license: m.license.clone(),
                    vocab_words: m.total_vocab_words,
                    rules: m.total_rules,
                    auxiliary: p.is_protect_only(),
                    optional,
                });
            }
        }
        out.sort_by(|a, b| (&a.language, !a.base, &a.code).cmp(&(&b.language, !b.base, &b.code)));
        out
    }

    /// Packs from `Dictionaries/Optional` only (kept for the `optional-packs` command).
    pub fn list_optional_packs(&self) -> Vec<PackInfo> {
        self.list_packs()
            .into_iter()
            .filter(|p| p.optional)
            .collect()
    }

    /// Language dictionaries (two-part codes such as `en-US`, `hi-Latn`) shipped in `Languages/`.
    pub fn available_languages(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .list_packs()
            .into_iter()
            .filter(|p| p.base && !p.optional)
            .map(|p| p.code)
            .collect();
        v.sort();
        v
    }

    /// Mounts every enabled pack and unloads every disabled one, each independently. A pack that is
    /// already mounted (for example an updated revision) is left as it is.
    pub fn sync_packs(&self) {
        let loaded = self.dict_packs.loaded_languages();
        for info in self.list_packs() {
            let dir = if info.optional {
                self.optional_dir()
            } else {
                self.paths.dict_languages_dir.clone()
            };
            if info.enabled {
                if !loaded.contains(&info.code) {
                    let _ = self.dict_packs.mount(
                        dir.join(format!("{}.acpack", info.code)),
                        DEFAULT_CACHE_BUDGET_BYTES,
                    );
                }
            } else {
                self.dict_packs.unload(&info.code);
            }
        }
    }

    /// Former name of [`AppService::sync_packs`].
    pub fn sync_optional_packs(&self) {
        self.sync_packs();
    }

    /// Whether `word` (lowercase) is a valid word in any mounted language pack.
    pub fn dict_packs_valid(&self, word: &str) -> bool {
        self.dict_packs.is_valid_in_any_pack(word)
    }

    /// User-selectable language packs currently mounted (code, version, licence).
    /// Auxiliary (protect-only) packs such as `hi-Latn-ext` are NOT languages and are listed
    /// separately by [`AppService::auxiliary_packs`].
    pub fn language_packs(&self) -> Vec<(String, String, String)> {
        self.loaded_pack_infos()
            .into_iter()
            .filter(|i| i.role == PackRole::Language)
            .map(|i| (i.code, i.revision, i.license))
            .collect()
    }

    /// Packs that were rejected at start-up (file name and reason), even when diagnostics are off.
    pub fn pack_problems(&self) -> Vec<String> {
        self.pack_problems.lock().clone()
    }

    /// Auxiliary resource packs currently mounted (protect-only spelling tiers).
    pub fn auxiliary_packs(&self) -> Vec<LoadedPackInfo> {
        self.loaded_pack_infos()
            .into_iter()
            .filter(|i| i.role == PackRole::Auxiliary)
            .collect()
    }

    /// Every mounted pack with its role and, for auxiliary packs, the language it extends.
    pub fn loaded_pack_infos(&self) -> Vec<LoadedPackInfo> {
        self.dict_packs
            .all_pack_info()
            .into_iter()
            .map(|(m, _protect_only)| {
                // Role follows the code: `hi-Latn-ext`, `en-US-rules`, `en-US-msp` extend a language;
                // `en-US` is a language. (Rules-bearing extras such as `en-US-rules` are not protect-only.)
                let parent = auxiliary_parent(&m.language_code);
                let role = if parent.is_some() {
                    PackRole::Auxiliary
                } else {
                    PackRole::Language
                };
                LoadedPackInfo {
                    parent_language: parent,
                    display_name: shown_pack_name(&m.display_name),
                    code: m.language_code,
                    revision: m.pack_version,
                    license: m.license,
                    role,
                }
            })
            .collect()
    }

    pub fn delete_backup(&self, id: &str) -> ServiceResult<()> {
        let max_rot = self.config.read().backups.max_rotated_backups;
        BackupManager::new(self.paths.clone(), max_rot).delete_backup(id)?;
        Ok(())
    }

    pub fn update_state(&self) -> ac_update::UpdateState {
        ac_update::UpdateStore::new(&self.paths.root).load_state()
    }

    /// Starts the optional automatic monthly check on a background thread if (and only if) the
    /// user enabled it, it is configured, the interval has elapsed, the user has been idle and
    /// memory is not under pressure. Returns whether a check was started.
    #[cfg(feature = "online-updates")]
    pub fn auto_update_if_due(self: &Arc<Self>, user_idle_ms: u64) -> bool {
        let u = self.config.read().updates.clone();
        let configured = !u.manifest_url.trim().is_empty() && !u.trusted_public_keys.is_empty();
        let st = self.update_state();
        let mem = self
            .probe
            .lock()
            .snapshot()
            .map_or(100.0, |s| s.system_used_percent);
        let now = Self::now_unix();
        if !ac_update::auto_check_due(&ac_update::AutoCheckInputs {
            enabled: u.auto_update_enabled,
            configured,
            now_unix: now,
            last_check_unix: st.last_check_unix,
            next_retry_unix: st.next_retry_unix,
            interval_days: u.check_interval_days,
            user_idle_ms,
            memory_used_percent: mem,
        }) {
            return false;
        }
        // Mark the attempt immediately so a crash/failure cannot cause a retry storm.
        let store = ac_update::UpdateStore::new(&self.paths.root);
        let mut state = store.load_state();
        state.next_retry_unix = Some(now + ac_update::schedule::RETRY_BACKOFF_SECS);
        let _ = store.save_state(&state);
        let svc = Arc::clone(self);
        std::thread::Builder::new()
            .name("ac-auto-update".into())
            .spawn(move || {
                let transport = ac_update::UreqTransport::new();
                let result = svc.dictionary_update(&transport, None, false);
                let store = ac_update::UpdateStore::new(&svc.paths.root);
                let mut st = store.load_state();
                st.last_result = Some(match result {
                    Ok(r) => format!("auto: {} updated", r.updated_languages().len()),
                    Err(e) => format!("auto check failed: {e}"),
                });
                let _ = store.save_state(&st);
            })
            .is_ok()
    }

    /// Takes a backup for a change requested through the MCP server (settings, personal
    /// dictionaries and dictionary-update state), then prunes MCP backups to the user's limit.
    /// These are `manual`-flagged so ordinary rotation can never evict them.
    pub fn mcp_backup(&self, tool: &str) -> ServiceResult<BackupManifest> {
        let (keep, max_rot) = {
            let c = self.config.read();
            (c.mcp.backups_to_keep, c.backups.max_rotated_backups)
        };
        let bm = BackupManager::new(self.paths.clone(), max_rot);
        let m = bm.create_backup(&format!("mcp:{tool}"), true)?;
        let _ = bm.prune_labeled("mcp:", keep);
        Ok(m)
    }

    /// Called by the pipeline when a correction of `original` was applied (optional
    /// number-only statistics; while learning is on, an in-memory count per word so that a fix
    /// the user mostly keeps is never learned away by an occasional undo).
    pub fn record_correction_applied(&self, original: &str) {
        let (stats, learn) = {
            let c = self.config.read();
            (c.learning.usage_statistics, c.learning.learn_from_undo)
        };
        let mut l = self.learning.lock();
        l.record_correction(stats);
        l.record_applied_word(original, learn);
    }

    /// Called when the user undid a correction and kept their original spelling. If learning is
    /// enabled and the same word was kept often enough, it becomes a permanent personal-dictionary
    /// entry + exception (visible and removable like any manual entry). Returns the learned word.
    pub fn record_correction_undone(&self, restored_original: &str) -> Option<String> {
        let (learn, thr, stats) = {
            let c = self.config.read();
            (
                c.learning.learn_from_undo,
                c.learning.undo_learn_threshold,
                c.learning.usage_statistics,
            )
        };
        let outcome = self
            .learning
            .lock()
            .record_undo(restored_original, learn, thr, stats);
        if let learning::UndoLearning::Learn(word) = outcome {
            if self.add_user_word(&word).is_ok() && self.add_exception(&word).is_ok() {
                return Some(word);
            }
        }
        None
    }

    /// Number-only usage counters (all zero unless `learning.usage_statistics` is on).
    pub fn usage_stats(&self) -> learning::UsageStats {
        self.learning.lock().stats.clone()
    }

    pub fn reset_usage_stats(&self) {
        self.learning.lock().stats = learning::UsageStats::default();
    }

    /// Personal dictionary contents for the GUI/CLI (sorted).
    pub fn personal_dictionary(&self) -> (Vec<String>, Vec<String>) {
        let eng = self.engine.read();
        let mut words: Vec<String> = eng.dictionary.user_accepted_words.iter().cloned().collect();
        let mut exc: Vec<String> = eng.dictionary.user_exceptions.iter().cloned().collect();
        words.sort();
        exc.sort();
        (words, exc)
    }

    pub fn remove_exception(&self, word: &str) -> ServiceResult<bool> {
        let removed = self.engine.write().dictionary.remove_exception(word.trim());
        if removed {
            self.persist_user_dictionaries()?;
        }
        Ok(removed)
    }

    /// Applies an aggressiveness preset (thresholds + informal-expansion gating) immediately.
    pub fn set_aggressiveness(&self, level: ac_core::Aggressiveness) -> ServiceResult<()> {
        let mut cfg = self.config.read().clone();
        level.apply_to(&mut cfg.engine);
        self.apply_config(cfg)
    }

    pub fn set_suggestions_enabled(&self, enabled: bool) -> ServiceResult<()> {
        let mut cfg = self.config.read().clone();
        cfg.engine.suggestions_enabled = enabled;
        self.apply_config(cfg)
    }

    /// Runs the Correction Laboratory analysis on arbitrary input text.
    pub fn analyze_lab_text(&self, text: &str, app_exe: Option<&str>) -> LabAnalysis {
        self.engine.read().analyze_text(text, app_exe)
    }

    // --- Dictionary CRUD (shared by GUI, CLI, and MCP) ---

    pub fn add_user_word(&self, word: &str) -> ServiceResult<()> {
        let clean = word.trim();
        if clean.is_empty() || clean.chars().count() > 64 {
            return Err(ServiceError::InvalidInput(
                "Word must be 1..=64 characters.".into(),
            ));
        }
        {
            let mut eng = self.engine.write();
            eng.dictionary.add_user_word(clean);
        }
        self.persist_user_dictionaries()
    }

    pub fn remove_user_word(&self, word: &str) -> ServiceResult<bool> {
        let removed = {
            let mut eng = self.engine.write();
            eng.dictionary.remove_user_word(word.trim())
        };
        if removed {
            self.persist_user_dictionaries()?;
        }
        Ok(removed)
    }

    pub fn add_exception(&self, word: &str) -> ServiceResult<()> {
        let clean = word.trim();
        if clean.is_empty() || clean.chars().count() > 64 {
            return Err(ServiceError::InvalidInput(
                "Exception must be 1..=64 characters.".into(),
            ));
        }
        {
            let mut eng = self.engine.write();
            eng.dictionary.add_exception(clean);
        }
        self.persist_user_dictionaries()
    }

    pub fn add_user_rule(&self, rule: CorrectionRule) -> ServiceResult<ConflictReport> {
        let norm = ac_core::normalize_rule(&rule);
        if norm.id.is_empty() || norm.source.is_empty() || norm.replacement.is_empty() {
            return Err(ServiceError::InvalidInput(
                "Rule id, source, and replacement must be non-empty.".into(),
            ));
        }
        let report = {
            let eng = self.engine.read();
            let mut candidate_rules: Vec<CorrectionRule> = eng
                .dictionary
                .user_rules
                .iter()
                .filter(|r| r.id != norm.id)
                .cloned()
                .collect();
            candidate_rules.push(norm.clone());
            ac_core::detect_conflicts(&candidate_rules, Some(&eng.dictionary.built_in_vocab))
        };
        if report.has_errors() {
            return Err(ServiceError::Conflict(format!(
                "Rule '{}' rejected due to {} conflict error(s).",
                norm.id,
                report.error_count()
            )));
        }
        {
            let mut eng = self.engine.write();
            eng.dictionary.add_user_rule(norm);
        }
        self.persist_user_dictionaries()?;
        Ok(report)
    }

    pub fn remove_user_rule(&self, id: &str) -> ServiceResult<bool> {
        let removed = {
            let mut eng = self.engine.write();
            eng.dictionary.remove_user_rule(id)
        };
        if removed {
            self.persist_user_dictionaries()?;
        }
        Ok(removed)
    }

    pub fn search_rules(&self, query: &str) -> Vec<(RuleLayer, CorrectionRule)> {
        self.engine
            .read()
            .dictionary
            .search_rules(query)
            .into_iter()
            .map(|(l, r)| (l, r.clone()))
            .collect()
    }

    pub fn check_conflicts(&self) -> ConflictReport {
        self.engine.read().check_conflicts()
    }

    // --- Export / Import ---

    pub fn export_bundle(
        &self,
        dest: &Path,
        scope: ExportScope,
        password: Option<&str>,
    ) -> ServiceResult<()> {
        let cfg = self.config.read().clone();
        let eng = self.engine.read();
        let bundle = ExportBundle {
            schema_version: CURRENT_CONFIG_SCHEMA,
            settings: scope.include_settings.then_some(cfg),
            user_words: if scope.include_user_words {
                let mut v: Vec<String> =
                    eng.dictionary.user_accepted_words.iter().cloned().collect();
                v.sort();
                v
            } else {
                Vec::new()
            },
            user_rules: if scope.include_user_rules {
                eng.dictionary.user_rules.clone()
            } else {
                Vec::new()
            },
            app_rules: if scope.include_app_rules {
                eng.dictionary.app_rules.clone()
            } else {
                Vec::new()
            },
            user_exceptions: if scope.include_exceptions {
                let mut v: Vec<String> = eng.dictionary.user_exceptions.iter().cloned().collect();
                v.sort();
                v
            } else {
                Vec::new()
            },
            scope,
        };
        write_export_file(dest, &bundle, password)?;
        Ok(())
    }

    pub fn preview_import_file(
        &self,
        src: &Path,
        password: Option<&str>,
    ) -> ServiceResult<ImportPreview> {
        let bundle = read_export_file(src, password)?;
        let eng = self.engine.read();
        Ok(preview_import(&bundle, &eng.dictionary))
    }

    pub fn apply_import_file(
        &self,
        src: &Path,
        password: Option<&str>,
    ) -> ServiceResult<ImportPreview> {
        let bundle = read_export_file(src, password)?;
        let preview = {
            let eng = self.engine.read();
            preview_import(&bundle, &eng.dictionary)
        };
        if preview.conflict_report.has_errors() {
            return Err(ServiceError::Conflict(format!(
                "Import blocked: {} rule conflict error(s) detected.",
                preview.conflict_report.error_count()
            )));
        }

        // Mandatory pre-import backup
        let max_rot = self.config.read().backups.max_rotated_backups;
        let bm = BackupManager::new(self.paths.clone(), max_rot);
        let _ = bm.create_backup("pre_import", false);

        if let Some(cfg) = bundle.settings {
            self.apply_config(cfg)?;
        }

        {
            let mut eng = self.engine.write();
            for w in bundle.user_words {
                eng.dictionary.add_user_word(w);
            }
            for e in bundle.user_exceptions {
                eng.dictionary.add_exception(e);
            }
            for r in bundle.user_rules {
                eng.dictionary
                    .user_rules
                    .retain(|existing| existing.id != r.id);
                eng.dictionary.user_rules.push(r);
            }
            for r in bundle.app_rules {
                eng.dictionary
                    .app_rules
                    .retain(|existing| existing.id != r.id);
                eng.dictionary.app_rules.push(r);
            }
            eng.dictionary.rebuild_indices();
        }
        self.persist_user_dictionaries()?;
        Ok(preview)
    }

    // --- Backups ---

    pub fn create_backup(&self, label: &str, manual: bool) -> ServiceResult<BackupManifest> {
        let max_rot = self.config.read().backups.max_rotated_backups;
        let bm = BackupManager::new(self.paths.clone(), max_rot);
        Ok(bm.create_backup(label, manual)?)
    }

    pub fn list_backups(&self) -> ServiceResult<Vec<BackupManifest>> {
        let max_rot = self.config.read().backups.max_rotated_backups;
        let bm = BackupManager::new(self.paths.clone(), max_rot);
        Ok(bm.list_backups()?)
    }

    pub fn restore_backup(&self, id: &str) -> ServiceResult<BackupManifest> {
        let max_rot = self.config.read().backups.max_rotated_backups;
        let bm = BackupManager::new(self.paths.clone(), max_rot);
        let manifest = bm.restore_backup(id)?;

        // Reload restored config and dictionaries into memory
        // Lock ordering: NEVER hold `engine.write()` while acquiring `config.write()` (prevents AB-BA deadlock).
        if let Ok(cfg) = AppConfig::load_from_path(&self.paths.settings_file()) {
            let policy = cfg.engine.clone();
            *self.config.write() = cfg;
            self.engine.write().policy = policy;
        }
        let mut dict = build_default_dictionary();
        load_user_dictionary_files(&self.paths, &mut dict);
        dict.rebuild_indices();
        self.engine.write().dictionary = dict;
        // The restored update-state may point at a different pack revision.
        mount_updated_packs(&self.paths, &self.dict_packs);

        Ok(manifest)
    }

    // --- Optional One-Shot MCP Server ---

    pub fn start_mcp(self: &Arc<Self>) -> ServiceResult<(String, String)> {
        let mut guard = self.mcp_server.lock();
        if guard.as_ref().is_some_and(|s| s.is_running()) {
            return Err(ServiceError::Mcp("MCP server is already running.".into()));
        }
        let cfg = self.config.read().mcp.clone();
        let host: Arc<dyn DictionaryTransactionHost> = self.clone();
        let srv =
            OneShotMcpServer::start(cfg.loopback_port, cfg.max_request_bytes, cfg.one_shot, host)
                .map_err(|e| ServiceError::Mcp(e.to_string()))?;
        let addr = srv.local_addr().to_string();
        let token = srv.session_token().to_string();
        *guard = Some(srv);
        self.diagnostics.lock().record(
            DiagnosticSeverity::Info,
            DiagnosticCategory::Mcp,
            "MCP_STARTED",
            format!("One-shot local MCP listener bound on {}", addr),
        );
        Ok((addr, token))
    }

    pub fn stop_mcp(&self) -> bool {
        let mut guard = self.mcp_server.lock();
        if let Some(mut srv) = guard.take() {
            srv.stop();
            self.diagnostics.lock().record(
                DiagnosticSeverity::Info,
                DiagnosticCategory::Mcp,
                "MCP_STOPPED",
                "MCP listener stopped cleanly.",
            );
            true
        } else {
            false
        }
    }

    // --- Startup Relocation Repair ---

    pub fn check_and_repair_startup(
        &self,
        registrar: &dyn StartupRegistrar,
        current_exe: &Path,
    ) -> ServiceResult<StartupStatus> {
        let status = registrar.inspect(current_exe)?;
        if let StartupStatus::EnabledStalePath { .. } = &status {
            if self.config.read().startup.start_with_windows {
                registrar.enable(current_exe)?;
                return Ok(registrar.inspect(current_exe)?);
            }
        }
        Ok(status)
    }

    // --- Diagnostics & Self-Diagnostic Mode ---

    pub fn query_diagnostics(
        &self,
        min_severity: Option<DiagnosticSeverity>,
    ) -> Vec<DiagnosticEvent> {
        self.diagnostics.lock().query(min_severity)
    }

    pub fn clear_diagnostics(&self) {
        self.diagnostics.lock().clear();
    }

    /// Privacy-preserving Self-Diagnostic Mode (never captures typed text).
    pub fn run_self_diagnostics(&self) -> SelfDiagnosticReport {
        let mut checks = Vec::new();

        // 1. Portable directory writability
        let writable = self.paths.check_writable();
        checks.push(SelfCheckItem {
            name: "portable_writability".into(),
            passed: writable.is_ok(),
            detail: match writable {
                Ok(()) => format!(
                    "Portable directory '{}' is writable.",
                    self.paths.root.display()
                ),
                Err(e) => e.to_string(),
            },
        });

        // 2. Config schema validity
        let cfg_valid = self.config.read().validate();
        checks.push(SelfCheckItem {
            name: "config_validity".into(),
            passed: cfg_valid.is_ok(),
            detail: match cfg_valid {
                Ok(()) => "Active settings.json passes all validation invariants.".into(),
                Err(e) => e.to_string(),
            },
        });

        // 3. Dictionary integrity & zero rule conflict errors
        let conflicts = self.check_conflicts();
        checks.push(SelfCheckItem {
            name: "dictionary_integrity".into(),
            passed: !conflicts.has_errors(),
            detail: format!(
                "Loaded {} vocab words, {} built-in rules, {} user rules; {} conflict error(s).",
                self.engine.read().dictionary.built_in_vocab.len(),
                self.engine.read().dictionary.built_in_rules.len(),
                self.engine.read().dictionary.user_rules.len(),
                conflicts.error_count()
            ),
        });

        // 4. Core engine sanity check (known typo + known valid word)
        let eng = self.engine.read();
        let d_typo = eng.evaluate_word("teh", &ac_core::WordContext::default());
        let d_valid = eng.evaluate_word("sign", &ac_core::WordContext::default());
        let engine_ok = d_typo.replacement.as_deref() == Some("the")
            && d_valid.kind == ac_core::DecisionKind::NoChange;
        checks.push(SelfCheckItem {
            name: "engine_smoke_test".into(),
            passed: engine_ok,
            detail: if engine_ok {
                "Verified explicit correction and false-positive protection.".into()
            } else {
                "Engine smoke test failed unexpected decision.".into()
            },
        });

        // 5. Optional MCP server idle verification
        let mcp_running = self
            .mcp_server
            .lock()
            .as_ref()
            .is_some_and(|s| s.is_running());
        checks.push(SelfCheckItem {
            name: "mcp_status".into(),
            passed: true,
            detail: if mcp_running {
                "One-shot MCP server currently active.".into()
            } else {
                "MCP server disabled (zero runtime footprint).".into()
            },
        });

        let all_passed = checks.iter().all(|c| c.passed);
        SelfDiagnosticReport { all_passed, checks }
    }

    /// Runs a repeatable in-process benchmark targeting the spec's latency goals.
    pub fn run_benchmark(&self, iterations: usize) -> BenchmarkReport {
        let iters = iterations.max(100);
        let eng = self.engine.read();
        let ctx = ac_core::WordContext::default();

        // Explicit rule lookup timing
        let t0 = Instant::now();
        for _ in 0..iters {
            let _ = eng.evaluate_word("teh", &ctx);
        }
        let explicit_avg_us = (t0.elapsed().as_nanos() as f64 / iters as f64) / 1000.0;

        // Fuzzy decision timing distribution
        let mut fuzzy_samples_us = Vec::with_capacity(iters);
        let probe_words = [
            "exampel",
            "performnce",
            "definitley",
            "appilcation",
            "kyeboard",
        ];
        for i in 0..iters {
            let w = probe_words[i % probe_words.len()];
            let s = Instant::now();
            let _ = eng.evaluate_word(w, &ctx);
            fuzzy_samples_us.push(s.elapsed().as_nanos() as f64 / 1000.0);
        }
        fuzzy_samples_us.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p50 = fuzzy_samples_us[iters / 2];
        let p95 = fuzzy_samples_us[(iters * 95) / 100];

        BenchmarkReport {
            iterations: iters,
            explicit_lookup_avg_us: explicit_avg_us,
            fuzzy_decision_p50_us: p50,
            fuzzy_decision_p95_us: p95,
            meets_1ms_rule_target: explicit_avg_us < 1000.0,
            meets_5ms_p95_target: p95 < 5000.0,
        }
    }

    // --- Independent Compressed Language Packs (`ac-dictpack`) ---

    pub fn mount_language_pack(&self, path: &Path) -> ServiceResult<PackMetadata> {
        self.dict_packs
            .mount(path, DEFAULT_CACHE_BUDGET_BYTES)
            .map_err(|e| {
                ServiceError::InvalidInput(format!("Failed to mount language pack: {}", e))
            })
    }

    /// Unloads a pack. Unloading a language also unloads the auxiliary packs that extend it
    /// (an auxiliary tier is meaningless without its language).
    pub fn unload_language_pack(&self, language_code: &str) -> bool {
        let aux: Vec<String> = self
            .auxiliary_packs()
            .into_iter()
            .filter(|a| a.parent_language.as_deref() == Some(language_code))
            .map(|a| a.code)
            .collect();
        for code in aux {
            self.dict_packs.unload(&code);
        }
        self.dict_packs.unload(language_code)
    }

    pub fn loaded_language_packs(&self) -> Vec<String> {
        self.dict_packs.loaded_languages()
    }

    pub fn pack_cache_stats(&self) -> std::collections::HashMap<String, CacheStats> {
        self.dict_packs.all_stats()
    }

    pub fn evict_pack_caches(&self) {
        self.dict_packs.evict_all_caches();
    }

    /// Re-reads settings and user dictionaries from disk when another process (the
    /// Settings window, the CLI, an MCP session) changed them. Returns `true` when a
    /// reload happened. An invalid settings file is ignored (current config is kept)
    /// and recorded in diagnostics; built-in data and mounted packs are untouched.
    pub fn reload_from_disk_if_changed(&self) -> bool {
        let now = fingerprint_paths(&self.paths);
        {
            let last = self.disk_fingerprint.lock();
            if *last == now {
                return false;
            }
        }
        match AppConfig::load_from_path(&self.paths.settings_file()) {
            Ok(cfg) if cfg.validate().is_ok() => {
                self.engine.write().policy = cfg.engine.clone();
                {
                    let mut diag = self.diagnostics.lock();
                    diag.set_enabled(cfg.diagnostics.enabled);
                    diag.set_max_events(cfg.diagnostics.max_events);
                }
                *self.config.write() = cfg;
            }
            _ => {
                self.diagnostics.lock().record(
                    DiagnosticSeverity::Warn,
                    DiagnosticCategory::Config,
                    "CFG_RELOAD_REJECTED",
                    "Settings file on disk was unreadable or invalid; keeping the active configuration.",
                );
            }
        }
        let mut dict = build_default_dictionary();
        load_user_dictionary_files(&self.paths, &mut dict);
        dict.rebuild_indices();
        self.engine.write().dictionary = dict;
        *self.disk_fingerprint.lock() = now;
        self.sync_optional_packs();
        self.resource_tick_now();
        true
    }

    /// Replaces the resource probe (tests / alternative platforms).
    pub fn set_resource_probe(&self, probe: Arc<dyn resources::ResourceProbe>) {
        *self.probe.lock() = probe;
    }

    /// Runs one governor step immediately (settings changed or an explicit request).
    pub fn resource_tick_now(&self) -> resources::GovernorAction {
        let cfg = self.config.read().resources.clone();
        let probe = Arc::clone(&*self.probe.lock());
        let action = self
            .governor
            .lock()
            .tick(&cfg, &self.dict_packs, probe.as_ref());
        *self.last_governor_tick.lock() = Some(std::time::Instant::now());
        action
    }

    /// Throttled governor step for the background worker's idle loop (at most every 5 s).
    pub fn resource_tick_throttled(&self) -> Option<resources::GovernorAction> {
        {
            let last = self.last_governor_tick.lock();
            if last.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(5)) {
                return None;
            }
        }
        Some(self.resource_tick_now())
    }

    /// Live resource readings + governor state for the CLI/GUI.
    pub fn resource_report(&self) -> ResourceReport {
        let cfg = self.config.read().resources.clone();
        let snapshot = Arc::clone(&*self.probe.lock()).snapshot();
        let governor = self.governor.lock().report(&cfg, &self.dict_packs);
        ResourceReport {
            snapshot,
            governor,
            settings: cfg,
            pack_cache: self.dict_packs.all_stats(),
        }
    }

    /// Complete graceful shutdown releasing MCP server and marking service inactive.
    pub fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        let _ = self.stop_mcp();
        self.compat.clear_pauses();
        self.dict_packs.evict_all_caches();
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Acquire)
    }

    fn persist_user_dictionaries(&self) -> ServiceResult<()> {
        let eng = self.engine.read();
        let mut words: Vec<String> = eng.dictionary.user_accepted_words.iter().cloned().collect();
        words.sort();
        let words_bytes =
            serde_json::to_vec_pretty(&words).map_err(|e| StorageError::Parse(e.to_string()))?;
        atomic_write(&self.paths.user_words_file(), &words_bytes)?;

        let rules_bytes = serde_json::to_vec_pretty(&eng.dictionary.user_rules)
            .map_err(|e| StorageError::Parse(e.to_string()))?;
        atomic_write(&self.paths.user_rules_file(), &rules_bytes)?;

        let app_rules_bytes = serde_json::to_vec_pretty(&eng.dictionary.app_rules)
            .map_err(|e| StorageError::Parse(e.to_string()))?;
        atomic_write(&self.paths.app_rules_file(), &app_rules_bytes)?;

        let mut exc: Vec<String> = eng.dictionary.user_exceptions.iter().cloned().collect();
        exc.sort();
        let exc_bytes =
            serde_json::to_vec_pretty(&exc).map_err(|e| StorageError::Parse(e.to_string()))?;
        atomic_write(&self.paths.user_exceptions_file(), &exc_bytes)?;

        Ok(())
    }
}

impl DictionaryTransactionHost for AppService {
    fn snapshot_dictionary(&self) -> LayeredDictionary {
        self.engine.read().dictionary.clone()
    }

    fn commit_dictionary_changes(
        &self,
        add_words: Vec<String>,
        remove_words: Vec<String>,
        add_rules: Vec<CorrectionRule>,
        remove_rule_ids: Vec<String>,
    ) -> Result<(), String> {
        let max_rot = self.config.read().backups.max_rotated_backups;
        let bm = BackupManager::new(self.paths.clone(), max_rot);
        let _ = bm.create_backup("pre_mcp_commit", false);

        {
            let mut eng = self.engine.write();
            for w in add_words {
                eng.dictionary.add_user_word(w);
            }
            for w in remove_words {
                eng.dictionary.remove_user_word(&w);
            }
            for id in remove_rule_ids {
                eng.dictionary.user_rules.retain(|r| r.id != id);
            }
            for r in add_rules {
                eng.dictionary
                    .user_rules
                    .retain(|existing| existing.id != r.id);
                eng.dictionary.user_rules.push(ac_core::normalize_rule(&r));
            }
            eng.dictionary.rebuild_indices();
        }
        self.persist_user_dictionaries().map_err(|e| e.to_string())
    }
}

fn load_user_dictionary_files(paths: &PortablePaths, dict: &mut LayeredDictionary) {
    const LIMIT: usize = 8 * 1024 * 1024;
    if let Ok(bytes) = read_bounded(&paths.user_words_file(), LIMIT) {
        if let Ok(words) = serde_json::from_slice::<Vec<String>>(&bytes) {
            for w in words {
                dict.add_user_word(w);
            }
        }
    }
    if let Ok(bytes) = read_bounded(&paths.user_rules_file(), LIMIT) {
        if let Ok(rules) = serde_json::from_slice::<Vec<CorrectionRule>>(&bytes) {
            dict.user_rules = rules;
        }
    }
    if let Ok(bytes) = read_bounded(&paths.app_rules_file(), LIMIT) {
        if let Ok(rules) = serde_json::from_slice::<Vec<CorrectionRule>>(&bytes) {
            dict.app_rules = rules;
        }
    }
    if let Ok(bytes) = read_bounded(&paths.user_exceptions_file(), LIMIT) {
        if let Ok(exc) = serde_json::from_slice::<Vec<String>>(&bytes) {
            for e in exc {
                dict.add_exception(e);
            }
        }
    }
}
