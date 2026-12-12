# WinAutoCorrect — User Guide

WinAutoCorrect fixes typing mistakes in every Windows program, quietly and offline, for English and
Romanized Hindi (Hinglish). This guide covers every feature; the short version is in [QuickStart.md](QuickStart.md).

## 1. The program folder (portable)
Nothing is installed. Everything lives next to `AutoCorrect.exe`, so you can move or copy the folder to another
Windows 10/11 PC and keep your setup:

- `Config/settings.json`: all settings (written safely: new file first, then swapped in).
- `Dictionaries/Languages/`: the dictionary packs (section 13). `Dictionaries/User/`: your own words and rules. `Dictionaries/Exceptions/`: words kept exactly as typed.
- `Backups/`: automatic backups taken before changes, plus the ones you make.
- `Exports/`: files made by Export. `Diagnostics/`: opt-in diagnostic exports. `LICENSES/`, `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`: licences.

Nothing is written to AppData. The registry is touched only for the optional "start with Windows" entry.

## 2. How it decides what to change
- **Valid words are left alone**, and so are your personal words, URLs, e-mail addresses, file paths, numbers, code names, acronyms, names in the middle of a sentence and possessives (`the user's`). One narrow exception (Balanced and Aggressive only): a common English word that cannot follow the word before it, when a one-key slip of it very often does (`number off` -> `number of`). Phrases English uses (`turn off`, `one off`) and the commonest short words (`no`, `in`, `is`) are never touched.
- **Two words typed without the space** are split when both are everyday words and no single word fits better (`withthe` -> `with the`, `basedon` -> `based on`, `kechalao` -> `ke chalao`). Brands, compounds and misspelt single words (`hotmail`, `autocorrect`, `inbalance`) stay. Not at the Conservative level or in code editors.
- When two fixes are about equally likely, the word before decides if one of them follows it far more often (from a list of 120,000 common English word pairs); otherwise the word is left as typed.
- Every possible fix gets a confidence: **high** = fixed silently at the end of the word; **medium** = shown in the optional suggestions box (section 5), otherwise left alone; **low or unclear** = left alone.
- English and Hinglish work together: a word that is real in either language is left alone, but a rare romanised spelling that is just a typing slip of a far more common word is fixed (`ovre` -> `over`, `abih` -> `abhi`). Unclear cases (`yarr`: yaar, yard or yarn?) are left as typed.
- **Hinglish shorthand** (on by default, Settings > Autocorrection, or `AutoCorrect config set engine.improvements.hinglish_shorthand false`): words typed without their vowels are written out when the full spelling is much more common: `nhi` -> `nahi`, `upr` -> `upar`, `mjhe` -> `mujhe`, `smjh` -> `samajh`. Right after a Hindi word, a few very common short forms are written out too: `k` -> `ke`, `kr` -> `kar`, `pr` -> `par`, `tm` -> `tum`, `hm` -> `hum`, `mt` -> `mat`, and `see` -> `se` (`diwar k upr see` -> `diwar ke upar se`). Elsewhere two-letter forms and capitalised abbreviations are never changed. English chat words missing their only vowel become the common word (`wht` -> `what`, `frm` -> `from`); stretched words (`hiii`, `sooo`) are left alone. Turn it off if you write shorthand on purpose.
- Optional small fixes, each with its own switch (Settings > Autocorrection): `THis` -> `This`, `dont` -> `don't`, `hellooo` -> `hello`, `-ign` -> `-ing` (with exceptions such as sign, align, benign), common accents (`cafe` -> `café`, off by default) and double spaces (off by default).
- **How aggressive** (Settings > Autocorrection or `AutoCorrect aggressiveness conservative|balanced|aggressive`): *Conservative* makes the fewest changes, *Balanced* (default) only clear fixes, *Aggressive* also expands chat shorthand (`thx` -> `thanks`) and takes more risks.
- Settings > Dictionary & Lab (or `AutoCorrect lab "some text"`) shows what would be changed and why, without changing anything.
- **Fast typing is safe**: keys you type while a word is being fixed are held for a moment and then sent in the same order, so a fix is never skipped because you kept typing and your next letters never land in the middle of it. The wait is normally a few milliseconds and never more than 0.15 s. Only the changed letters are retyped (`Teh` -> `The` sends one Backspace pair fewer). Switch holding off with Settings > Advanced or `AutoCorrect config set replacement.hold_keys_during_fix false`. Enter and Tab are held the same way, so a word is fixed before Enter sends a chat message or Tab moves to the next field. With holding off (or with Shift+Enter / Shift+Tab) a word that ends with Enter or Tab is left as typed, because the fix could otherwise land in the next line or field.

## 3. Undo and keeping your own spellings
- **Backspace right after a correction** puts back exactly what you typed, and that word is not corrected again.
- **Undo shortcut** (default `Ctrl+Alt+Shift+Z`) or tray menu > *Undo last correction* does the same up to a minute later, as long as you have not typed since (and, from the tray, not clicked into the text). If anything changed, it does nothing rather than risk your text.
- **Personal dictionary**: `AutoCorrect dict add-word Zorblax` or Settings > Learning & Personal Dictionary. `dict list` shows your words and kept spellings, `dict remove-word` / `dict remove-exception` remove them.
- **Learning (off by default)**: `AutoCorrect learning on --threshold 2` keeps a spelling for good after you undo its correction twice. Only single words are stored, visible and removable. `AutoCorrect stats` shows number-only counters (opt-in).
- **Pause in one program**: tray menu > *Pause in (program name)* (click again to resume; a check mark shows it is paused), or its shortcut (default `Ctrl+Alt+Shift+P`).

## 4. Keyboard shortcuts
They work in every program while WinAutoCorrect runs (Settings > Shortcuts or `AutoCorrect shortcuts list|set`):

| Action | Default |
|---|---|
| Turn autocorrect on/off | `Ctrl+Alt+Shift+A` |
| Pause / resume in the current program | `Ctrl+Alt+Shift+P` |
| Undo the last correction | `Ctrl+Alt+Shift+Z` |
| Open Settings | `Ctrl+Alt+Shift+S` |
| Pick suggestion 1 / 2 / 3 (only while the suggestions box is visible) | `Ctrl+1` / `Ctrl+2` / `Ctrl+3` |

Write a shortcut as `Ctrl+Shift+F9`, `Win+F8` and so on; set it to `off` (or leave the box empty) to switch it off, e.g.
`AutoCorrect shortcuts set pause off`. Each needs Ctrl, Alt or Win. `Ctrl+Alt+<letter or digit>` alone is refused because it
is AltGr on many keyboards (Polish, German, ...). Settings with the old undo default `Ctrl+Alt+Z` are moved to
`Ctrl+Alt+Shift+Z` automatically. If another program already owns a shortcut, Windows keeps it there; the tray menu's
*Status…* lists any shortcut that could not be taken.

## 5. Suggestions box (optional, off by default)
Turn on in Settings > Suggestions, from the tray menu (*Show suggestions*) or with `AutoCorrect suggestions on`. When a word
looks wrong but the fix is not certain, a small yellow box appears under the text cursor with up to three choices
(`Ctrl+1: think   Ctrl+2: thank ...`). Press `Ctrl+1`-`Ctrl+3` to use one, or just keep typing to ignore it; it disappears
after 8 seconds or as soon as you type or click. Backspace right after picking one restores what you typed. The box never
takes the keyboard focus, and `Ctrl+1`-`Ctrl+3` are only taken while it is visible.
The box is shown only where Windows reports the text cursor's position (Notepad, WordPad and most classic programs). Many
browsers and modern apps do not report it; there the box stays hidden and the word is left as typed.

## 6. Programs where autocorrect is off or limited
- **Always off, cannot be changed**: password boxes and password managers.
- **Careful mode by default**: code editors and IDEs, Notepad++ included (VS Code, Visual Studio, JetBrains IDEs, Sublime Text and others). Only explicit rules and the most certain dictionary fixes (words of 5+ letters, top confidence) are applied there. To switch them off completely: Settings > App Exclusions > *Switch off completely in code editors & IDEs*, or `AutoCorrect config set compatibility.disable_in_ides true`. Settings from older versions, where these programs were off, are moved to careful mode once.
- **Off by default**: terminals, fullscreen games, Remote Desktop and virtual-machine windows. Change these in Settings > App Exclusions or with `AutoCorrect config set compatibility.disable_in_terminals false` and `AutoCorrect apps rdp full|conservative|off`.
- **Your own list**: Settings > App Exclusions, or `AutoCorrect apps exclude notepad.exe` / `apps include notepad.exe`.
- **Per-program setting**: `AutoCorrect apps set code.exe full` (or `conservative` = careful mode: explicit rules and only the most certain dictionary fixes, or `off`). `AutoCorrect apps list` shows everything.
- Elevated (administrator) windows are skipped unless WinAutoCorrect itself runs as administrator.

## 7. Running in the background (tray)
Run `AutoCorrect.exe` with no arguments to start. Its icon (a blue tile with a white "A" and a green tick) sits in the
notification area at the right end of the taskbar for as long as the program runs, also after it was started with
Windows and also while autocorrect is switched off. When it is off the icon turns grey with an amber pause mark, and
hovering over it says "WinAutoCorrect: on" or "off (paused)". The icon only goes away when you choose *Exit
WinAutoCorrect* from its menu (or with `AutoCorrect` CLI/AutoHotkey quit commands). New icons start in the hidden
area (the `^` arrow); to keep it always visible, drag it onto the taskbar, or turn it on in Windows Settings >
Personalisation > Taskbar > Other system tray icons.

Right-click the icon (or select it with the keyboard and press the menu key) for this menu; shortcuts are shown on the
right and follow your settings:

| Item | What it does |
|---|---|
| **Open Settings** (bold) | opens the Settings window |
| Autocorrect on ✓ | switches autocorrect on or off everywhere |
| Pause in (program) ✓ | pauses autocorrect only in the program you were just using, until you click it again or exit |
| Show suggestions ✓ | switches the suggestions box on or off |
| Undo last correction | puts back what you typed for the last correction |
| Correction Lab and dictionaries… | try words, see why a correction happens, manage packs and your words |
| Import, export and backups… | opens that page of Settings |
| Status… | a short report: on/off, packs, your words, shortcut problems, hook health |
| Start with Windows ✓ | adds or removes the sign-in entry |
| About WinAutoCorrect | version, licences and privacy |
| **Exit WinAutoCorrect** | removes the icon and keyboard hooks and ends the program |

A single left click opens Settings; you can change that in Settings > General (toggle autocorrect, or open the Lab).

- **Disable** (tray or shortcut) stops corrections but keeps the app running; **Pause in app** affects one program; **Exit** removes the tray icon and keyboard hooks and ends the program.
- Settings open in a separate short-lived window; closing it frees all its memory. Applied changes reach the running app within about a second.
- Starting `AutoCorrect.exe` again does not start a second copy; it opens Settings.
- Dead keys, IME input (e.g. Hindi phonetic keyboards) and keys sent by other software make the current word *untrackable*, so it is never rewritten.

## 8. Start with Windows
Asked once on first start, never switched on silently. Change it in Settings > Startup & Portability, from the tray menu
or with `AutoCorrect config set startup.start_with_windows true|false`. It adds one entry for your user account only
(no administrator rights, no Windows service). If you move the folder, the entry is repaired at the next start.

## 9. Memory and performance (all off by default)
`AutoCorrect memory ram on` keeps the whole dictionary in RAM (about 3.5 MB for English). `memory scale-down on` shrinks
dictionary caches when system memory use passes the threshold (default 75%, `memory threshold <30-95>`) and restores them
when it drops; your words are never removed. `AutoCorrect resources` (or Settings > Diagnostics) shows live RAM, CPU and
handle use. In the Settings window these take effect when you press **Apply**; CLI changes apply immediately.

## 10. Settings window
Changes are staged until you press **Apply** (Cancel throws them away, *Reset Section* restores one page's defaults,
*Restore Defaults* all of them after a confirmation). Every option shows help when you hover over it (can be switched off in
Settings > Appearance, which also has a light/dark/Windows theme and a text-size slider). If the computer has no OpenGL 2
(some virtual machines and Remote Desktop sessions), the window automatically uses Direct3D (or Windows' software renderer).

## 11. Import, export and backups
- Export/import settings and your words (Settings > Import / Export, or `AutoCorrect export --out bundle.json` / `import --file bundle.json [--apply]`). Import always shows a preview first and takes a backup before applying.
- Optional password encryption uses Argon2id + ChaCha20-Poly1305. The password is never stored and cannot be recovered. The CLI reads it only from standard input: `echo <passphrase> | AutoCorrect export --out bundle.json --password-stdin` (never as an argument, which would show up in process lists).
- Backups are taken automatically before settings changes, imports, updates and every change an AI agent makes. `AutoCorrect backup list|create|restore <id>|delete <id>`; `backup keep-mcp 4` sets how many agent-change backups are kept (default 4). Settings > Backups & Restore has one-click restore.

## 12. Command line, dictionary updates, AI agents, AutoHotkey, diagnostics
- **Command line**: `AutoCorrect --help` lists every command grouped by task; every command has `--json` output. Anything in the Settings window can also be done from the command line: dedicated commands (`toggle`, `packs`, `apps`, `shortcuts`, `memory`, `diagnostics on|off`, ...) or `AutoCorrect config get [name]` / `config set <name> <value>` for any setting (validated first, backup taken).
- **Dictionary updates (optional, the only network use)**: `AutoCorrect update-config --url https://.../manifest.json --key <publisher public key>` then `AutoCorrect update`. `--auto on` checks once a month while you are idle. Updates are signed, verified, additive, applied live and reversible (`update-status`, `update-rollback <lang>`, `update-reset <lang>`). No update source is configured out of the box, so the app never goes online unless you set one up.
- **AI agents**: `AutoCorrect mcp config` prints the configuration for your AI client; see [MCP.md](MCP.md). Off by default; when used, it is limited to your dictionary and every change is backed up.
- **AutoHotkey (optional, off by default)**: Settings > Advanced or `AutoCorrect ahk on`. AutoHotkey v2 scripts can then toggle autocorrect, undo, pause the current app, open Settings or quit through a local pipe only your Windows account can use. See [AUTOHOTKEY.md](AUTOHOTKEY.md).
- **Diagnostics (off by default)**: `AutoCorrect diagnostics on|off|view|clear|export`; never records typed text, passwords or clipboard contents. `AutoCorrect self-test`, `diagnostics view` and `resources` are the first things to run when something seems wrong.
- **Privacy**: no telemetry, no network use by default, nothing you type is stored.
- **Removing it**: turn off "Start with Windows", Exit from the tray, delete the folder.

## 13. Languages and dictionary packs
Every language is made of separate packs, and **every pack is ON by default**. You can switch off a whole
language, or any single pack inside it, without affecting anything else:

| Language | Pack | What it adds | Licence |
|---|---|---|---|
| English | `en-US` | Base dictionary (82,853 words) and 756 curated rules | MIT OR Apache-2.0 |
| English | `en-US-rules` | About 3,000 extra common misspellings | MIT OR Apache-2.0 |
| English | `en-US-tech` | Tech, brand and chat words: never "corrected", and slips of them are fixed (`kubernetse` -> `kubernetes`) | MIT OR Apache-2.0 |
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
