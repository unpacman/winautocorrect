# WinAutoCorrect — User Guide (V1 Draft)

## 1. Portable-First Architecture & Folder Layout
WinAutoCorrect is designed to run from a single portable folder with zero external user-installed runtimes (.NET, Python, Java, Node.js). Moving the folder to another Windows 10/11 PC replicates your full setup:

- `Config/settings.json` — Versioned configuration file (atomic write-then-rename).
- `Dictionaries/User/` — User-accepted words (`words.json`), custom rules (`rules.json`), and app-specific rules (`app_rules.json`).
- `Dictionaries/Exceptions/exceptions.json` — Words that will never be altered.
- `Backups/` — Automatic pre-change/pre-import backups (rotated) and manual restore points.
- `Exports/` — Plaintext or encrypted configuration/dictionary bundles.
- `Diagnostics/` — Opt-in privacy-preserving diagnostic exports (disabled by default).
- `LICENSES/` — Third-party license notices.

## 2. Correction Engine & 3-Tier Confidence Policy
- **False-positive prevention first:** Valid words, user-accepted words, user exceptions, URLs, email addresses, file paths, numbers/versions, code identifiers, acronyms, and mid-sentence proper nouns are skipped.
- **3-Tier Confidence:**
  1. **High confidence:** Automatically replaced at word boundaries.
  2. **Moderate confidence:** Surfaced only if optional **Suggestions** are enabled.
  3. **Low confidence / Ambiguous:** Left untouched.
- **Toggleable Language Improvements:** Double capitalization (`THis` -> `This`), unambiguous missing contraction apostrophes (`dont` -> `don't`), repeated characters (`hellooo` -> `hello`), safe suffix rules with explicit exceptions (`-ign` -> `-ing` excluding `sign`, `align`, `benign`, etc.), optional diacritics, and optional double-space collapse.

## 3. Safe Text Replacement & Immediate Undo
- Prefers non-clipboard Unicode `SendInput` injection tagged with an internal sentinel so synthetic events never re-enter the hook.
- Every replacement verifies event sequence ID, decision age, and foreground window focus right before applying.
- **Immediate Undo:** Pressing Backspace right after a correction restores the exact original word and delimiter and suppresses re-correction on that token.

## 4. Import / Export & Opt-In Encrypted Bundles
- Export selective or complete bundles via GUI (**Import / Export**) or CLI (`AutoCorrect export --out bundle.json [--password-stdin]`).
- Optional password encryption uses **Argon2id** + **ChaCha20-Poly1305 (AEAD)** with unique salts/nonces and authenticated headers. Passwords are never stored and cannot be recovered if forgotten. For security the CLI never accepts a passphrase as a command-line argument (it would be visible in process lists and shell history): with `--password-stdin` the passphrase is read from the first line of standard input, e.g. `echo <passphrase> | AutoCorrect export --out bundle.json --password-stdin`. It refuses to read from an interactive terminal (the typed text would be echoed). Passphrases are limited to 1024 bytes of UTF-8; in Windows PowerShell 5.1 use ASCII passphrases or set `$OutputEncoding = [System.Text.UTF8Encoding]::new($false)` first.
- Importing always supports non-mutating **Preview** (showing additions, duplicates, and rule conflicts) before applying, and automatically creates a pre-import backup.

## 5. Optional One-Shot Local MCP Server
- Disabled by default with zero threads, sockets, or memory overhead when off.
- Strictly scoped to dictionary operations (inspect, search, stage add/remove, conflict check, preview, transactional commit) over `127.0.0.1` with a per-session 256-bit bearer token.
- Automatically shuts down after committing in one-shot mode or when the app exits.

## 6. CLI Parity Reference
All CLI commands invoke the exact same shared service layer as the GUI and support `--json` output:
- `AutoCorrect status [--json]`
- `AutoCorrect toggle on|off`
- `AutoCorrect suggestions on|off`
- `AutoCorrect config get|validate|reset`
- `AutoCorrect dict add-word|remove-word|add-exception|add-rule|remove-rule|search|conflicts`
- `AutoCorrect lab "THis is teh test"`
- `AutoCorrect export --out <file> [--password-stdin]`
- `AutoCorrect import --file <file> [--password-stdin] [--apply]`
- `AutoCorrect backup create|list|restore`
- `AutoCorrect mcp start [--timeout-secs N]` — starts the one-shot listener, prints the address and session token immediately, then **stays in the foreground** until the client closes the session, the timeout (default 300 s, max 3600 s) expires, or you press Ctrl-C. `mcp stop|status` are also available.
- `AutoCorrect settings [--section general|dictionary|import-export|mcp|diagnostics|...]` — opens the Settings window directly.
- `AutoCorrect diagnostics status|view|clear|export`
- `AutoCorrect self-test`
- `AutoCorrect benchmark [--iterations 1000]`

## 7. Privacy, Security & Clean Removal
- **100% offline-first:** Zero telemetry, zero default network activity, zero keylogging.
- **Diagnostics:** Disabled by default; never records typed text, passwords, or clipboard contents.
- **Clean Removal:** Disable "Start with Windows" (if enabled), exit the application, and delete the portable folder.


## 6. Running in the background (tray)
Run `AutoCorrect.exe` with no arguments to start system-wide autocorrect. It detaches from any console, installs the keyboard/mouse hooks and shows a tray icon (green = on, grey = paused). Right-click the icon for: Autocorrect enabled, Pause/resume in current app, Undo last correction, Open Settings, Dictionary & Correction Lab, Import/Export, Start with Windows, Diagnostics status, Exit. Double-click opens Settings. **Exit** removes the tray icon and hooks and stops the engine.

- Settings open in a **separate short-lived process**; closing the window frees all UI memory. Changes you apply there are picked up by the background process within about a second.
- Launching `AutoCorrect.exe` a second time does not start a second engine; it just opens Settings.
- Autocorrect is automatically skipped in password fields, elevated (administrator) windows, and when a window cannot be inspected. Dead-key/composed characters, IME input and input injected by other software make the word in progress **untrackable**, so it is never rewritten.

> **Status:** the Windows runtime (hooks, tray, UI Automation password probe, elevation check) compiles for Windows but has not yet been run on a real desktop. See `docs/WINDOWS_TEST_CHECKLIST.md`.


## 7. Choosing how aggressive autocorrect is
`AutoCorrect aggressiveness conservative|balanced|aggressive` (or Settings -> Autocorrection). *Conservative*: fewest changes.
*Balanced* (default): clear fixes only. *Aggressive*: more typo fixes and informal shorthand (`thx` -> `thanks`), higher risk.

## 8. Keeping spellings you chose on purpose
* Press **Backspace right after a correction** to restore exactly what you typed (no loop).
* Add words to your personal dictionary: `AutoCorrect dict add-word Zorblax` or Settings -> Learning & Personal Dictionary.
* Optional learning (off by default): `AutoCorrect learning on --threshold 2` keeps a spelling after you undo its correction twice.
  Only single words are stored, visible and removable. `AutoCorrect stats` shows number-only counters (opt-in).
* Pause per app from the tray menu ("Pause / resume in current app").

## 9. Memory and performance (all OFF by default; changes apply immediately)
`AutoCorrect memory ram on` keeps the whole dictionary in RAM (about 3.5 MB for English). `memory scale-down on` shrinks dictionary
caches when system memory use passes the threshold (default 75%, `memory threshold <30-95>`) and restores them when it drops; your
words are never removed. `AutoCorrect resources` (or Settings -> Diagnostics) shows live RAM/CPU/handles. In the GUI these settings
take effect when you press **Apply**.

## 10. Dictionary updates (optional)
`AutoCorrect update-config --url https://.../manifest.json --key <publisher public key>` then `AutoCorrect update`.
Add `--auto on` for one check per month while you are idle. Updates are signed, verified, additive, applied live and reversible:
`AutoCorrect update-status`, `update-rollback <lang>`, `update-reset <lang>`. Offline use never needs any of this.

## 11. Backups
Before every agent change, import and update a backup is taken. `AutoCorrect backup list|create|restore <id>|delete <id>`;
`AutoCorrect backup keep-mcp 4` sets how many agent-change backups are kept (default 4). Settings -> Backups & Restore has one-click restore.

## 12. AI agents
`AutoCorrect mcp config` prints the configuration for your AI client; see [MCP.md](MCP.md).

## AutoHotkey (optional, off by default)
Turn it on in Settings > Advanced ("Let AutoHotkey scripts control WinAutoCorrect") or with `AutoCorrect ahk on`. AutoHotkey v2
scripts can then toggle autocorrect, undo, pause the current app, open Settings or quit, through a local pipe that only your
Windows account can use (typed text is never exposed). A library and example hotkeys are in `integrations\ahk\`. Any CLI command
also works from AutoHotkey with the switch off. Details: [AUTOHOTKEY.md](AUTOHOTKEY.md).

## Troubleshooting
`AutoCorrect self-test`, `AutoCorrect diagnostics view`, and `AutoCorrect resources` are the first things to run; paste their output when asking for help.

## 13. Languages and dictionary packs
Every language is made of separate packs, and **every pack is ON by default**. You can switch off a whole
language, or any single pack inside it, without affecting anything else:

| Language | Pack | What it adds | Licence |
|---|---|---|---|
| English | `en-US` | Base dictionary (82,853 words) and 756 curated rules | MIT OR Apache-2.0 |
| English | `en-US-rules` | About 3,000 extra common misspellings | MIT OR Apache-2.0 |
| English | `en-US-tech` | Tech, brand and chat words that must never be "corrected" (protect-only) | MIT OR Apache-2.0 |
| English | `en-US-med` | Medical terms from all MBBS subjects and generic drug names (British and American spellings), plus about 730 common medical misspellings | MIT OR Apache-2.0; word lists from CC0 / CC BY / public-domain sources (see `LICENSES/data/MEDICAL_SOURCES.md`) |
| English | `en-US-msp` | Wikipedia common-misspellings list | CC BY-SA 4.0 |
| Hinglish | `hi-Latn` | Base Hinglish dictionary | MIT |
| Hinglish | `hi-Latn-ext` | 1.65M extra Hinglish spellings (protect-only) | MIT |
| Hinglish | `hi-Latn-ambig` | Hinglish words that look like English words (protect-only) | MIT |

* Settings -> Languages: a bold checkbox per language, with a checkbox for each of its packs underneath. A pack's box is greyed out while its language is off. Click Apply.
* Command line: `AutoCorrect packs list`, `AutoCorrect packs disable en-US-rules`, `AutoCorrect packs enable en-US-rules`; `AutoCorrect languages disable hi-Latn` switches a whole language off. `AutoCorrect status` shows how many packs are on and which are off.
* Changes apply immediately (no restart) and are kept in `Config/settings.json` (`disabled_packs`, `disabled_languages`). A language switch wins over its pack switches: turning a language back on restores the packs you had on before.
* AI agents (MCP) cannot switch packs or languages.
* `optional-packs` still works and is the same as `packs`, limited to `Dictionaries/Optional/`.
