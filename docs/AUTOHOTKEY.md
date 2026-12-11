# AutoHotkey integration (optional, off by default)

WinAutoCorrect can be driven from [AutoHotkey v2](https://www.autohotkey.com/) scripts. This is an extra layer on top of
the normal app: it is **off by default**, it is switched on and off on its own, and it changes nothing about how
WinAutoCorrect works when it is off. There is no separate "AHK version" of the program: the same `AutoCorrect.exe` is used.

## What you get

| Way | Needs the switch on? | Speed | What it can do |
|---|---|---|---|
| **Live commands** to the running app (local named pipe) | yes | a few milliseconds | turn autocorrect on/off/toggle, undo the last correction, pause or resume the current app, open Settings (any page), status, version, quit |
| **Command line** (`AutoCorrect.exe <command>`) | no | 50-300 ms (starts a process) | everything the CLI can do: languages, packs, aggressiveness, your words and rules, backups, export/import... The running app picks up the change within about a second |

The sample library [`integrations/ahk/WinAutoCorrect.ahk`](../integrations/ahk/WinAutoCorrect.ahk) wraps both, and
[`integrations/ahk/Examples.ahk`](../integrations/ahk/Examples.ahk) has ready-made hotkeys.

## Switching it on and off

* Settings > **Advanced** > *AutoHotkey integration* > "Let AutoHotkey scripts control WinAutoCorrect", then **Apply**, or
* `AutoCorrect.exe ahk on` / `AutoCorrect.exe ahk off`, and `AutoCorrect.exe ahk status` to check.

The running app starts or stops the channel within about a second; no restart is needed. In `settings.json` the switch is
`"integrations": { "ahk_enabled": false }`.

## Quick start

1. Install AutoHotkey v2 (from autohotkey.com). WinAutoCorrect does not ship or install it.
2. Turn the integration on (above).
3. Double-click `integrations\ahk\Examples.ahk` in the WinAutoCorrect folder, or put this in your own script:

```autohotkey
#Requires AutoHotkey v2.0
#Include C:\Tools\WinAutoCorrect\integrations\ahk\WinAutoCorrect.ahk   ; adjust the path

#F8::WinAutoCorrect.Toggle()               ; Win+F8: autocorrect on/off
#F9::WinAutoCorrect.Undo()                 ; Win+F9: undo the last correction
#F11::WinAutoCorrect.SetLanguage("hi-Latn", false)   ; Hinglish off (CLI; works with the switch off too)
```

## Library reference (`WinAutoCorrect.ahk`)

Live commands (switch on): `Ping()` (true/false, never throws), `IsAvailable()`, `Status()` (Map: `enabled`, `suggestions`,
`app_paused`, `packs_on`, `packs_off`, `version`), `IsEnabled()`, `Enable()`, `Disable()`, `Toggle()` (each returns the new
state), `Undo()`, `PauseApp()` (Map: `app_paused`, `app`), `OpenSettings(section := "")`, `Version()`, `Quit()`, and
`Send(rawCommand)` for the protocol below.

Command line (switch not needed): `RunCli(args*)` returns the exit code; `CliOutput(args*)` returns `{ExitCode, Output}`;
shortcuts `SetLanguage(code, on)`, `SetPack(code, on)`, `SetAggressiveness(level)`, `SetSuggestions(on)`, `AddWord(word)`.
The library finds `AutoCorrect.exe` in the release folder it ships in, or the running copy; otherwise set
`WinAutoCorrect.Exe := "C:\path\to\AutoCorrect.exe"`.

Errors are thrown as `WinAutoCorrectError` with `.Code`: **2** bad command or argument, **7** app not reachable (not running,
switch off, or access denied), **8** the app could not do it (busy or timed out). `WinAutoCorrect.TimeoutMs` (default 2000)
sets how long to wait.

## Protocol (for other languages and tools)

* Pipe: `\\.\pipe\WinAutoCorrect.AHK.<session id>` (the Windows session id of the signed-in user; `AutoCorrect ahk status`
  prints it). Message mode. One request per connection, then the app replies and the client closes.
* Request: one line of printable ASCII, at most 128 bytes, `VERB [ARGUMENT]`, verbs case-insensitive.
* Reply: one line, at most 512 bytes: `OK key=value ...` (values use only `A-Z a-z 0-9 . _ -`) or `ERR <code> <message>`.

| Verb | Reply fields | Notes |
|---|---|---|
| `PING` | `app=WinAutoCorrect` | |
| `VERSION` | `version`, `protocol` (=1) | |
| `STATUS` | `enabled`, `suggestions`, `app_paused`, `packs_on`, `packs_off`, `version` | `app_paused` is for the app that has the keyboard focus |
| `ENABLE` / `ON`, `DISABLE` / `OFF`, `TOGGLE` | `enabled` | same as the tray item; saved to settings |
| `UNDO` | `undo=requested` | same as the undo hotkey |
| `PAUSE-APP` | `app_paused`, `app` | toggles a pause for the focused app until WinAutoCorrect restarts |
| `SETTINGS [section]` | `settings=opened` | sections as in `AutoCorrect settings --section`; only one window at a time |
| `QUIT` / `EXIT` | `quit=1` | same as tray > Exit |

Any tool that can open a named pipe works, for example the command line: `AutoCorrect.exe remote toggle` (exit codes
0 / 2 / 7 / 8 as above), or PowerShell with `System.IO.Pipes.NamedPipeClientStream`.

## Security and privacy

* **Off by default.** With the switch off nothing of the integration runs: no pipe, no thread, no extra memory, and the app
  behaves exactly as before.
* **No network.** It is a local named pipe that refuses remote clients (`PIPE_REJECT_REMOTE_CLIENTS`). There is no TCP/UDP port.
* **Your Windows account only.** The pipe's access list grants only the user who started WinAutoCorrect. If WinAutoCorrect
  runs as administrator, the pipe gets a High integrity label, so only scripts that also run as administrator can use it
  (a normal-rights program cannot steer an elevated app).
* **No typed text, ever.** No command reads keystrokes, the correction buffer or the clipboard; replies carry only on/off
  states, counts, the version and the focused app's file name (`PAUSE-APP`).
* **Strict input.** Unknown commands, extra arguments, non-ASCII or control characters and requests over 128 bytes are
  rejected with `ERR 2`. A section name can never look like a command-line flag.
* **Bounded.** One request at a time, 2-second timeouts (a client that connects and says nothing is dropped), fixed small
  buffers. Requests are executed by the same loop that handles tray-menu clicks, one by one.
* **Squatting.** The app creates the pipe with `FILE_FLAG_FIRST_PIPE_INSTANCE`; if the name is already taken (for example
  by a second portable copy in the same session) the channel stays off for that copy (it retries every 30 s) and everything
  else keeps working. Opt-in diagnostics log `AHK_STARTED`, `AHK_STOPPED` and `AHK_START_FAILED`.
* What a script *can* do is what you could do from the tray or the command line. Only run AutoHotkey scripts you trust.

## Resource use (measured on GitHub's Windows Server runner, 2026-12-11, `scripts/ci/ahk_test.ps1`)

| | Integration off (default) | Integration on, idle |
|---|---|---|
| Threads named by the app | main, ac-platform-host, ac-pipeline-worker | the same + `ac-ahk-pipe` |
| Idle CPU over 10 s | 0 ms | 0 ms (the pipe thread sleeps in the kernel; no polling) |
| Private memory | 2.68 MB | 3.04 MB |
| Handles | 182 | about +3 (pipe, two events) |

Round trip: 0.16 ms per `PING` from AutoHotkey (300 in a row); 1000 `STATUS` calls changed neither handles nor memory; 200
concurrent calls from 4 clients were all answered. After switching it off, the `ac-ahk-pipe` thread and the pipe are gone.

## Limits

* One channel per Windows session: the first WinAutoCorrect copy that turns it on owns it.
* `PAUSE-APP` pauses are not saved; use Settings > App exclusions for a permanent per-app rule.
* AutoHotkey v1 is not supported by the sample library (the protocol itself works from any language).
