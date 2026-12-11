# Install, build and set up (sequential)

## A. If you received the portable zip (`WinAutoCorrect-<ver>-portable.zip`)
1. Unzip anywhere you like (a USB stick works). Keep the folder structure: `AutoCorrect.exe`, `Dictionaries\`, `LICENSES\`, `docs\`.
2. Double-click `AutoCorrect.exe`. A tray icon appears (green = on). If SmartScreen warns, choose *More info -> Run anyway* (the exe is unsigned).
3. Right-click the tray icon -> *Open Settings...* to configure; `AutoCorrect.exe --help` lists every command.
4. Optional: tray -> *Start with Windows* (per-user, no admin rights).
5. All English and Hinglish dictionary packs are on by default. To see them or switch any off: `AutoCorrect.exe packs list` / `packs disable <code>` (or Settings -> Languages).

## B. Build from source (maintainers)
Prerequisites: Windows 10 1607+/11; Rust 1.95+ via rustup (`rustup default stable`); Visual Studio Build Tools with the **Desktop development with C++** workload and a Windows SDK; Python 3.10+.
```
git clone <repo> && cd win-autocorrect
python scripts/build_dictpacks.py                 # deterministic; rebuilds Dictionaries\Languages\*.acpack
cargo build --release                             # -> target\release\AutoCorrect.exe
python scripts/package_release.py --exe target\release\AutoCorrect.exe --version 0.1.0   # -> dist\WinAutoCorrect-0.1.0-portable(.zip)
```
Quality gate before releasing: `scripts\verify.ps1` (fmt, check, test, clippy, release dictionary gate, CLI smoke) and `python -m unittest scripts/tests/test_package.py scripts/tests/test_ingest.py`.

## C. Data refresh (maintainers, needs internet)
Follow `docs/agent_prompts/README.md` (P1 -> P2) to ingest Aksharantar + IndicCorp v2 and (separately) `scripts/wikipedia_typos.py fetch` + `build` for the optional Wikipedia pack, then rebuild packs and re-run the gate.

## D. First-run verification (2 minutes)
`AutoCorrect.exe status` -> shows languages en-US and hi-Latn. In Notepad type `teh ` -> `the `; press Backspace -> `teh ` returns. Then follow `docs/LIVE_TEST_GUIDE.md`.

## E. Layout of the portable folder
```
AutoCorrect.exe  START_HERE.txt  README.md  SHA256SUMS.txt
Config\ Backups\ Diagnostics\ Exports\     (created on first run, next to the exe)
Dictionaries\Languages\*.acpack   en-US, en-US-rules, en-US-tech, en-US-med, hi-Latn, hi-Latn-ext (all on by default)
Dictionaries\Optional\*.acpack    en-US-msp (CC BY-SA), hi-Latn-ambig (all on by default)
Dictionaries\Updates\                                signed updates (created only if you update)
LICENSES\   docs\
```
Uninstall: delete the folder (and, if you enabled it, untick *Start with Windows* first). No registry entries otherwise.
