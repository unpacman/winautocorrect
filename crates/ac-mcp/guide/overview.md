# WinAutoCorrect - what it is and how it works (read this first)

WinAutoCorrect is a lightweight, offline-first, system-wide autocorrect app for Windows 10/11. It runs
in the background, watches what the user types, and silently fixes clear typing mistakes in English and
Romanized Hindi ("Hinglish", Latin script only). Nothing leaves the PC: no telemetry, no sentence storage.

## The correction pipeline (why it behaves the way it does)
Each time the user finishes a word (space/punctuation) the engine decides, in this order:
1. **Protected tokens** are never touched: URLs, e-mails, file paths, code identifiers, acronyms, numbers.
2. **The user's exceptions / personal dictionary** ("keep as typed") always win.
3. **Explicit rules** (curated typo -> correction, e.g. `teh` -> `the`) apply next. User rules beat built-in ones.
4. **Valid words** (82k English words + a Hinglish lexicon incl. spelling variants) are never changed.
5. **Fuzzy matching** fixes remaining typos only when ONE candidate is clearly best (confidence threshold and
   margin depend on the *aggressiveness* preset). If unsure, the word is left alone.
Principle: *never changing a correct word matters more than fixing every typo.*

## Layers of data (and who owns them)
| Layer | Owner | Agent may change? |
|---|---|---|
| Built-in dictionaries (shipped packs) | app | No (only via signed dictionary updates, additive) |
| Updated dictionary revisions | signed updater | Only through `autocorrect_update_dictionaries` |
| User personal dictionary, rules, exceptions | the user | Additively, through the tools; never overwrite |
| Settings | the user | Only the allow-listed keys, only with `apply:true` |

## Presets
`aggressiveness`: `conservative` (fewest changes), `balanced` (default), `aggressive` (more fixes + informal shorthand such as thx->thanks, higher chance of mistakes).

## How agent changes are kept safe
* Every modification is preceded by an automatic **backup** (rolling, newest N kept; default 4) and can be undone with
  `autocorrect_restore_backup` or one click in the app (Settings -> Backups).
* Changes are **merged into** the user's existing setup. Existing values are never overwritten silently; conflicts are reported.
* Risky tools preview first (`apply:false` is the default) and show exactly what would change.
* If an apply fails half-way the server restores the backup automatically.
* The agent cannot weaken privacy/security: password-field and sensitive-app exclusions, network settings and update
  trust keys are not editable through MCP.
