# Handover Package for Claude Sonnet 4.6 — WinAutoCorrect (Rust)

## 1. Architecture & Workspace Map

WinAutoCorrect is structured as an 8-crate Rust 2021 workspace (`Cargo.toml` at repo root, `rust-version = "1.78"`, dual-licensed `MIT OR Apache-2.0`) with strict separation between platform-agnostic intelligence and OS actuation:

| Crate | Responsibility | Key Trait / Contract Boundaries | 
| ----- | ----- | ----- | 
| `crates/ac-core` | Pure, platform-agnostic autocorrection engine (zero Windows, FS, or GUI deps). Layered dictionaries, protected token classifier, case/apostrophe preservation, conflict/cycle detector, Damerau-Levenshtein + QWERTY fuzzy ranker, toggleable language improvements, Correction Laboratory analyzer. | `CorrectionEngine::evaluate_word`, `CorrectionEngine::analyze_text`, `detect_conflicts`. V1.x seams in `extensions.rs`: `VocabularyLearner`, `CorrectionHistorySink`, `LanguagePackProvider`, `SmartPunctuationProcessor`. | 
| `crates/ac-storage` | Portable-first directory layout (`Config/`, `Dictionaries/`, `Data/`, `Backups/`, `Exports/`, `Logs/`, `Diagnostics/`, `LICENSES/`), path-traversal & Windows reserved-name guard (`safe_join`), atomic write-then-rename (`atomic_write`), versioned `AppConfig`, rotated backups, Argon2id + ChaCha20-Poly1305 AEAD exports, opt-in privacy-preserving diagnostics. | `PortablePaths`, `AppConfig::validate`, `BackupManager`, `encrypt_export`/`decrypt_export`, `preview_import`, `DiagnosticsLog`. | 
| `crates/ac-os` | OS-isolated input monitoring, compatibility profiles (non-overridable password-field/password-manager lock), bounded non-blocking hook queue (`crossbeam-channel`), stale-input & focus-switch rejection, safe replacement coordinator, loop-free immediate Backspace undo, `#[cfg(windows)]` Win32 backend, and cross-platform mock simulator. | `WindowFocusProvider`, `TextInjector`, `ClipboardGuard`, `StartupRegistrar`, `InputQueueProducer`, `InputPipeline`, `ReplacementCoordinator`, `CompatManager`. | 
| `crates/ac-mcp` | Optional, disabled-by-default one-shot local-only (`127.0.0.1`) MCP server strictly scoped to dictionary CRUD, conflict checking, preview, and transactional commit with per-session 256-bit bearer token. | `OneShotMcpServer`, `DictionaryTransactionHost`, `McpDictionaryRequest`. | 
| `crates/ac-service` | Shared core application service layer invoked identically by GUI, CLI, Tray, and MCP (zero duplicated business logic). Handles transactional config apply + hot-reload, dictionary persistence, backups, encrypted import/export, Self-Diagnostic Mode, and in-process benchmark runner. | `AppService`, `SelfDiagnosticReport`, `BenchmarkReport`. | 
| `crates/ac-cli` | Automation-friendly CLI with full GUI parity, `--json` structured output, and semantic exit codes (`0` OK, `2` validation/usage, `3` rule conflict, `4` crypto/auth, `5` I/O/OS, `6` self-test failure). | `CliArgs`, `Commands`, `run_command`. | 
| `crates/ac-gui` | High-DPI responsive desktop UI (`eframe`/`egui`, statically linked, zero external runtimes), headless-testable `StagedSettingsModel` (Apply/Cancel/Reset Section/Restore Defaults/unsaved indicator/destructive confirmation), all 15 settings sections with tooltips, interactive Correction Laboratory, and first-run startup prompt. | `StagedSettingsModel`, `SettingsSection`, `run_settings_window`. | 
| `crates/ac-app` | Single portable executable (`AutoCorrect.exe`) dispatching CLI subcommands or launching the GUI + startup relocation check + clean shutdown teardown. | `main()`. | 

### V1 Essential vs. Deferred V1.x Extension Seams

* **Implemented in V1:** Silent automatic high-confidence correction, opt-in off-by-default suggestions toggle, layered dictionaries, 3-tier confidence + ambiguity margin, protected tokens, case & typographic apostrophe preservation, toggleable language improvements + safe `-ign`/`-toin`/`-mnet` affix rules with exceptions, conflict/cycle detector, non-blocking bounded hook queue, Unicode `SendInput` + guarded clipboard fallback, stale-input & focus rejection, loop-free immediate Backspace undo, compatibility profiles + non-overridable password lock, portable layout, atomic writes, backups/rotation, Argon2id + ChaCha20-Poly1305 encrypted exports, CLI parity, one-shot local MCP server, opt-in privacy-safe diagnostics, Self-Diagnostic Mode, benchmarks, and starter `QuickStart.md` / `UserGuide.md`.

* **Clean V1.x Seams Ready (`crates/ac-core/src/extensions.rs`):** Local vocabulary learning (`VocabularyLearner`), privacy-preserving correction history (`CorrectionHistorySink`), lazy-loaded multi-language packs (`LanguagePackProvider`), smart punctuation (`SmartPunctuationProcessor`), and `Config/profiles/` directory support.

## 2. Verification & Test Report

### Sandbox Environment Constraint (Important)

The sandbox VM where this foundational codebase was authored did **not** have `rustc` or `cargo` installed and had outbound internet/package installation disabled. Therefore, live `cargo check`, `cargo clippy`, `cargo test`, and `cargo bench` **could not be executed in the sandbox** and must be the very first verification step when Sonnet 4.6 opens this repository on a Rust-equipped host.

### Automated Static & Algorithmic Verification Executed

A dedicated Python static auditor and algorithmic mirror (`audit_and_verify.py`) was run across the entire workspace:

* **Files Audited:** 35 `.rs` files + all 9 `Cargo.toml` manifests + `tests/golden_corpus.json`.

* **Delimiter & Structural Balance:** Passed (`0` unmatched delimiters across all 35 files).

* **Workspace & Crate Boundaries:** Passed (`ac-core` has `0` OS/FS/Net/GUI imports; all `.workspace = true` dependencies match root `Cargo.toml`).

* **Production Panic Audit:** `0` `.unwrap()` or `.expect()` calls in production code across all 8 crates.

* **`unsafe` Audit:** `32` occurrences total, **100% isolated inside `crates/ac-os/src/windows_impl.rs`**, and **100% documented with `// SAFETY:` comments**.

* **Built-In Dictionary Integrity:** `187` active built-in rules and `384` unique built-in vocabulary words — `0` duplicates, `0` contradictions, `0` cycles, `0` valid-word collisions.

* **Golden Corpus Simulation (`tests/golden_corpus.json`, 92 curated cases):** `TP = 41`, `TN = 51`, `FP = 0`, `FN = 0` (**100% precision, 0 false positives**).

### Commands for Sonnet 4.6 to Run Immediately

```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --package ac-service --test integration_and_stress
cargo bench -p ac-core

```

## 3. Iterative Debugging & Hardening Log (Concise)

1. **Win32 Clipboard Heap Leak Fix (`crates/ac-os/src/windows_impl.rs`):** In `Win32ClipboardGuard::set_text`, if `GlobalLock` returned null or `SetClipboardData` failed, `hmem` from `GlobalAlloc` was not freed (Windows only takes ownership after `SetClipboardData` succeeds). Added explicit `GlobalFree(hmem)` cleanup on both error paths.

2. **Crash-Safe Atomicity Fix (`crates/ac-storage/src/atomic.rs`):** Removed an `AlreadyExists` fallback that called `fs::remove_file(target)` before `fs::rename`, which could leave a gap on power loss. Retained bounded retry on `fs::rename` (which maps to atomic `MoveFileExW(MOVEFILE_REPLACE_EXISTING)` on Windows).

3. **Stale Backspace Undo Expiration (`crates/ac-os/src/pipeline.rs`):** Added `MAX_UNDO_WINDOW_MS = 5_000` so pressing Backspace long after a correction behaves as a normal Backspace rather than unexpectedly reverting an old word.

4. **Strict `// SAFETY:` Comment Coverage (`crates/ac-os/src/windows_impl.rs`):** Static audit flagged 6 Win32 `unsafe` blocks missing immediate `// SAFETY:` rationales (`GetSystemMetrics`, `CountClipboardFormats`, `IsClipboardFormatAvailable`, `GlobalLock`, and two `RegCloseKey` calls); added explicit safety invariants to all 6.

## 4. Audit Focus & Open Items for Claude Sonnet 4.6

### Inventory of All `unsafe` Blocks

All `unsafe` code in the entire workspace is confined exclusively to `crates/ac-os/src/windows_impl.rs`:

* **Keyboard Hook:** `SetWindowsHookExW`, `UnhookWindowsHookEx`, `ll_keyboard_proc` (`KBDLLHOOKSTRUCT` deref + `CallNextHookEx`).

* **Focus & Window Inspection:** `GetForegroundWindow`, `GetWindowThreadProcessId`, `OpenProcess` / `QueryFullProcessImageNameW` / `CloseHandle`, `GetClassNameW`, `GetWindowLongW`, `GetWindowRect` / `GetSystemMetrics`.

* **Text Injection:** `SendInput` (with `SYNTHETIC_EVENT_TAG`).

* **Guarded Clipboard:** `GetClipboardSequenceNumber`, `OpenClipboard` / `CloseClipboard`, `CountClipboardFormats`, `IsClipboardFormatAvailable`, `GetClipboardData` / `GlobalSize` / `GlobalLock` / `GlobalUnlock`, `EmptyClipboard` / `GlobalAlloc` / `GlobalFree` / `SetClipboardData`.

* **Startup Registry (HKCU):** `RegOpenKeyExW`, `RegQueryValueExW`, `RegSetValueExW`, `RegDeleteValueW`, `RegCloseKey`.

### Windows-Runtime-Only Items Requiring Empirical Testing & Polish on Windows 10/11

1. **First Compilation & Typecheck Pass:** Verify `windows-sys = "0.59"` exact feature flags and `GlobalFree` module path (`Win32::Foundation::GlobalFree` vs `Win32::System::Memory::GlobalFree` depending on `windows-sys` minor version) and `eframe = "0.29"` signatures on a Rust host.

2. **Layout-Aware Keystroke Translation (`ToUnicodeEx`):** `map_vk_to_event` in `windows_impl.rs` currently handles basic ASCII virtual keys. Upgrade the worker-side translator to use `GetKeyboardState` + `ToUnicodeEx` (handling Shift, CapsLock, AltGr, dead keys, and non-US layouts) without blocking the `WH_KEYBOARD_LL` callback.

3. **UI Automation (`IsPassword`) & Token Elevation Detection:** `Win32FocusProvider` currently detects classic Win32 `ES_PASSWORD` and password class names; add UIA `UIA_IsPasswordPropertyId` for Chromium/Electron/XAML password inputs and `OpenProcessToken` + `TokenElevation` for accurate UAC elevation detection.

4. **System Tray Host & Background Message Loop Wiring:** Wire a native Windows notification-area tray icon (`Shell_NotifyIconW` or `tray-icon` crate) + hidden Win32 message-loop thread in `ac-app` so closing the `eframe` settings window unloads GUI resources while keeping the tray icon and `WH_KEYBOARD_LL` worker alive until **Exit**.

5. **Expanded English Dictionary:** Replace/augment the 384-word starter vocabulary in `builtin_data.rs` with a license-verified compressed English frequency list (e.g., SCOWL / MIT / Public Domain) stored under `Dictionaries/BuiltIn/` or embedded via compressed FST/trie, then benchmark cold/warm RAM against the 15–30 MB idle and <50 MB active targets on real Windows 10/11 hardware.

6. **Real-World Windows Compatibility Matrix:** Empirically test Notepad, Microsoft Word, Chrome/Edge, Electron (Slack/Discord), VS Code, Windows Terminal, PowerShell, RDP (`mstsc.exe`), elevated apps, KeePassXC/1Password, and fullscreen DirectX/Vulkan games.