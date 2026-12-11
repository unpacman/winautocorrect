#Requires AutoHotkey v2.0
#NoTrayIcon
; CI self-test of the AutoHotkey v2 library against a REAL running AutoCorrect.exe.
; Usage: AutoHotkey64.exe /ErrorStdOut ahk_selftest.ahk <off|on|lib-only> <path\to\AutoCorrect.exe> <portable-root>
; Prints one "RESULT <name> <pass|fail> <detail>" line per check to stdout; exit code = failures.
#Include %A_LineFile%\..\..\..\integrations\ahk\WinAutoCorrect.ahk

mode := A_Args.Length >= 1 ? A_Args[1] : "on"
WinAutoCorrect.Exe := A_Args.Length >= 2 ? A_Args[2] : ""
root := A_Args.Length >= 3 ? A_Args[3] : ""
fails := 0
; Never block on an error dialog (CI has nobody to click it): report and exit.
OnError(Unhandled)
Unhandled(e, mode) {
    global fails
    Out("RESULT uncaught_error fail " e.Message " (line " e.Line ")")
    ExitApp(fails + 100)
}

Out(s) {
    FileAppend(s "`n", "*", "UTF-8")
}
Check(name, cond, detail := "") {
    global fails
    if !cond
        fails += 1
    Out("RESULT " name " " (cond ? "pass" : "fail") " " detail)
}
; Runs fn; returns the WinAutoCorrectError code it throws, or 0 when it does not throw.
ErrCode(fn) {
    try {
        fn()
        return 0
    } catch WinAutoCorrectError as e {
        return e.Code
    } catch Error as e {
        return -1
    }
}
Cli(args*) {
    ; Every CLI call targets the CI portable root, not a folder next to the exe.
    return root = "" ? WinAutoCorrect.RunCli(args*) : WinAutoCorrect.RunCli("--portable-root", root, args*)
}
CliOut(args*) {
    return root = "" ? WinAutoCorrect.CliOutput(args*) : WinAutoCorrect.CliOutput("--portable-root", root, args*)
}

; ---- local validation: never reaches the pipe
Check("lib_rejects_non_ascii", ErrCode(() => WinAutoCorrect.Send("STATUS é")) = 2)
Check("lib_rejects_too_long", ErrCode(() => WinAutoCorrect.Send(StrRepeat("A", 200))) = 2)
Check("lib_rejects_empty", ErrCode(() => WinAutoCorrect.Send("")) = 2)
Check("lib_cli_rejects_percent", ErrCode(() => WinAutoCorrect.RunCli("dict", "add-word", "%PATH%")) = 2)
Check("lib_cli_rejects_quote", ErrCode(() => WinAutoCorrect.RunCli('a" & calc & "')) = 2)
Check("lib_pipe_name", RegExMatch(WinAutoCorrect.PipeName(), "^\\\\\.\\pipe\\WinAutoCorrect\.AHK\.\d+$"), WinAutoCorrect.PipeName())

if (mode = "lib-only")
    ExitApp(fails)

if (mode = "off") {
    ; Integration off (the default): the app runs, but there is no pipe.
    Check("off_ping_false", WinAutoCorrect.Ping() = false)
    Check("off_status_code7", ErrCode(() => WinAutoCorrect.Status()) = 7)
    t := A_TickCount
    ErrCode(() => WinAutoCorrect.Toggle())
    Check("off_fails_fast", A_TickCount - t < 1000, (A_TickCount - t) "ms")
    ; The CLI path keeps working with the integration off.
    Check("off_cli_status_ok", Cli("status") = 0)
    r := CliOut("ahk", "status", "--json")
    Check("off_cli_ahk_status", r.ExitCode = 0 && InStr(r.Output, '"ahk_enabled": false'), StrReplace(r.Output, "`n", " "))
    ExitApp(fails)
}

; ---- mode "on": full API against the running app
Check("on_ping", WinAutoCorrect.Ping())
v := WinAutoCorrect.Version()
Check("on_version", v.Has("version") && v["protocol"] = "1", v.Has("version") ? v["version"] : "")
s := WinAutoCorrect.Status()
Check("on_status_fields", s.Has("enabled") && s.Has("suggestions") && s.Has("app_paused") && s.Has("packs_on") && s.Has("packs_off"))
Check("on_status_enabled_initially", s["enabled"] = "1")
Check("on_disable", WinAutoCorrect.Disable() = false && WinAutoCorrect.IsEnabled() = false)
Check("on_enable", WinAutoCorrect.Enable() = true && WinAutoCorrect.IsEnabled() = true)
a := WinAutoCorrect.Toggle(), b := WinAutoCorrect.Toggle()
Check("on_toggle_twice", a = false && b = true)
Check("on_idempotent_enable", WinAutoCorrect.Enable() = true && WinAutoCorrect.Enable() = true)
; The persisted setting follows the live state (same as the tray menu).
WinAutoCorrect.Disable()
r := CliOut("status", "--json")
Check("on_disable_persisted", InStr(r.Output, '"enabled": false'), "")
WinAutoCorrect.Enable()
r := CliOut("status", "--json")
Check("on_enable_persisted", InStr(r.Output, '"enabled": true'), "")
Check("on_undo", WinAutoCorrect.Undo().Has("undo"))
Check("on_settings_bad_section", ErrCode(() => WinAutoCorrect.OpenSettings("nonsense")) = 2)
Check("on_unknown_verb", ErrCode(() => WinAutoCorrect.Send("RUN calc.exe")) = 2)
Check("on_extra_argument", ErrCode(() => WinAutoCorrect.Send("PING now")) = 2)
Check("on_flag_like_section", ErrCode(() => WinAutoCorrect.Send("SETTINGS --portable-root")) = 2)
Check("on_lowercase_verbs", WinAutoCorrect.Send("ping").Has("app"))
; Still alive after the rejected requests.
Check("on_alive_after_rejections", WinAutoCorrect.Ping())

; ---- CLI helpers together with the live channel (combined use)
Check("on_cli_pack_off", Cli("packs", "disable", "en-US-msp") = 0)
r := CliOut("packs", "list")
Check("on_cli_pack_listed_off", RegExMatch(r.Output, "m)^en-US-msp\s+\[off\]"), "")
Check("on_cli_pack_on", Cli("packs", "enable", "en-US-msp") = 0)
Check("on_cli_language_off_on", Cli("languages", "disable", "hi-Latn") = 0 && Cli("languages", "enable", "hi-Latn") = 0)
Check("on_cli_bad_pack_exit2", Cli("packs", "disable", "no-such-pack") = 2)
r := CliOut("ahk", "status", "--json")
Check("on_cli_ahk_status_reachable", InStr(r.Output, '"running_instance_reachable": true'), StrReplace(r.Output, "`n", " "))
r := CliOut("remote", "status")
Check("on_cli_remote_status", r.ExitCode = 0 && SubStr(r.Output, 1, 3) = "OK ", r.Output)
r := CliOut("remote", "launch-missiles")
Check("on_cli_remote_bad_exit2", r.ExitCode = 2, r.Output)
Sleep 1500
Check("on_alive_after_cli_changes", WinAutoCorrect.Ping() && WinAutoCorrect.IsEnabled())

; ---- latency and stability: 300 sequential round trips
n := 300, okCount := 0
t := A_TickCount
loop n
    okCount += WinAutoCorrect.Ping() ? 1 : 0
ms := A_TickCount - t
Check("on_300_pings", okCount = n, Format("{} ok, {:.2f} ms each", okCount, ms / n))
t := A_TickCount
loop 100
    WinAutoCorrect.Status()
Check("on_100_status_under_2s", A_TickCount - t < 2000, (A_TickCount - t) "ms")

ExitApp(fails)

StrRepeat(s, n) {
    out := ""
    loop n
        out .= s
    return out
}
