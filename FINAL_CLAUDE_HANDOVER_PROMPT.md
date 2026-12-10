# Final Continuation & Engineering Handover Prompt — WinAutoCorrect (Rust)

**Target Consumer:** Claude (orchestrating Gemini Hydrogen subagents)  
**Project:** WinAutoCorrect (`0.1.0` — Portable, Offline-First, System-Wide Windows Autocorrect Application in Rust 2021)  
**Included Materials:** Complete Stage 2 repository (`win-autocorrect-stage2.zip`), Stage 2 Audit Report (`STAGE2_AUDIT_AND_FINDINGS_REPORT.md`), Stage 1 Handover (`STAGE1_HANDOVER.md`), Original Specs (`docs/specs/`).

---

## Role & Operating Mandate for Claude + Hydrogen Subagents

You are taking over **WinAutoCorrect** after two complete autonomous engineering passes (Stage 1 Builder + Stage 2 Independent Auditor/Debugger). Your job is to take this verified, hardened 9-crate Rust workspace to **compiled, tested, Windows-ready production quality** by dispatching bounded Gemini Hydrogen subagents in parallel where appropriate while **preserving all verified architecture, security invariants, and regression tests** — do **not** rewrite working subsystems from scratch.

**Core Non-Negotiable Product Invariants (from `docs/specs/`):**
1. **False-Positive Prevention Over Aggressiveness:** Never silently mangle valid English words, valid Hinglish/code-switched tokens, URLs, emails, paths, numbers, versions, code identifiers, acronyms, or mid-sentence proper nouns.
2. **Offline-First & Zero Telemetry:** 100% local execution; zero network activity by default; opt-in diagnostics NEVER log typed text, passwords, window titles, or clipboard contents.
3. **Strict Portable-First Storage:** All mutable state lives adjacent to `AutoCorrect.exe` (`Config/`, `Dictionaries/`, `Backups/`, `Exports/`, `Diagnostics/`); never silently falls back to `%APPDATA%`.
4. **Non-Overridable Security & Privacy Locks:** Password managers and secure/password input fields (`ES_PASSWORD` / UIA `IsPassword`) are ALWAYS excluded; elevated (UAC) windows are skipped cleanly; clipboard fallback is OFF by default and sequence-number guarded.
5. **Performance & Footprint Targets:** Single portable executable; `15–30 MB` idle / `< 50 MB` active RAM; `< 1 ms` explicit rule lookup; `< 5 ms` p95 decision latency.
6. **License Hygiene:** Core binary and bundled default packs MUST remain compatible with `MIT OR Apache-2.0`. Never bundle GPLv3, FUTO Source First 1.1, CC BY-NC-SA 3.0, or CC-BY-SA-4.0 assets into the core binary or default packs.

---

## 1. Complete Development History: Original Development (V1 Baseline)

### What the First Agent Was Instructed to Build
From `docs/specs/prompt-given-to-chatgpt.txt`, `chatgpt's-response.txt`, and `autocorrect_opus_master_prompt.md`, the original objective was to build a lightweight, portable, privacy-preserving, system-wide Windows 10/11 autocorrect application in Rust — inspired by the best lessons of AutoHotkey autocorrect scripts (such as the Endolith `-ign` → `-ing` exception lessons) while avoiding AutoHotkey's fragile hook/clipboard races, Electron's RAM bloat, and cloud-keyboard privacy risks.

### What Was Implemented in V1 Baseline (8 Crates)
- **`crates/ac-core`:** Platform-agnostic `CorrectionEngine` with layered dictionary precedence (`User Exceptions` → `CaseSensitive App/User Rules` → `Protected Token Classifier` → `App Rules` → `User Rules` → `User Accepted Words` → `Built-In Rules` → `Optional Language Improvements` → `Built-In Vocab` → `Mid-Sentence Proper Noun Guard` → `3-Tier Fuzzy Damerau-Levenshtein + QWERTY Adjacency Ranker with Ambiguity Margin`), case & typographic apostrophe (`\u{2019}`) preservation, conflict/cycle detector (`conflict.rs`), Correction Laboratory (`analyze_text`), and V1.x extension seams (`extensions.rs`).
- **`crates/ac-storage`:** `PortablePaths`, `safe_join()` path-traversal & Windows reserved-name guard, crash-safe `atomic_write()` + `read_bounded()`, versioned `AppConfig` validator, rotated `BackupManager`, Argon2id + ChaCha20-Poly1305 AEAD encrypted export/import (`crypto.rs`, `transfer.rs`), and opt-in privacy-safe `DiagnosticsLog`.
- **`crates/ac-os`:** OS-isolated traits (`WindowFocusProvider`, `TextInjector`, `ClipboardGuard`, `StartupRegistrar`), `CompatManager` (non-overridable password-manager & password-field locks, default exclusions for IDEs/terminals/fullscreen games/RDP), bounded lock-free `crossbeam-channel` hook queue (`InputQueueProducer`), stale-sequence & focus-change rejection (`ReplacementCoordinator`), loop-free immediate Backspace undo (`InputPipeline`), `#[cfg(windows)]` Win32 implementation (`windows_impl.rs`), and cross-platform mock simulator (`mock.rs`).
- **`crates/ac-mcp`:** Disabled-by-default, loopback-only (`127.0.0.1`), one-shot MCP server strictly allowlisted to dictionary CRUD, conflict checking, preview, and transactional commit with per-session 256-bit bearer token.
- **`crates/ac-service`, `crates/ac-cli`, `crates/ac-gui`, `crates/ac-app`:** Shared `AppService` business layer, full-parity `clap` CLI with `--json` and semantic exit codes (`0, 2, 3, 4, 5, 6`), `eframe`/`egui` GUI with `StagedSettingsModel` (transactional Apply/Cancel/Reset Section/Restore Defaults) and live Correction Laboratory, and single executable `AutoCorrect.exe`.

---

## 2. First Agent's Stage 1 Continuation Work

In Stage 1 continuation, the first agent expanded the workspace from 8 to **9 crates** and added multilingual/compression infrastructure:
1. **New Crate `crates/ac-dictpack`:** Implemented the custom binary `ACPK1` block-sharded compressed dictionary format (`format.rs`) with pure-Rust `flate2` (`miniz_oxide`) + `crc32fast`, plus `LazyDictPack` and `MultiPackManager` (`cache.rs`) with a default 4 MiB byte-bounded LRU cache.
2. **Research Conducted (FUTO vs. Public Alternatives):** Evaluated FUTO Keyboard (rejected: non-FOSS FUTO Source First License 1.1 + ~49 MB Llama `.gguf` transformer violates RAM budget), HeliBoard (rejected: GPLv3), FlorisBoard (Apache-2.0, deprecated dictionary tools), SCOWL + SymSpell `frequency_dictionary_en_82_765.txt` (selected: MIT/permissive), AI4Bharat Aksharantar + IndicCorp v2 (selected: CC0/CC-BY-4.0), and Google Research Dakshina (CC-BY-SA-4.0, isolated to optional/eval-only). *(Note: Stage 1 erroneously selected Birkbeck as a rule source — corrected in Stage 2 below!)*
3. **English & Hinglish Starter Datasets & Compiler:** Created `datasets/en-US/source.json`, `datasets/hi-Latn/source.json`, and `scripts/build_dictpacks.py`, compiling `Dictionaries/Languages/en-US.acpack` and `hi-Latn.acpack` (starter ~192–196 word seeds because the VM lacked outbound internet).
4. **Multilingual UI Catalog & Translation Audit:** Added `crates/ac-core/src/i18n.rs` (`UiLanguagePack`, `UiCatalog` with `en-US` fallback and `missing_keys()`), created runtime UI packs under `Dictionaries/Languages/ui/{en-US,hi-Latn,hi-IN}.json`, and separated 5 proposed UI fixes into `docs/i18n/proposed_translations.json` and `docs/i18n/TRANSLATION_AUDIT.md`.
5. **Service Mount Hooks:** Wired `MultiPackManager` into `AppService` (`mount_language_pack`, `unload_language_pack`, `pack_cache_stats`, `evict_pack_caches`, cache eviction on `shutdown()`), though it was not yet wired into `CorrectionEngine::evaluate_word()`.

---

## 3. Second Agent's Independent Audit, Stress Testing, Security Fixes & Optimizations (Stage 2)

The second agent performed a complete ground-truth reconstruction, live web license verification, adversarial fuzzing, 82,765-word compression benchmarking, multilingual/Hinglish auditing, and implemented **14 patched Rust files + v2 binary packs + permanent regression tests**:

### Security Vulnerabilities Discovered & Fixed
1. **SEC-01 (High — FIXED):** `ac-dictpack/src/format.rs` & `cache.rs` lacked bounds validation on shard `compressed_len`/`offset`, allowing a 203-byte forged `.acpack` (`compressed_len = u32::MAX`) to trigger a 4 GiB OOM allocation. Fixed with strict `file_len`, `MAX_SHARD_COMPRESSED_BYTES`, `MAX_SHARD_UNCOMPRESSED_BYTES`, duplicate-key, and 64 KiB pre-alloc hint guards + Rust regression test.
2. **SEC-02 (High — FIXED):** `ac-mcp/src/lib.rs` called `BufReader::read_line()` unbounded before checking `max_request_bytes`, allowing unauthenticated local OOM DoS. Fixed by wrapping `&stream` in `Read::take(max_request_bytes + 1)` + capping staged queues at 10,000 items.
3. **SEC-03 (Medium — FIXED):** `ac-dictpack` `CompressionCodec::Raw` bypassed `MAX_SHARD_UNCOMPRESSED_BYTES`. Fixed + exact uncompressed length check enforced.
4. **SEC-04 (Medium — FIXED):** `ac-storage/src/portable.rs` `safe_join()` bypassed Windows reserved names with trailing spaces/dots (`"CON .txt"`, `"NUL."`) and allowed `"."` empty joins. Fixed + Rust regression test.
5. **SEC-05 (Medium — DEFERRED):** `ac-cli` `--password` CLI flag exposes passphrases in process lists (add `--password-stdin` / env var in next phase).

### Functional, Concurrency & Win32 Bugs Discovered & Fixed
1. **BUG-01 (High — FIXED):** AB-BA lock-ordering deadlock in `ac-service/src/lib.rs::restore_backup()` (`engine.write()` → `config.write()` vs. `config.read()` → `engine.read()` in `status()`/`export_bundle()`). Fixed lock ordering.
2. **BUG-02 (High — FIXED):** `ac-storage/src/backup.rs::restore_backup()` created `pre_restore_safety` *before* reading `snap_dir`, causing `rotate_auto_backups()` with `max_rotated == 1` to delete the target backup mid-restore! Fixed by staging target files in memory first + single `SystemTime::now()` call + Rust regression test.
3. **BUG-03 (High — FIXED):** `ac-os/src/pipeline.rs` cleared `word_buf` at 64 chars, causing suffixes of >64-char URLs/tokens (e.g., ending in `teh`) to be autocorrected. Fixed with `word_buf_overflowed: bool` + Rust regression test.
4. **BUG-04 (High — FIXED):** `ac-os/src/windows_impl.rs`: (a) `map_vk_to_event` forced all letters lowercase — fixed with `GetKeyState(VK_SHIFT`/`VK_CAPITAL)`; (b) `ES_PASSWORD` only checked top-level `HWND` — fixed with `GetGUIThreadInfo().hwndFocus`; (c) `restore_snapshot` leaked injected text when original clipboard was empty — fixed with `EmptyClipboard()`.
5. **BUG-05 (Medium — FIXED):** Wired `MultiPackManager` into `CorrectionEngine::evaluate_word()` via new `ac_core::extensions::ExternalDictProvider` trait (homograph guards, external valid words, external rules) + Rust regression test.
6. **BUG-06 (Medium — FIXED):** `ac-mcp` `DictCommit` now preserves staged changes if persistence fails; fixed false duplicate conflicts on rule updates in both `ac-mcp` and `ac-storage::transfer::preview_import`.
7. **BUG-07 (Medium — FIXED):** Fixed `("touché", "touché")` → `("touche", "touché")` in `improvements.rs`, `ExplicitOutput` false `SelfMapping` in `conflict.rs`, stale `by_len` frequency in `VocabularyIndex::insert()`, and split `app_cs`/`app_ci` in `LayeredDictionary`.

### Compression & Performance Optimization (Empirically Verified at 82,765 Words)
- Stage 1's `ACPK1` v1 (`len_only` sharding) averaged **126.5 KiB/shard** and hit **15.7 ms p50 / 40.1 ms p95** cold shard decompression at 82,765 words (8× over the `< 5 ms p95` target).
- Stage 2 upgraded `ACPK1` to **v2 `(len_clamped << 5) | first_letter_idx` sub-sharding** (maintaining full v1 read compatibility in `LazyDictPack`), reducing average shard size to **1.7 KiB** and cutting cold shard latency to **116.7 µs p50 / 347.8 µs p95** (**134× p50 / 115× p95 speedup**) at only `+2.1%` disk overhead (`757.9 KiB`, `2.05×` ratio). Warm cache lookup is **0.56 µs p50**, and `88.8%` of shards remain compressed on disk during active queries.
- Also fixed `O(N²)` index rebuild in `AppService::apply_import_file()`.

### Dictionary, Licensing & Multilingual Improvements
- **Critical License Correction:** Independent verification at [Oxford LLDS](https://llds.ling-phil.ox.ac.uk/llds/xmlui/handle/20.500.14106/0643?show=full) revealed **Birkbeck Spelling Error Corpus is `CC BY-NC-SA 3.0`** (incompatible with `MIT OR Apache-2.0`). Reclassified Birkbeck to **Internal Evaluation Only** in `datasets/en-US/source.json`.
- **Hinglish & English Fixes:** Removed false-positive rules `theke -> theek` (valid Hindi noun `ठेके`) and `bahot -> bahut` (valid Hinglish variant) from `hi-Latn`; removed 4 valid English words (`therefor`, `calender`, `publically`, `wether`) from `BUILTIN_RULES`; added missing bigram vocabulary words (`i`, `am`, `thank`, `ko`, `file`, `meeting`, `update`) and core Hindi postpositions; expanded `hi-Latn` `homograph_guards` from 26 → 52; recompiled v2 `.acpack` binaries.
- **Translation Validation:** Independently audited all 5 Stage 1 UI proposals (confirmed 3, refined 2) and added 4 new Stage 2 proposals in `docs/i18n/proposed_translations.json` and `docs/i18n/TRANSLATION_AUDIT.md` (strictly separated from runtime packs).

---

## 4. Current Application State (End-to-End Architecture & Exact Commands)

### Workspace Layout & Dependencies (`Cargo.toml`, Rust 2021, MSRV 1.78)
- `crates/ac-core`: Engine, layered dictionary, fuzzy ranker, protected classifier, conflict detector, i18n catalog, `ExternalDictProvider` trait.
- `crates/ac-dictpack`: `ACPK1` v1/v2 binary format, `LazyDictPack` (byte-bounded LRU), `MultiPackManager` (implements `ExternalDictProvider`). Uses `flate2` (`rust_backend`), `crc32fast`, `parking_lot`.
- `crates/ac-storage`: `PortablePaths`, `safe_join`, `atomic_write`, `AppConfig`, `BackupManager`, `crypto` (`argon2` + `chacha20poly1305` + `zeroize`), `transfer`, `diagnostics`.
- `crates/ac-os`: `CompatManager`, `InputPipeline`, `ReplacementCoordinator`, `mock`, `windows_impl` (`windows-sys 0.59`).
- `crates/ac-mcp`: Loopback one-shot dictionary-only MCP server with 256-bit bearer token and bounded stream reads.
- `crates/ac-service`: Shared `AppService` coordinating config, engine + mounted `.acpack`s, backups, MCP, diagnostics, self-test, benchmarks.
- `crates/ac-cli`, `crates/ac-gui` (`eframe`/`egui 0.29`), `crates/ac-app` (`AutoCorrect.exe`).

### End-to-End Runtime Evaluation Flow (`CorrectionEngine::evaluate_word`)
1. Strip outer punctuation & normalize typographic apostrophe (`\u{2019}` → `'`).
2. Check **User Exceptions** → if matched, `NoChange`.
3. Check **Case-Sensitive App/User Rules** (explicit overrides).
4. Check **Protected Token Classifier** (URLs, emails, paths, numbers/versions, code identifiers, acronyms, mentions/hashtags, control/zero-width chars).
5. Check **App-Specific Rules** → **User Rules** → **User Accepted Words** → **Mounted Pack Homograph Guards (`ExternalDictProvider`)** → **Built-In Rules** → **Mounted Pack Rules (`ExternalDictProvider`)**.
6. Check **Optional Language Improvements** (double-cap, unambiguous contractions, opt-in diacritics, 3+ repeated chars, safe affixes with exception lists).
7. Check **Valid Word** (`built_in_vocab` OR `ExternalDictProvider::is_valid_word`).
8. Check **Mid-Sentence Proper Noun Guard** → **3-Tier Fuzzy Damerau-Levenshtein + QWERTY Ranker** (requires `score >= 0.86` AND `margin >= 0.14` for silent auto-correct).

### Exact Build, Test & Verification Commands (Run First on Rust Host!)
```bash
# 1. Verify / rebuild v2 .acpack binaries and run 82k scale benchmark
python3 scripts/build_dictpacks.py

# 2. First compilation, lint, and full test gate (including all Stage 2 regression tests!)
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --package ac-service --test integration_and_stress
cargo bench -p ac-core

# 3. Cross-check Windows native module (if x86_64-pc-windows-gnu or MSVC target installed)
cargo check --workspace --target x86_64-pc-windows-gnu

# 4. CLI smoke checks
cargo run -p ac-app -- status --json
cargo run -p ac-app -- self-test --json
cargo run -p ac-app -- lab "THis is teh recieve test. Kal meeting hai, bahot theke ka kaam hai." --json
```

### Strict Status Breakdown
- **Implemented & Statically/Script Verified:** All 9 crates, `ACPK1` v2 binary format & sub-sharded packs, Stage 2 security/concurrency/functional/dictionary fixes, `ExternalDictProvider` wiring, 4+ new permanent Rust regression test suites.
- **Unverified (Requires Rust Host):** First live `cargo check`/`clippy`/`test` execution (specifically verifying `windows-sys 0.59` `GlobalFree`/`GUITHREADINFO` imports and `eframe 0.29` closure signature).
- **Proposed Only (Not Merged):** 9 UI translation proposals in `docs/i18n/proposed_translations.json` (`hi-Latn`, `hi-IN`).
- **Incomplete (Next Phase):** Full upstream 82k English (SCOWL + SymSpell MIT) and Hinglish (Aksharantar CC0/CC-BY-4.0 + IndicCorp v2 CC0) corpus ingestion; `ac-app/src/main.rs` Win32 hook + `InputPipeline` worker + native system tray wiring; `ToUnicodeEx` + UIA `IsPassword` + `OpenProcessToken` UAC check; `ac-gui` `UiCatalog` integration; `ac-cli` `mcp start` blocking wait & `--password-stdin`; Unicode NFC normalization.

---

## 5. Next Development Phase: Actionable Plan for Claude + Hydrogen Subagents

Execute the following **dependency-ordered roadmap**, dispatching bounded Gemini Hydrogen subagents in parallel where tasks touch independent crates/assets:

### Phase A — Immediate Compilation, Lint & Green-Test Gate (Blocking First Step)
- **Owner:** Claude (main loop)
- Run `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.
- Fix any minor `rustc` / `windows-sys 0.59` (`GlobalFree` module path, `GUITHREADINFO`) or `eframe 0.29` compiler mismatches without weakening any Stage 2 security guards or tests.
- Run `cargo test --package ac-service --test integration_and_stress` to verify all Stage 2 regression tests pass live against `Dictionaries/Languages/{en-US,hi-Latn}.acpack`.

### Phase B — Parallel Bounded Hydrogen Subagent Dispatch (After Phase A Is Green)
Dispatch **4 independent Hydrogen subagents concurrently**:
1. **Hydrogen Subagent 1 — Upstream Corpus Ingestion & Fuzzy Pack Integration (`datasets/`, `scripts/`, `ac-dictpack`, `ac-core`):**
   - Download & ingest SymSpell `frequency_dictionary_en_82_765.txt` (MIT) + SCOWL into `datasets/en-US/source.json` (never bundling Birkbeck CC BY-NC-SA 3.0) and AI4Bharat Aksharantar (CC0/CC-BY-4.0 splits only, excluding Dakshina CC-BY-SA-4.0) + IndicCorp v2 (CC0) into `datasets/hi-Latn/source.json`.
   - Compile v2 `.acpack` binaries via `scripts/build_dictpacks.py` and verify `< 500 µs` p95 cold shard load and **0 false positives** across an expanded 200+ case English + Hinglish code-switching golden corpus.
   - Wire `LazyDictPack::vocab_shards_for_fuzzy(char_len, max_dist, first_char_hint)` into `ExternalDictProvider` so fuzzy spellchecking can query large `.acpack` vocabularies lazily without loading them into `VocabularyIndex`.
2. **Hydrogen Subagent 2 — Multilingual UI Review, Merge & `ac-gui` i18n Wiring (`docs/i18n/`, `Dictionaries/Languages/ui/`, `crates/ac-gui`):**
   - Review all 9 proposals in `docs/i18n/proposed_translations.json` (naturalness, register consistency, menu length), merge approved changes into `Dictionaries/Languages/ui/{hi-Latn,hi-IN}.json`, and verify `UiCatalog::missing_keys()` returns `[]` for all shipped UI packs.
   - Wire `UiCatalog` into `ac-gui/src/lib.rs` (replacing hardcoded English labels) and add a Language selector in `SettingsSection::Languages`.
   - Add `unicode-normalization` (NFC) to `ac-core` normalization so NFD combining diacritics match NFC entries cleanly.
3. **Hydrogen Subagent 3 — Windows Native Runtime Wiring & Hardening (`crates/ac-os/src/windows_impl.rs`, `crates/ac-app/src/main.rs`):**
   - Wire `InputPipeline` worker thread + `install_keyboard_hook()` on a dedicated Win32 message-loop thread in `ac-app/src/main.rs`, plus native Windows system tray (`Shell_NotifyIconW` or `tray-icon`) supporting minimize-to-tray and full Exit teardown.
   - Upgrade `windows_impl.rs`: `ToUnicodeEx` dead-key/layout translation, UI Automation (`IUIAutomation`) `IsPassword` check for Chromium/Electron apps, and `OpenProcessToken` / `TokenElevation` UAC elevation detection.
4. **Hydrogen Subagent 4 — CLI/MCP Security & UX Polish (`crates/ac-cli`, `crates/ac-mcp`, `crates/ac-dictpack`):**
   - Fix `AutoCorrect mcp start` to block cleanly until one-shot completion, `--timeout`, or Ctrl-C (BUG-10).
   - Add `--password-stdin` and `WINAUTOCORRECT_EXPORT_PASSWORD` env var to `ac-cli` export/import (SEC-05).
   - Optimize `LazyDictPack::get_or_load_shard()` to avoid holding the LRU `Mutex` across disk I/O + decompression, and optionally benchmark `lz4_flex` as `ACPK1` codec `2`.

### Phase C — Final Integration, Release Build & Windows Hardware Validation (Claude)
- Re-run `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo bench -p ac-core`, and `cargo build --release -p ac-app`.
- Execute Windows 10/11 hardware test matrix: Notepad, Word, Chrome/Edge password fields, VS Code/Windows Terminal default exclusions, elevated admin window UIPI skip, clipboard preservation with images/files, portable folder relocation startup repair, and idle/active RAM profiling (`15–30 MB` idle / `< 50 MB` active).
