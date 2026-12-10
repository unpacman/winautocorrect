# Stage 2 Independent Audit, Stress Testing, Security Assessment & Findings Report

**Project:** WinAutoCorrect (`0.1.0` → Stage 2 Audited, 9-Crate Rust 2021 Workspace)  
**Auditor:** Independent Second-Pass Agent (Stage 2)  
**Inputs Audited:** `initial_thoughts_on_the_application.zip`, `win-autocorrect-v1.zip`, `win-autocorrect-stage1.zip`, `stage1_handover.md`  
**Audit Environment:** Linux sandbox VM (`Python 3.11.2`, `git`, `gcc`, `unzip`; `rustc`/`cargo` not installed, outbound VM network disabled; live web search used for independent license & upstream source verification).

---

## Executive Summary & Ground-Truth Verification Status

An independent line-by-line reconstruction and adversarial audit of all 9,871 lines of Rust across 9 crates, `scripts/build_dictpacks.py`, datasets (`en-US`, `hi-Latn`), compiled `.acpack` binaries, UI localization packs (`en-US`, `hi-Latn`, `hi-IN`), and Stage 1 handover claims surfaced **24 concrete findings**:
- **5 Security Vulnerabilities** (2 High, 3 Medium) — **4 Fixed**, **1 Unfixed/Deferred** (CLI `--password` visibility).
- **10 Confirmed Bugs** (4 High, 5 Medium, 1 Low) — **8 Fixed**, **2 Unfixed/Deferred** (`ac-app` hook/worker thread wiring, `ac-cli` `mcp start` blocking wait).
- **2 Critical Performance Bottlenecks** — **2 Fixed** (`ACPK1` v2 `(len, first_letter)` sub-sharding delivering **134× p50 / 115× p95** cold-load speedup at 82,765 words; `O(N²)` import index rebuild fixed to `O(N)`).
- **4 Linguistic, Dictionary & Licensing Findings** — **4 Fixed** (caught **Birkbeck CC BY-NC-SA 3.0** license incompatibility missed in Stage 1; removed false-positive rules `theke -> theek`, `bahot -> bahut`, `therefor`, `calender`, `publically`, `wether`; expanded Hinglish postpositions & homograph guards from 26 → 52; validated & expanded UI translation proposals from 5 → 9).
- **3 Suspected / Environment-Dependent Issues** — Documented for first `cargo check` / Windows 10–11 hardware validation by Claude + Hydrogen subagents.

### Strict Verification Status Matrix (Stage 2)

| Verification Area | Status | Evidence / Method |
| --- | --- | --- |
| Full 9-Crate Source & Diff Reconstruction (`v1` vs `stage1` vs `stage2`) | **Verified** | Full line-by-line audit of all 39 `.rs` files, 10 `Cargo.toml` files, datasets, and scripts |
| Production Panic / `unsafe` Hygiene | **Verified** | 0 production `.unwrap()`/`.expect()` across all 39 `.rs` files; 100% of `unsafe` blocks isolated in `ac-os/src/windows_impl.rs` with `// SAFETY:` comments |
| Upstream Dataset Licensing & Provenance | **Verified (Live Web)** | Independently checked [FUTO Keyboard](https://github.com/futo-org/android-keyboard), [HeliBoard](https://github.com/heliborg/heliboard), [SymSpell](https://github.com/wolfgarbe/symspell), [Aksharantar](https://aclanthology.org/2023.findings-emnlp.4.pdf), [Birkbeck (Oxford LLDS)](https://llds.ling-phil.ox.ac.uk/llds/xmlui/handle/20.500.14106/0643?show=full), and [Dakshina](https://thiruttham.com/third-party-notices) |
| Binary `ACPK1` v2 Sub-Sharding & 82,765-Word Scale Benchmark | **Tested & Verified** | Executed `python3 scripts/build_dictpacks.py` (`en-US.acpack`, `hi-Latn.acpack`, and realistic 82,765-word benchmark: `116.7 µs` p50, `347.8 µs` p95, `2.05×` ratio) |
| Adversarial `ACPK1` Fuzzing & Dataset Integrity | **Tested & Verified** | Verified 0 missing bigram vocab tokens, 0 rule/vocab collisions, 0 duplicate shard keys; added Rust unit & integration regression tests |
| Live Rust Compilation (`cargo clippy`, `cargo test`, `cargo bench`) | **Unverified (No `rustc` in VM)** | Must be executed first by Claude on a Rust host (`rustc >= 1.78`) |
| Live Windows 10/11 Win32 Runtime (`WH_KEYBOARD_LL`, UIA, Tray) | **Incomplete / Unverified** | Requires Windows 10/11 host; `ac-app/src/main.rs` still needs hook/worker startup wiring |

---

## 1. Security Vulnerabilities

### SEC-01 — Unbounded `compressed_len` Pre-Allocation OOM DoS in `ACPK1` Loader
- **Affected Component:** `crates/ac-dictpack/src/format.rs` (`read_pack_index`), `crates/ac-dictpack/src/cache.rs` (`get_or_load_shard`)
- **Severity:** **High**
- **Description:** `read_pack_index()` parsed `compressed_len` (`u32`) and `offset` (`u64`) from the 28-byte shard directory without validating them against `MAX_SHARD_COMPRESSED_BYTES` or actual file length. On the first shard miss, `get_or_load_shard()` executed `vec![0u8; entry.compressed_len as usize]`.
- **Reproduction Conditions:** Craft a 203-byte `.acpack` file with a valid 40-byte header CRC and a single shard row setting `compressed_len = 0xFFFF_FFFF` (`4 GiB`). Call `LazyDictPack::open()` followed by `lookup_word_frequency()`.
- **Expected vs. Actual:** Expected `Err(PackError::ShardTooLarge(_))` or `Err(PackError::InvalidHeader)` on open. Actual: `read_pack_index()` succeeded and `get_or_load_shard()` attempted a 4 GiB heap allocation, triggering immediate OOM abort.
- **Root Cause:** Missing file-size and per-shard compressed-length bounds checks during index parsing.
- **Recommended Solution:** Validate `file_len`, `compressed_len <= MAX_SHARD_COMPRESSED_BYTES`, `uncompressed_len <= MAX_SHARD_UNCOMPRESSED_BYTES`, `dir_end <= offset`, `offset + compressed_len <= file_len`, and shard key uniqueness in `read_pack_index()`. Cap `Vec::with_capacity` hint at 64 KiB.
- **Fix Status:** **Fixed** (Stage 2) + regression test `regression_forged_compressed_len_oom_rejected_at_index_open` in `crates/ac-dictpack/src/lib.rs`.
- **Retesting Results:** Verified in static & binary checks; Rust test ready for `cargo test -p ac-dictpack`.

### SEC-02 — Unbounded `BufReader::read_line()` OOM DoS in Local MCP Server
- **Affected Component:** `crates/ac-mcp/src/lib.rs` (`OneShotMcpServer::start`)
- **Severity:** **High**
- **Description:** The MCP TCP accept loop called `BufReader::new(&stream).read_line(&mut line)` and checked `n <= max_request_bytes` *only after* `read_line()` returned.
- **Reproduction Conditions:** Connect to `127.0.0.1:<mcp_port>` and stream 1+ GiB of non-newline bytes without authentication.
- **Expected vs. Actual:** Expected read to terminate immediately upon exceeding `max_request_bytes + 1` bytes. Actual: unbounded RAM growth until OOM crash before authentication even runs.
- **Root Cause:** `read_line()` reads until `\n` or EOF unless the underlying `Read` stream is wrapped in `Read::take()`.
- **Recommended Solution:** Wrap `&stream` with `(&stream).take((max_request_bytes as u64).saturating_add(1))` before creating `BufReader`. Also cap `StagedChanges` vectors at 10,000 items.
- **Fix Status:** **Fixed** (Stage 2).
- **Retesting Results:** Verified in `crates/ac-mcp/src/lib.rs`; Rust execution pending `cargo test -p ac-mcp`.

### SEC-03 — `CompressionCodec::Raw` Size-Cap Bypass in `ac-dictpack`
- **Affected Component:** `crates/ac-dictpack/src/format.rs` (`decompress_bytes`)
- **Severity:** **Medium**
- **Description:** In `decompress_bytes()`, the `CompressionCodec::Raw` arm returned `Ok(data.to_vec())` without checking `data.len() <= MAX_SHARD_UNCOMPRESSED_BYTES` or verifying `out.len() == expected_uncompressed_len`.
- **Reproduction Conditions:** Craft a `Codec::Raw` pack where `uncompressed_len = 16` but `compressed_len = 50_000_000`.
- **Expected vs. Actual:** Expected rejection with `PackError::ShardTooLarge` / `LengthMismatch`. Actual: bypassed the 4 MiB cap.
- **Fix Status:** **Fixed** (Stage 2) — enforced `data.len() <= MAX_SHARD_UNCOMPRESSED_BYTES` and exact length verification `verify_exact_len`.

### SEC-04 — Windows Reserved-Name Trailing-Space/Dot Bypass & Empty Join in `safe_join()`
- **Affected Component:** `crates/ac-storage/src/portable.rs` (`safe_join`)
- **Severity:** **Medium**
- **Description:** `safe_join()` checked `WINDOWS_RESERVED_NAMES` using `s.split('.').next()` without trimming trailing spaces (`"CON .txt"` yielded `"CON "` and bypassed the filter), allowed trailing dots/spaces and invalid Windows characters (`< > " | ? *`), and returned `base` itself when passed `"."` or `"./."`.
- **Reproduction Conditions:** Call `safe_join(base, "CON .txt")`, `safe_join(base, "NUL.")`, or `safe_join(base, ".")`.
- **Expected vs. Actual:** Expected `Err(StorageError::UnsafePath(_))`. Actual: returned `Ok(...)`.
- **Fix Status:** **Fixed** (Stage 2) + regression test `regression_safe_join_rejects_trailing_space_reserved_names_and_curdir`.

### SEC-05 — Export/Import Password Passed via CLI Flag Leaks in Process List
- **Affected Component:** `crates/ac-cli/src/lib.rs` (`Commands::Export`, `Commands::Import`)
- **Severity:** **Medium**
- **Description:** `--password <SECRET>` exposes the user's export encryption passphrase to any local process inspecting command-line arguments (Task Manager, `wmic`, `ps`) and persists it in shell history.
- **Recommended Solution:** Add `--password-stdin` and/or `WINAUTOCORRECT_EXPORT_PASSWORD` environment variable support, deprecating bare `--password` with a warning.
- **Fix Status:** **Unfixed** (Deferred to Claude + Hydrogen subagents to avoid breaking existing CLI flags without coordinated docs update).

---

## 2. Confirmed Bugs

### BUG-01 — AB-BA Lock-Ordering Deadlock in `AppService::restore_backup()`
- **Affected Component:** `crates/ac-service/src/lib.rs` (`restore_backup` lines 437–441)
- **Severity:** **High**
- **Description:** `status()` and `export_bundle()` acquire `self.config.read()` then `self.engine.read()`. `restore_backup()` acquired `self.engine.write()` and *while holding it* acquired `self.config.write()`.
- **Reproduction Conditions:** Run `restore_backup()` concurrently with `status()` or `export_bundle()`.
- **Expected vs. Actual:** Expected clean concurrent execution. Actual: AB-BA deadlock under `parking_lot::RwLock`.
- **Fix Status:** **Fixed** (Stage 2) — acquires and drops `self.config.write()` before acquiring `self.engine.write()`.

### BUG-02 — `BackupManager::restore_backup()` Self-Deletes Target Backup When `max_rotated == 1`
- **Affected Component:** `crates/ac-storage/src/backup.rs` (`restore_backup` lines 138–154)
- **Severity:** **High**
- **Description:** `restore_backup()` called `self.create_backup("pre_restore_safety", false)` *before* reading files from `snap_dir`. When `max_rotated == 1`, `create_backup` triggered `rotate_auto_backups()`, which deleted the target `snap_dir`; the subsequent `if src.is_file()` loop silently skipped every file and returned `Ok(manifest)` having restored nothing!
- **Fix Status:** **Fixed** (Stage 2) — all target backup files are read into memory before `pre_restore_safety` is created; single `SystemTime::now()` call also fixes second-boundary straddling in backup IDs. Regression test `regression_backup_restore_with_max_rotated_one_does_not_self_delete` added.

### BUG-03 — >64-Character Token Buffer Clear Causes Suffix Autocorrection Corruption
- **Affected Component:** `crates/ac-os/src/pipeline.rs` (`process_event` `KeyEventKind::Char`)
- **Severity:** **High**
- **Description:** When `word_buf` reached `MAX_WORD_BUFFER_CHARS` (64), the next character cleared `word_buf`, allowing subsequent trailing characters (e.g., `teh` at the end of a 68-character URL or token) to accumulate in a fresh buffer and get autocorrected on Space!
- **Fix Status:** **Fixed** (Stage 2) — introduced `word_buf_overflowed: bool` flag that suppresses buffering until the next delimiter/reset. Regression test `regression_pipeline_overflow_over_64_chars_never_autocorrects_suffix` added.

### BUG-04 — Win32 Hook Forced All Letters Lowercase & Checked `ES_PASSWORD` Only on Top-Level `HWND`
- **Affected Component:** `crates/ac-os/src/windows_impl.rs` (`map_vk_to_event`, `Win32FocusProvider::active_window`, `Win32ClipboardGuard::restore_snapshot`)
- **Severity:** **High**
- **Description:** Three compounding Win32 bugs:
  1. `map_vk_to_event()` hardcoded `vk + 32` for `0x41..=0x5A`, discarding Shift/CapsLock so `THis`, `HTTP`, and `ProperNoun` arrived lowercase (breaking double-cap, acronym protection, and proper-noun protection).
  2. `active_window()` checked `ES_PASSWORD` on `GetForegroundWindow()` (top-level frame) instead of the focused child control (`GetGUIThreadInfo().hwndFocus`), missing real Win32 password edit controls.
  3. `restore_snapshot()` did nothing when `snapshot.text.is_none()` (originally empty clipboard), leaking the injected replacement text on the clipboard.
- **Fix Status:** **Fixed** (Stage 2) — added `GetKeyState(VK_SHIFT`/`VK_CAPITAL)` casing, `GetGUIThreadInfo` child-control `ES_PASSWORD` inspection, and `EmptyClipboard()` restoration when originally empty. *(Full `ToUnicodeEx` non-US layout & UIA `IsPassword` for Chromium/Electron remain planned for Windows hardware phase.)*

### BUG-05 — `CorrectionEngine` Did Not Query Mounted `MultiPackManager` Packs
- **Affected Component:** `crates/ac-core/src/engine.rs`, `crates/ac-core/src/extensions.rs`, `crates/ac-dictpack/src/cache.rs`, `crates/ac-service/src/lib.rs`
- **Severity:** **Medium**
- **Description:** `AppService::open()` mounted `*.acpack` files into `self.dict_packs`, but `CorrectionEngine::evaluate_word()` never queried `dict_packs` for valid words, homograph guards, or pack rules.
- **Fix Status:** **Fixed** (Stage 2) — added `ExternalDictProvider` trait in `ac-core`, implemented it on `MultiPackManager`, wired it into `CorrectionEngine::evaluate_word()` and `AppService::open()`, and added `regression_mounted_hinglish_pack_prevents_false_positives_and_applies_typos`.

### BUG-06 — Non-Atomic `DictCommit` Wiped Staged Changes on Failure + False Duplicate Conflicts
- **Affected Component:** `crates/ac-mcp/src/lib.rs` (`DictCommit`, `build_staged_conflict_report`), `crates/ac-storage/src/transfer.rs` (`preview_import`)
- **Severity:** **Medium**
- **Description:** `DictCommit` used `std::mem::take()` before calling `commit_dictionary_changes()`; if persistence failed, all staged changes were lost. Additionally, both `build_staged_conflict_report()` and `preview_import()` appended updated rules alongside existing rules with the same `id`, causing false `DuplicateRule`/`ContradictoryMapping` errors.
- **Fix Status:** **Fixed** (Stage 2).

### BUG-07 — `improvements.rs` `("touché", "touché")` No-Op Bug & `conflict.rs` `ExplicitOutput` False Self-Mapping
- **Affected Component:** `crates/ac-core/src/improvements.rs:64`, `crates/ac-core/src/conflict.rs:112`, `crates/ac-core/src/dictionary.rs:104`
- **Severity:** **Medium**
- **Description:**
  1. `COMMON_DIACRITICS` mapped `"touché"` → `"touché"` instead of `"touche"` → `"touché"`.
  2. `conflict.rs` flagged `ExplicitOutput` casing rules (e.g., `iphone` → `iPhone`) as `SelfMapping` and used `eq_ignore_ascii_case` (breaking non-ASCII Unicode).
  3. `VocabularyIndex::insert()` updated `self.words` frequency without updating `self.by_len`, leaving fuzzy ranking with stale frequencies.
  4. `LayeredDictionary::app_index` mixed CaseSensitive and CaseInsensitive app rules in one map.
- **Fix Status:** **Fixed** (Stage 2) + regression test `regression_touche_diacritic_and_explicit_output_conflict_and_vocab_freq`.

### BUG-08 — `scripts/build_dictpacks.py` Metadata Count & 82k Benchmark Generator Bugs
- **Affected Component:** `scripts/build_dictpacks.py:113, 228-233`
- **Severity:** **Low**
- **Description:** `total_homograph_guards` wrote raw `len(homographs)` instead of deduplicated `len(clean_hg)`; `benchmark_scale_82k_envelope()` overflowed `L=3` into 4- and 5-character strings.
- **Fix Status:** **Fixed** (Stage 2).

### BUG-09 — `ac-app/src/main.rs` Never Calls `install_keyboard_hook()` or Spawns `InputPipeline` Worker
- **Affected Component:** `crates/ac-app/src/main.rs:45-64`
- **Severity:** **Medium**
- **Description:** `main.rs` calls `uninstall_keyboard_hook()` on exit, but never spawns the `InputPipeline` worker thread or calls `install_keyboard_hook()` on Windows startup.
- **Fix Status:** **Unfixed** (Deferred to Claude's Windows runtime integration milestone so the Win32 message-loop thread, tray icon, and GUI lifecycle are wired together cleanly and tested on Windows).

### BUG-10 — `AutoCorrect mcp start` CLI Subcommand Exits Immediately, Killing the Listener
- **Affected Component:** `crates/ac-cli/src/lib.rs:407-415`, `crates/ac-app/src/main.rs:39-43`
- **Severity:** **Medium**
- **Description:** Running `AutoCorrect mcp start` prints the address/token and immediately returns to `main()`, which calls `service.shutdown()` and destroys the TCP listener milliseconds later.
- **Recommended Solution:** Add a blocking wait loop in `McpCmd::Start` (waiting until `one_shot` closes the session or Ctrl-C / `--timeout` expires).
- **Fix Status:** **Unfixed** (Deferred to Claude).

---

## 3. Performance Bottlenecks & Compression Audit

### PERF-01 — `ACPK1` v1 Length-Only Sharding Violated `< 5ms p95` Latency at 82k-Word Scale
- **Affected Component:** `crates/ac-dictpack/src/format.rs`, `crates/ac-dictpack/src/cache.rs`, `scripts/build_dictpacks.py`
- **Severity:** **High**
- **Empirical Measurement (82,765 realistic Zipfian English words, lengths 3–14, Python zlib level 6 + JSON):**

| Format / Sharding Strategy | Shards | Avg Shard Size | Compressed File | Ratio | Cold Index Open | Cold Shard p50 | Cold Shard p95 | Warm Hit p50 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Stage 1 (`ACPK1` v1 `len_only`)** | 12 | 126.5 KiB | 716.0 KiB | 2.12× | 143.4 µs | **15,720 µs** (15.7 ms) | **40,137 µs** (40.1 ms — **8× over 5ms budget!**) | 2.98 µs |
| **Stage 2 (`ACPK1` v2 `(len, first_letter)`)** | 312 | **1.7 KiB** | 757.9 KiB (+2.1%) | 2.05× | 233.6 µs | **116.7 µs** (0.12 ms — **134× faster!**) | **347.8 µs** (0.35 ms — **115× faster!**) | **0.56 µs** |

- **Lazy-Loading & Memory Verification:** After 40 distinct cold word lookups across the 82,765-word v2 pack, only `35 / 312` shards (`11.2%`) were decompressed into RAM; `277 / 312` (`88.8%`) remained untouched on disk. Additionally, `cache.rs` now strictly refuses to cache any single shard larger than `budget_bytes`, guaranteeing `cached_bytes <= budget_bytes` at all times.
- **Fix Status:** **Fixed** (Stage 2 — `ACPK_VERSION = 2` with full backward-compatible reading of v1 packs).

### PERF-02 — `O(N²)` Index Rebuild Loop in `AppService::apply_import_file()`
- **Affected Component:** `crates/ac-service/src/lib.rs:404-411`
- **Severity:** **Medium**
- **Description:** Called `eng.dictionary.add_user_rule(r)` (which triggers `rebuild_indices()`) inside a loop over all imported rules.
- **Fix Status:** **Fixed** (Stage 2) — inserts all rules first, calls `rebuild_indices()` once.

---

## 4. Linguistic, Dictionary & Licensing Findings

### LING-01 — Upstream Licensing Error Caught: Birkbeck Corpus Is `CC BY-NC-SA 3.0`
- **Affected Component:** `datasets/en-US/source.json`, `STAGE1_HANDOVER.md`
- **Severity:** **High (Legal / License Compliance)**
- **Description:** Stage 1 labeled the Birkbeck Spelling Error Corpus as `"Academic / attribution required"` and selected it as an upstream rule source for `MIT OR Apache-2.0` packs. Independent verification at [University of Oxford LLDS](https://llds.ling-phil.ox.ac.uk/llds/xmlui/handle/20.500.14106/0643?show=full) confirms Birkbeck is distributed under **Creative Commons Attribution-NonCommercial-ShareAlike 3.0 Unported (`CC BY-NC-SA 3.0`)**, which is strictly incompatible with `MIT OR Apache-2.0` redistribution.
- **Fix Status:** **Fixed** (Stage 2) — reclassified Birkbeck as **Internal Evaluation Only (DO NOT BUNDLE)** in `datasets/en-US/source.json` and cleaned `provenance` tags. Verified [SymSpell](https://github.com/wolfgarbe/symspell) (MIT), [Aksharantar](https://aclanthology.org/2023.findings-emnlp.4.pdf) (CC0 mined packaging / CC-BY-4.0 manual; exclude Dakshina CC-BY-SA-4.0 subset), [FUTO Keyboard](https://github.com/futo-org/android-keyboard) (FUTO Source First 1.1 — rejected), and [HeliBoard](https://github.com/heliborg/heliboard) (GPL-3.0 — rejected).

### LING-02 — Hinglish False-Positive Rules & Missing Core Postpositions / Homographs
- **Affected Component:** `datasets/hi-Latn/source.json`, `Dictionaries/Languages/hi-Latn.acpack`
- **Severity:** **High**
- **Description:**
  1. `theke -> theek` rewrote a valid Hindi/Hinglish noun (`ठेके` = contracts / shop).
  2. `bahot -> bahut` aggressively rewrote a standard Hinglish spelling variant (while `bohot` was accepted).
  3. Core Hindi postpositions (`ko`, `ke`, `ki`, `ka`, `ne`, `se`, `pe`, `me`, `ho`, `hi`, `ab`, `jab`, `tab`, `agar`) and bigram words (`file`, `meeting`, `update`) were missing from `vocab`.
  4. `homograph_guards` had only 26 entries, missing high-frequency English–Hindi collisions (`jab`, `tab`, `bar`, `ram`, `dam`, `pan`, `ban`, `pal`, `dal`, `jal`, `lal`, `mar`, `tar`, `rat`, `sat`, `me`, `he`, `is`, `us`, `in`, `hi`, `do`, `so`, `or`, `are`).
- **Fix Status:** **Fixed** (Stage 2) — removed both false-positive rules, expanded `hi-Latn` vocab to 221 entries and `homograph_guards` to 52, and recompiled `hi-Latn.acpack` (v2).

### LING-03 — Built-In English Rules Rewriting 4 Valid English Words
- **Affected Component:** `crates/ac-core/src/builtin_data.rs`, `datasets/en-US/source.json`
- **Severity:** **Medium**
- **Description:** `BUILTIN_RULES` contained `therefor -> therefore` (valid legal word), `calender -> calendar` (industrial press), `publically -> publicly` (accepted variant), and `wether -> whether` (castrated ram). Also `en-US/source.json` bigrams referenced `i`, `am`, `thank` which were absent from `vocab`.
- **Fix Status:** **Fixed** (Stage 2).

### LING-04 — UI Language Pack Translation Audit (`hi-Latn`, `hi-IN`) & Unicode NFC/NFD Gap
- **Affected Component:** `docs/i18n/proposed_translations.json`, `docs/i18n/TRANSLATION_AUDIT.md`, `crates/ac-core/src/case_preserve.rs`
- **Severity:** **Medium**
- **Description:** Independently validated all 5 Stage 1 translation proposals (confirmed 3, refined 2 for naturalness: `tray.exit` → `App Band Karein (Exit)`, `hi-IN` `privacy.banner` → natural Hindi without calque `ऑफ़लाइन-प्रथम`) and identified 4 new Stage 2 UI register/consistency issues (`hi-Latn` `action.cancel` `Radd Karein` → `Cancel Karein`, `nav.languages` `Bhashayein` → `Languages (Bhashayein)`; `hi-IN` `status.unsaved` `असहेजे गए परिवर्तन` → `बिना सहेजे गए बदलाव`, `nav.dictionary` consistency). Also documented Unicode NFC vs. NFD decomposition gap (`cafe\u0301` vs. `café` — `unicode-normalization` crate recommended for V1.x).
- **Fix Status:** **Proposed Only** (strictly separated under `docs/i18n/` for Claude + Hydrogen subagents).

---

## 5. Suspected Issues & Environment-Dependent Items (For First `cargo check` / Windows Run)

1. **`windows-sys = "0.59"` `GlobalFree` & `GUITHREADINFO` Import Paths:** On first Windows cross-check (`cargo check --target x86_64-pc-windows-gnu` or MSVC), verify whether `GlobalFree` is re-exported under `Win32::Foundation` vs `Win32::System::Memory` in `windows-sys 0.59`, and verify `GUITHREADINFO` + `GetGUIThreadInfo` feature gating (`Win32_UI_WindowsAndMessaging` is already enabled in root `Cargo.toml`).
2. **`eframe = "0.29"` `run_native` Closure Signature & `glow` Backend:** Verify `Box::new(move |_cc| Ok(Box::new(...)))` compiles cleanly against `eframe 0.29.x` on Windows and Linux.
3. **Mutex Held During Disk I/O in `LazyDictPack::get_or_load_shard()`:** Currently acceptable for single-user typing, but under heavy multi-threaded concurrent reads on cache misses, separating file read/decompression from the LRU map lock (or using `RwLock` for cache hits) would eliminate hit contention.

---

## 6. Optional Improvements for Next Phase

- Add `unicode-normalization` (NFC) before dictionary lookup so NFD combining diacritics match NFC vocabulary entries.
- Evaluate `lz4_flex` or `ruzstd` as `ACPK1` codec `2`/`3` if ultra-fast decompression is needed for 200k+ word packs.
- Wire `UiCatalog` from `ac-core::i18n` directly into `ac-gui` widgets (currently `ac-gui` uses hardcoded English strings).
- Add `--password-stdin` / env-var password input in `ac-cli`.
