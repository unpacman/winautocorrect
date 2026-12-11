# WinAutoCorrect

Lightweight, portable, **offline-first** system-wide autocorrect for Windows 10/11 (1607+), for **English** and
**Romanized Hindi ("Hinglish", Latin script)**. One small executable, no installer, no runtime, no telemetry.

> **Status (read this):** the engine, dictionaries, updater, MCP server, CLI and GUI logic are implemented and tested on
> Linux; the Windows code compiles for `x86_64-pc-windows-gnu` but has **not yet been run on a real Windows desktop**.
> Work through [`docs/WINDOWS_TEST_CHECKLIST.md`](docs/WINDOWS_TEST_CHECKLIST.md) before relying on it.

## Principles
1. **Never change a correct word.** Valid words, names, acronyms, URLs, e-mails, paths and code identifiers are protected.
2. **Silent by default.** Suggestions are opt-in. Unsure -> leave it alone.
3. **Offline-first.** No network unless *you* run `AutoCorrect update` or enable the optional monthly check.
4. **Private.** No keylogging or sentence storage; password fields and sensitive apps are always excluded.
5. **Safe changes.** Every agent/import/update change is backed up first and reversible.

## Quick start
1. Unzip anywhere (portable). Keep `Dictionaries/` next to `AutoCorrect.exe`.
2. Double-click `AutoCorrect.exe`: its icon (blue tile, white "A", green tick) appears in the notification area (it may be under the `^` arrow) and autocorrect is active. Right-click it for options; it stays there until you choose *Exit WinAutoCorrect*.
3. `AutoCorrect settings` opens the settings window; `AutoCorrect --help` lists every command.

## What you get
* 82,853-word English dictionary; Hinglish dictionaries in three packs (curated + ~30k corpus words core, 1.65M-spelling protect-only extended pack, ambiguous-with-English pack; see docs/DATA_SOURCES.md); 756 curated English rules plus a separate ~3,000-rule pack, a tech-terms protect pack, bigrams; CC BY-SA Wikipedia typo pack. Every pack is on by default and can be switched off on its own (`AutoCorrect packs`, Settings -> Languages). Pack format v3 (front-coded, 1-byte log frequency).
  Measured on the shipped data (Linux sandbox gate, both default packs mounted): **0 valid words altered**; typo correction on the gate's random typos:
  English 3048 right / 0 wrong of 3947; Hinglish 1293 right / 1 wrong of 2743 (the rest are deliberately left untouched). See [`docs/DATA_SOURCES.md`](docs/DATA_SOURCES.md).
* Aggressiveness presets, personal dictionary, "keep as typed", opt-in learning from undone corrections.
* Optional signed, additive, live dictionary updates; one-step rollback.
* Memory controls (all off by default): keep the dictionary in RAM, or auto-scale caches down under memory pressure.
* An MCP server so an AI agent can manage the app safely: [`docs/MCP.md`](docs/MCP.md).
* Backups before every agent change (rolling, default 4) with one-click restore.

## Documentation
[User guide](docs/UserGuide.md) - [MCP / AI agents](docs/MCP.md) - [Architecture](docs/ARCHITECTURE.md) -
[Data sources & licences](docs/DATA_SOURCES.md) - [Publishing updates](docs/PUBLISHING_UPDATES.md) -
[Install](docs/INSTALL.md) - [Live test guide](docs/LIVE_TEST_GUIDE.md) - [Test report](docs/TEST_REPORT.md) - [Project status](docs/PROJECT_STATUS.md) -
[Windows test checklist](docs/WINDOWS_TEST_CHECKLIST.md) - [Research findings](docs/RESEARCH_FINDINGS.md) -
[Contributing](CONTRIBUTING.md) - [Security](SECURITY.md)

## Build
```
cargo build --release            # Rust 1.95+ (tested with 1.100)
scripts\verify.ps1               # fmt, check, test, clippy, CLI smoke tests (Windows)
python scripts/build_dictpacks.py   # rebuild the dictionary packs (deterministic)
```
## Licence
The program code is dual-licensed under **MIT OR Apache-2.0** (your choice): [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE).
Anyone may use, modify, extend, redistribute and sell it, and build on it, for any purpose, as long as the copyright and licence notices
(and, for Apache-2.0, the [NOTICE](NOTICE) file) stay with every copy. Please credit the original project when you build on it.
Bundled dictionary data and fonts keep their own (also free, commercial-use-friendly) terms with attribution requirements: see [NOTICE](NOTICE),
[`LICENSES/`](LICENSES/) and [docs/DATA_SOURCES.md](docs/DATA_SOURCES.md). Contributions are accepted under the same dual licence.
