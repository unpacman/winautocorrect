# Stage 1 Handover Package — WinAutoCorrect (Rust)

**From:** First Development Agent (Gemini Neon)  
**To:** Second Neon Agent (Independent Auditor, Tester, Security Assessor & Improver) → Claude Sonnet 4.6 + Gemini Hydrogen Subagents  
**Repository Version:** `0.1.0` (Stage 1 Complete — 9-Crate Rust 2021 Workspace)

---

## 1. Original Implementation Summary (Baseline Before Stage 1 Continuation)

Prior to this continuation stage, the foundational 8-crate Rust 2021 workspace was designed, implemented, and statically hardened against the authoritative specification in `docs/specs/` (`prompt-given-to-chatgpt.txt`, `chatgpt's-response.txt`, and `autocorrect_opus_master_prompt.md`):
- **`ac-core`:** Platform-agnostic correction engine (`CorrectionEngine`), layered dictionary precedence (User Exceptions → App Rules → User Rules → User Accepted Words → Built-In Rules → Optional Language Improvements → Built-In Vocab → Fuzzy Match), protected token classifier (URLs, emails, paths, numbers, code identifiers, acronyms, mid-sentence proper nouns), case & typographic apostrophe preservation, conflict/cycle detector, Damerau-Levenshtein + QWERTY adjacency fuzzy ranker with 3-tier confidence and ambiguity margin, Correction Laboratory analyzer (`analyze_text`), and V1.x extension seams (`extensions.rs`).
- **`ac-storage`:** Portable-first directory layout (`PortablePaths`), path-traversal & Windows reserved-name guard (`safe_join`), crash-safe atomic write-then-rename (`atomic_write`), versioned `AppConfig` validator, rotated backups (`BackupManager`), Argon2id + ChaCha20-Poly1305 AEAD encrypted exports (`crypto.rs`), validated import preview/apply (`transfer.rs`), and opt-in privacy-preserving diagnostics (`DiagnosticsLog`).
- **`ac-os`:** OS-isolated trait boundaries (`WindowFocusProvider`, `TextInjector`, `ClipboardGuard`, `StartupRegistrar`), application compatibility profiles with non-overridable password-field/password-manager locks (`CompatManager`), bounded non-blocking hook queue (`crossbeam-channel`), stale-input & focus-switch rejection (`ReplacementCoordinator`), loop-free immediate Backspace undo with `MAX_UNDO_WINDOW_MS` expiration (`InputPipeline`), `#[cfg(windows)]` Win32 implementation (`windows_impl.rs` with 100% `// SAFETY:` coverage and `GlobalFree` leak protection), and cross-platform mock simulator (`mock.rs`).
- **`ac-mcp`:** Disabled-by-default one-shot local-only (`127.0.0.1`) MCP server strictly scoped to dictionary CRUD, conflict checking, preview, and transactional commit with per-session 256-bit bearer token.
- **`ac-service`, `ac-cli`, `ac-gui`, `ac-app`:** Shared `AppService` layer, full-parity CLI with `--json` and semantic exit codes, `eframe`/`egui` GUI with staged transactional settings (`StagedSettingsModel`) and Correction Laboratory, and single portable executable (`AutoCorrect.exe`).

---

## 2. Subsequent Modifications Made in Stage 1 Continuation

All existing working code and design invariants were preserved. Additions made in this stage:
1. **New Crate `crates/ac-dictpack`:** Implemented the `ACPK1` block-sharded compressed dictionary binary format (`format.rs`) and lazy on-demand shard loader with strict byte-bounded LRU cache and independent multi-pack lifecycle (`cache.rs`, `LazyDictPack`, `MultiPackManager`).
2. **Workspace & Service Integration:** Added `ac-dictpack`, `flate2` (pure-Rust `rust_backend` / `miniz_oxide`), and `crc32fast` to root `Cargo.toml`; wired `MultiPackManager` into `ac-service` with automatic lazy mounting of `Dictionaries/Languages/*.acpack`, `mount_language_pack()`, `unload_language_pack()`, `pack_cache_stats()`, `evict_pack_caches()`, and clean cache eviction on `shutdown()`.
3. **English & Hinglish Structured Datasets & Compiled `.acpack` Binaries:** Created provenance-documented datasets (`datasets/en-US/source.json`, `datasets/hi-Latn/source.json`), reproducible compiler + empirical benchmark script (`scripts/build_dictpacks.py`), and compiled binary packs (`Dictionaries/Languages/en-US.acpack`, `Dictionaries/Languages/hi-Latn.acpack`).
4. **Multilingual UI Catalog & Translation Audit:** Added `crates/ac-core/src/i18n.rs` (`UiLanguagePack`, `UiCatalog` with `en-US` fallback and `missing_keys()`), implemented starter UI packs under `Dictionaries/Languages/ui/{en-US,hi-Latn,hi-IN}.json`, and placed strictly separated proposed target-language corrections in `docs/i18n/proposed_translations.json` and `docs/i18n/TRANSLATION_AUDIT.md`.
5. **Specification Archival:** Copied original prompts and specification documents into `docs/specs/` for complete self-contained handover.

---

## 3. Key Architectural Decisions

- **Pure-Rust `ACPK1` Block-Sharded Format over Monolithic Gzip/JSON:** A monolithic `.gz` wordlist forces full decompression into RAM (~15–40 MB for large vocabularies) on startup. Partitioning vocabulary by character length (`VocabByLen`) and explicit rules by lowercase ASCII prefix (`RulesByPrefix`) lets the engine seek directly to 1–3 shards (~10–25% of the pack) while keeping unused shards compressed on disk.
- **`flate2` (`miniz_oxide` pure-Rust backend) + Pluggable Codec Header:** Chosen over `zstd-sys` (which adds C build complexity) for V1 portability and zero-C-dependency cross-compilation, while reserving codec IDs (`2 = LZ4`, `3 = Zstd`) in the 40-byte `ACPK1` header so Sonnet 4.6 can benchmark `lz4_flex` or `ruzstd` without breaking binary compatibility.
- **Cross-Lingual Homograph Guard Shard (`ShardKind::HomographGuards`):** Critical for Hinglish + English mixed typing. Latin-script words valid in both languages (`bus`, `main`, `hum`, `log`, `par`, `mat`, `man`, `din`, `bad`, `chat`, `sona`, `kam`, `bat`, `sun`, `kal`, `hai`, `kya`, `nahi`, `bhai`, `yaar`) are explicitly guarded so English fuzzy correction never corrupts Hindi words and vice versa.
- **Strict Separation of Implemented vs. Proposed Translations:** Runtime UI packs live under `Dictionaries/Languages/ui/`; audited proposals live strictly under `docs/i18n/proposed_translations.json`.

---

## 4. Research Conducted: FUTO Keyboard vs. Public Alternatives

| Candidate Source | Format & Architecture | License | Assessment & Verdict |
| --- | --- | --- | --- |
| **FUTO Keyboard** ([futo-org/android-keyboard](https://github.com/gezimos/futo-keyboard-eink), [GUIDE.md](https://github.com/danmaxis/futo-portuguese/blob/main/GUIDE.md)) | AOSP-style dictionary + bigram engine (`<lang>_wordlist.combined.gz`) merged with a ~36M-parameter Llama transformer (`llama.cpp`, ~49 MB `.gguf`, English-only by default). | **FUTO Source First License 1.1** (source-available, *non-FOSS*, restricts commercial redistribution; original AOSP parts Apache-2.0). | **Rejected** for direct code/model reuse: non-FOSS license conflicts with `MIT OR Apache-2.0`, and a ~49 MB transformer violates WinAutoCorrect's 15–30 MB idle / <50 MB active RAM budget. |
| **HeliBoard** ([HeliBorg/HeliBoard](https://github.com/heliborg/heliboard), [Issue #95](https://github.com/HeliBorg/HeliBoard/issues/95)) | Fork of OpenBoard/AOSP LatinIME; uses binary AOSP `.dict` files. Community issue #95 notes no native Hinglish dictionary ships by default. | **GPLv3** (strong copyleft) + Apache-2.0 AOSP base. | **Rejected** for code/asset bundling due to GPLv3 copyleft incompatibility with `MIT OR Apache-2.0`. |
| **FlorisBoard** ([florisboard/florisboard](https://github.com/florisboard/florisboard), [dictionary-tools](https://github.com/florisboard/dictionary-tools)) | Open-source Android keyboard; `dictionary-tools` repository is deprecated. | **Apache-2.0**. | Useful structural reference, but deprecated dictionary tooling makes primary linguistic corpora superior. |
| **SCOWL + SymSpell `frequency_dictionary_en_82_765.txt`** ([wolfgarbe/SymSpell](https://github.com/wolfgarbe/SymSpell)) | 82,765 frequency-ranked genuine English words (Google Books Ngrams filtered through SCOWL to remove web noise). | **MIT License** (SymSpell) / Permissive SCOWL license. | **Selected** as primary English vocabulary & frequency backbone for upstream expansion. |
| **Birkbeck Spelling Error Corpus** ([arXiv:2305.01082](https://arxiv.org/html/2305.01082)) | 36,133 real native-speaker misspellings of 6,136 English words (Oxford Text Archive). | Academic / attribution required. | **Selected** as reference pattern source for English typographical & phonetic error rules. |
| **AI4Bharat Aksharantar** ([huggingface.co/datasets/ai4bharat/Aksharantar](https://huggingface.co/datasets/ai4bharat/Aksharantar)) | Massive romanized Indic transliteration lexicon covering 22 Indian languages including Hindi spelling variants. | **CC0** (mined portion) / **CC-BY-4.0** (manually collected portion); note Dakshina-derived subset is CC-BY-SA-4.0. | **Selected** as primary Hinglish romanization & variant backbone (using CC0/CC-BY-4.0 splits). |
| **AI4Bharat IndicCorp v2** ([AI4Bharat/IndicBERT](https://github.com/AI4Bharat/IndicBERT/tree/main#indiccorp-v2)) | Large-scale Indic text corpus for frequency ranking. | **CC0**. | **Selected** as frequency ranking backbone for Hinglish vocabulary. |
| **Google Research Dakshina** ([google-research-datasets/dakshina](https://github.com/google-research-datasets/dakshina)) | Human-attested romanization lexicons + 10k romanized full sentences for Hindi (12 South Asian languages). | **CC-BY-SA-4.0** (Share-Alike). | **Conditional / Separate Optional Pack Only** — high quality for evaluation and optional external packs, but Share-Alike must remain isolated from the `MIT OR Apache-2.0` core binary. |

---

## 5. Selected Datasets & Resources (Provenance, Quality & Licensing)

Because the sandbox VM has outbound internet disabled, **starter seed datasets** (`datasets/en-US/source.json` and `datasets/hi-Latn/source.json`) were authored cleanly under `MIT OR Apache-2.0` with the exact schema, normalization pipeline, and upstream ingestion targets documented for Claude + Hydrogen subagents to ingest the full multi-hundred-thousand-word upstream corpora on a networked host:
- **`datasets/en-US/source.json` → `Dictionaries/Languages/en-US.acpack`:** 192 curated English words (standard vocab, contractions, abbreviations, slang), 16 conflict-free explicit typo rules, 8 bigrams, 10 homograph/ambiguity guards. Target upstream expansion: SCOWL + SymSpell 82,765-word list (MIT) + Birkbeck error patterns.
- **`datasets/hi-Latn/source.json` → `Dictionaries/Languages/hi-Latn.acpack`:** 196 curated Hinglish words & spelling variants (`nahi`/`nahin`/`nhi`, `achha`/`accha`/`acha`, `theek`/`thik`/`thk`, `bahut`/`bohot`/`bht`, `kyunki`/`kyuki`, `zyada`/`jyada`, regional/conversational forms), 14 unambiguous Hinglish typo rules, 12 English–Hindi code-switching bigrams (`meeting hai`, `file bhejo`, `update karo`), and 26 English–Hindi homograph guards. Target upstream expansion: AI4Bharat Aksharantar (CC0/CC-BY-4.0) + IndicCorp v2 (CC0).

---

## 6. Dictionary Structure & Implementation

- **Source Schema (`datasets/<lang>/source.json`):** `metadata`, `vocab` (`[word, freq]`), `rules` (`CorrectionRule` objects), `bigrams` (`[w1, w2, freq]`), `homograph_guards` (`[word]`).
- **Build & Validation Pipeline (`scripts/build_dictpacks.py`):** Normalizes lowercase, deduplicates vocab keeping max frequency, rejects duplicate/conflicting/self-mapping rules and rules whose source collides with a valid vocabulary word, partitions into shards, computes per-shard CRC32, compresses with zlib level 6, and writes binary `ACPK1` files to `Dictionaries/Languages/<lang>.acpack`.
- **Runtime Integration (`crates/ac-service/src/lib.rs`):** `AppService::open()` scans `Dictionaries/Languages/*.acpack` and lazily mounts each pack into `MultiPackManager` (reading only the 40-byte header + metadata + shard directory; zero vocabulary shards are decompressed until queried).

---

## 7. Compression, Indexing & Loading Mechanisms + Empirical Benchmarks

### Binary Format (`ACPK1`, `crates/ac-dictpack/src/format.rs`)
- **40-byte Header:** Magic `ACPK1\0\0\0`, version `1`, codec (`0=Raw`, `1=Zlib`), 16-byte UTF-8 language code, metadata byte length, shard count, and CRC32 over bytes `[0..36]`.
- **28-byte Shard Directory Rows:** `(kind, bucket, offset, compressed_len, uncompressed_len, entry_count, crc32)`.
- **Byte-Bounded LRU Cache (`crates/ac-dictpack/src/cache.rs`):** Default budget `4 MiB` per pack (`DEFAULT_CACHE_BUDGET_BYTES`), O(1) hit lookup, deterministic oldest-first eviction when `cached_bytes + incoming > budget_bytes`, plus explicit `evict_all()` and `unload(lang)`.

### Empirical Benchmark Results (Executed via `python3 scripts/build_dictpacks.py`)

| Pack / Benchmark | Words / Rules | Shards | Uncompressed | Compressed File | Ratio | Cold Index Open | Cold Shard Decompress | Warm Cache Lookup | Shards Loaded |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `en-US.acpack` (starter seed) | 192 / 16 | 26 | 7,218 B | 5,058 B | 1.43x | 83.4 µs | 14.9 µs | 0.70 µs | 3 / 26 (11.5%) |
| `hi-Latn.acpack` (starter seed) | 196 / 14 | 17 | 7,295 B | 3,706 B | 1.97x | 64.1 µs | 27.6 µs | 0.33 µs | 2 / 17 (11.8%) |
| `scale82k.acpack` (82,764-word container stress test, temp) | 82,764 / 0 | 12 | 1,632,738 B (1.56 MiB) | 411,414 B (401.8 KiB) | **3.97x** | **143.4 µs** | 6,338.5 µs *(Python JSON+zlib)* | **2.98 µs** | **3 / 12 (25.0%)** |

*Optimization Note for Second Agent / Sonnet:* At 82k-word scale, a single length bucket holds ~6,900 words (~135 KiB uncompressed), causing a 6.3 ms cold shard load in Python. Sub-sharding vocabulary by `(length_bucket, first_letter)` (e.g., ~260 words / ~5 KiB per shard) will push cold shard decompression below **<300 µs** even in Rust!

---

## 8. Language Packs & Proposed Translations

- **Implemented Runtime UI Packs:** `Dictionaries/Languages/ui/en-US.json` (21 keys), `hi-Latn.json` (21 keys), `hi-IN.json` (20 keys — `privacy.banner` intentionally falls back to `en-US` to exercise `UiCatalog::missing_keys()`).
- **Proposed Target-Language Corrections (Strictly Separated):** `docs/i18n/proposed_translations.json` and `docs/i18n/TRANSLATION_AUDIT.md` contain 5 concrete audited proposals across `hi-Latn` and `hi-IN` (resolving `tray.disable` vs. `tray.exit` ambiguity in Hinglish, adding missing `privacy.banner` in Hindi, and replacing overly medical/formal Hindi terms `निदान` and `पूर्ववत करें`).

---

## 9. Build, Run & Test Instructions + Strict Status Discipline

### Exact Commands on a Rust Host (`rustc >= 1.78`)
```bash
# 1. Regenerate binary .acpack language packs and run empirical container benchmark
python3 scripts/build_dictpacks.py

# 2. Format, lint, compile, and run all unit/property/integration/stress tests
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --package ac-service --test integration_and_stress
cargo bench -p ac-core

# 3. Run CLI smoke checks
cargo run -p ac-app -- status --json
cargo run -p ac-app -- self-test --json
cargo run -p ac-app -- lab "THis is teh recieve test" --json
```

### Strict Verification Status Matrix

| Category | Status | Evidence / Exact Command |
| --- | --- | --- |
| **9-Crate Rust Workspace Architecture & Source** | **Implemented** | `crates/{ac-core,ac-dictpack,ac-storage,ac-os,ac-mcp,ac-service,ac-cli,ac-gui,ac-app}` |
| **Binary `ACPK1` Pack Compilation & 82k Benchmark** | **Tested & Verified** | `python3 scripts/build_dictpacks.py` (exit 0; CRC32 verified; 3.97x ratio at 82k words) |
| **Static Syntax, Boundary, `unsafe`, & Panic Audit** | **Tested & Verified** | `python3 audit_and_verify.py` (0 delimiter errors, 0 prod `unwrap()`/`expect()`, 32/32 `unsafe` isolated in `windows_impl.rs` with `// SAFETY:`) |
| **92-Case Golden Corpus Algorithmic Simulation** | **Tested & Verified (Python mirror)** | `TP=41, TN=51, FP=0, FN=0` (0 false positives) |
| **Rust Compilation (`cargo clippy`/`cargo test`/`cargo bench`)** | **Unverified (Sandbox lacks `rustc`/`cargo`)** | Must be executed first by Second Neon Agent / Sonnet 4.6 on a Rust host |
| **Proposed UI Translations (`docs/i18n/proposed_translations.json`)** | **Proposed Only** | Not merged into runtime packs; awaiting review by Claude + Hydrogen subagents |
| **Full Upstream Corpus Ingestion (82k English + Aksharantar Hinglish)** | **Incomplete (Offline Sandbox)** | Schema, license audit, and `scripts/build_dictpacks.py` ready; requires networked download of upstream files |

---

## 10. Known Bugs, Limitations & Incomplete Features

1. **No Live `rustc` Execution Yet:** Minor Rust typecheck/import adjustments (e.g., `windows-sys = "0.59"` exact `GlobalFree` module path, `eframe = "0.29"` API details) may surface on first `cargo check`.
2. **Engine ↔ `MultiPackManager` Fuzzy Query Hookup:** `AppService` currently mounts and manages `.acpack` files via `MultiPackManager`, while `CorrectionEngine::evaluate_word()` still queries its in-memory `LayeredDictionary`. Wiring `MultiPackManager` as a read-through backing provider inside `CorrectionEngine` (including homograph-guard checks during Hinglish mixed typing) is the immediate next integration step.
3. **Win32 Runtime Polish:** `ToUnicodeEx` layout/dead-key translation, UIA `IsPassword` property check for Chromium/Electron, `OpenProcessToken` UAC elevation check, and native Windows `Shell_NotifyIconW` / `tray-icon` message loop remain to be verified on live Windows 10/11 hardware.
4. **Starter Seed Dataset Size:** `en-US.acpack` and `hi-Latn.acpack` contain ~190–200 curated seed entries each due to offline sandbox constraints; full SCOWL/SymSpell + Aksharantar ingestion is ready via `scripts/build_dictpacks.py`.

---

## 11. Priority Areas for Independent Verification (Second Neon Agent)

1. **First-Pass Compilation & Lint Gate:** Run `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets`, and `cargo test --workspace` (including `x86_64-pc-windows-gnu` or MSVC target check for `windows_impl.rs`).
2. **Cross-Language Binary Compatibility Test:** Verify that `ac-dictpack::LazyDictPack::open()` in Rust reads the exact `.acpack` binaries produced by `scripts/build_dictpacks.py` (`Dictionaries/Languages/en-US.acpack` and `hi-Latn.acpack`) with matching CRC32 checksums and shard counts.
3. **Security & Fuzz Audit:** Fuzz `ac-dictpack` (truncated headers, forged `uncompressed_len` zip-bomb payloads, bad CRC32), `ac-storage::crypto` (KDF DoS parameters, tampered AAD), `ac-storage::portable::safe_join`, and `ac-mcp` (oversized lines, invalid tokens, non-loopback rejection).
4. **Hinglish False-Positive Stress Testing:** Test mixed English–Hindi sentences (`"kal meeting hai, file bhejo"`, `"main bus se ghar ja raha hun"`, `"ye theek hai bro"`) once `MultiPackManager` is wired into `CorrectionEngine::evaluate_word()` to guarantee **0 false positives** on valid Hinglish and homograph tokens.
5. **Sub-Sharding Performance Optimization:** Evaluate splitting `VocabByLen` shards by `(len, first_letter)` to reduce cold shard decompression latency at 82k+ words from ~6 ms down to <0.3 ms.
