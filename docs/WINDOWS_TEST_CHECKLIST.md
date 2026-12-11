# Windows 10/11 verification checklist (manual — cannot be run in the Linux build sandbox)

Everything below is **unverified until you run it**. Tick each box and paste any failure (with the app/version) back. Build with `cargo build --release` (MSVC toolchain) and run `scripts\verify.ps1` first; its `SUMMARY.txt` must be all PASS.

Use a throwaway portable folder for testing (copy `AutoCorrect.exe` + `Dictionaries\` to e.g. `C:\ac-test\`).

## A. Lifecycle & tray
- [ ] Double-click `AutoCorrect.exe`: no console window stays open; a tray icon appears (green).
- [ ] Run it again: no second tray icon; a Settings window opens.
- [ ] Right-click tray: all menu items present; "Autocorrect enabled" shows a check.
- [ ] Toggle enabled off → icon turns grey, typing "teh " is NOT corrected; on again → corrected.
- [ ] "Start with Windows" toggles; verify `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\WinAutoCorrect`; move the folder, relaunch → entry repaired.
- [ ] Restart Explorer (`taskkill /f /im explorer.exe` then `explorer`): tray icon reappears.
- [ ] Exit from tray: icon disappears, process gone in Task Manager, typing no longer corrected, no hook left (typing latency normal).
- [ ] Task Manager: idle RAM 15–30 MB, active < 50 MB; CPU ≈ 0 % idle.
- [ ] Launch from a PowerShell prompt: the prompt returns immediately and the app keeps running.

## B. Core correction (Notepad, Word, WordPad, Outlook, Teams, Slack)
- [ ] `teh ` → `the `; `recieve.` → `receive.`; capitalisation preserved (`Teh ` → `The `).
- [ ] Immediate Backspace after a correction restores exactly the typed word + delimiter, and does NOT re-correct (no loop).
- [ ] Type fast (≥ 10 chars/s) incl. mid-word Backspace: no extra/missing characters.
- [ ] Click with the mouse into the middle of a typed word, then press Space: nothing is rewritten.
- [ ] Arrow keys / Home / End / Ctrl+Backspace / Ctrl+V between words: no wrong deletions.
- [ ] Alt-Tab mid-word then back: nothing rewritten.
- [ ] Valid words, `iPhone`, `NASA`, `https://x.com/teh`, `a@b.com`, `C:\temp\teh`, `my_var`, `kal meeting hai`, `bus`, `theke` are untouched.

## C. Layouts & composition (ToUnicodeEx / dead keys)
- [ ] US-International layout: `'` then `e` (é) in a word → that word is NOT autocorrected; the next word is.
- [ ] German/French AZERTY/Hindi (InScript) layouts: normal words correct as expected; no stray characters.
- [ ] AltGr characters (e.g. `€`, `@` on German) do not break the buffer.
- [ ] IME (Japanese/Chinese/Hindi phonetic): composition is never altered.
- [ ] CapsLock + Shift combinations produce correct case.

## D. Security & privacy exclusions
- [ ] Win32 password box (e.g. RunAs / Credential dialog): never corrected.
- [ ] Chrome and Edge password `<input type=password>`: never corrected (UI Automation `IsPassword`). Also check with Chromium accessibility initially off (fresh browser start).
- [ ] Firefox password field; an Electron app login field (e.g. VS Code sign-in, Slack): never corrected.
- [ ] Password managers (Bitwarden, KeePass, 1Password): never corrected.
- [ ] Elevated windows (Run Notepad as Administrator): skipped; no error dialogs.
- [ ] Windows Terminal, cmd, PowerShell, VS Code terminal, IDE editors: conservative/disabled per defaults.
- [ ] Remote Desktop / VM window and a full-screen game/video: skipped.
- [ ] Wireshark/Procmon (or `netstat -ano`): **zero** network connections from the app (except 127.0.0.1 while `mcp start` runs).
- [ ] No file in the portable folder contains typed sentences (inspect `Config`, `Logs`, diagnostics).

## E. Clipboard & replacement safety
- [ ] Copy an image, type/correct text: clipboard still holds the image afterwards.
- [ ] Copy files in Explorer, type/correct: still files. Copy rich text: still intact.
- [ ] With clipboard fallback enabled only for apps that need it: correct text, clipboard restored.
- [ ] Change window focus or type again within the ~ms between decision and replacement: replacement is aborted, text not corrupted.

## F. Hook resilience
- [ ] Heavy CPU load (e.g. build) while typing: no lost/duplicated characters; if the hook is dropped by Windows, "Hook re-installs" in *Diagnostics status…* increments and typing still works.
- [ ] Lock/unlock the PC, sleep/resume, switch user (fast user switching): works afterwards.
- [ ] Mouse hook: typing latency unaffected while moving/clicking rapidly.

## G. Settings, i18n, import/export
- [ ] Settings window opens from tray in < 2 s; closing it returns RAM to idle.
- [ ] Change a setting + Apply: the background process obeys within ~1 s without restart.
- [ ] Import/Export panel: export (with and without password), Preview, Apply; wrong password fails cleanly; unsaved-settings guard works.
- [ ] `hi-IN` Devanagari UI text renders (egui 0.37 fonts) — screenshot if not.
- [ ] `AutoCorrect mcp start --timeout-secs 5` blocks ~5 s and exits 0; Ctrl-C aborts.

## H. Portability & performance
- [ ] Copy the folder to another drive / USB stick: runs, settings preserved, no registry writes unless "Start with Windows" is enabled.
- [ ] `AutoCorrect benchmark --iterations 20000`: p95 decision latency < 5 ms; explicit-rule lookup < 1 ms.
- [ ] 24 h soak: memory flat, no handle/thread growth (Process Explorer).

## I. Offline-first
- [ ] Windows Firewall set to block `AutoCorrect.exe` outbound: everything still works.

## J. Shortcuts, suggestions box, program list (added in the final audit; CI covers them with simulated keys)
- [ ] `Ctrl+Alt+Shift+A` turns autocorrect off and on (tray icon turns grey/green).
- [ ] Type `teh ` then `Ctrl+Alt+Shift+Z`: `teh ` comes back. Type `teh a` then the shortcut: nothing changes.
- [ ] Tray menu > Undo last correction right after a correction: the word comes back in the window you typed in.
- [ ] `AutoCorrect suggestions on`, type `thnk ` in Notepad: a small box under the cursor offers think / thank; `Ctrl+2` writes `thank `. In Chrome/Edge the box may not appear (no caret position): the word must stay as typed.
- [ ] A shortcut used by another program (e.g. set undo to one your other app uses): tray > Diagnostics status lists it; nothing crashes.
- [ ] Settings > App Exclusions: add `notepad.exe`, Apply: no corrections in Notepad, still in WordPad.
- [ ] Settings > Startup: tick "Start automatically", Apply: sign out/in, the app starts. Untick, Apply: it no longer starts.
- [ ] Settings > Appearance: Dark theme and text size 1.5 look right; Cancel reverts.
