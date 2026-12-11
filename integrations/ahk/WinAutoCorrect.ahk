#Requires AutoHotkey v2.0
; ============================================================================================
; WinAutoCorrect - AutoHotkey v2 library                       SPDX-License-Identifier: MIT OR Apache-2.0
; Part of WinAutoCorrect (https://github.com/unpacman/winautocorrect). See docs\AUTOHOTKEY.md.
;
; Two ways to drive WinAutoCorrect from AutoHotkey:
;   1. Live commands to the RUNNING app over a local named pipe (fast, a few milliseconds):
;        WinAutoCorrect.Toggle(), .Enable(), .Disable(), .Undo(), .PauseApp(), .Status(),
;        .OpenSettings("languages"), .Quit(), .Ping(), .Version(), .Send("raw command")
;      These need the AutoHotkey integration switched ON (off by default):
;        Settings > Advanced > "Let AutoHotkey scripts control WinAutoCorrect", or
;        AutoCorrect.exe ahk on
;   2. Any CLI command (works with the integration on or off; changes reach the running app
;      within about a second):
;        WinAutoCorrect.RunCli("languages", "disable", "hi-Latn")   ; returns the exit code
;        WinAutoCorrect.CliOutput("status", "--json")               ; returns {ExitCode, Output}
;
; Errors are thrown as WinAutoCorrectError with .Code:
;   2 = bad command, 7 = app not reachable (not running / integration off / access denied),
;   8 = the app could not do it (busy, timed out).
; The pipe only accepts the current Windows user. If AutoCorrect runs as administrator,
; your script must run as administrator too.
; Nothing here reads what you type: the protocol has no command for that.
; ============================================================================================

class WinAutoCorrectError extends Error {
    __New(message, code := 8) {
        super.__New(message)
        this.Code := code
    }
}

class WinAutoCorrect {
    ; Full path to AutoCorrect.exe for the CLI helpers. Empty = auto-detect: the release folder
    ; this file ships in (integrations\ahk\..\..), else the running AutoCorrect.exe.
    static Exe := ""
    ; Milliseconds to wait for the running app (pipe busy + reply).
    static TimeoutMs := 2000

    ; ---------------------------------------------------------------- live commands (pipe)
    static Ping() {
        try return this.Send("PING").Has("app")
        catch WinAutoCorrectError
            return false
    }
    static IsAvailable() => this.Ping()
    static Version() => this.Send("VERSION")              ; Map: version, protocol
    static Status() => this.Send("STATUS")                ; Map: enabled, suggestions, app_paused, packs_on, packs_off, version
    static IsEnabled() => this.Status()["enabled"] = "1"
    static Enable() => this.Send("ENABLE")["enabled"] = "1"
    static Disable() => this.Send("DISABLE")["enabled"] = "1"
    static Toggle() => this.Send("TOGGLE")["enabled"] = "1"     ; returns the NEW state
    static Undo() => this.Send("UNDO")
    static PauseApp() => this.Send("PAUSE-APP")            ; Map: app_paused (new state), app
    static OpenSettings(section := "") => this.Send(section = "" ? "SETTINGS" : "SETTINGS " section)
    static Quit() => this.Send("QUIT")

    static PipeName() {
        sid := 0
        if !DllCall("ProcessIdToSessionId", "UInt", DllCall("GetCurrentProcessId", "UInt"), "UInt*", &sid, "Int")
            throw OSError()
        return "\\.\pipe\WinAutoCorrect.AHK." sid
    }

    ; Sends one raw protocol command and returns the reply fields as a Map (all values are strings).
    static Send(command) {
        if (StrLen(command) < 1 || StrLen(command) > 128 || RegExMatch(command, "[^\x20-\x7E]"))
            throw WinAutoCorrectError("command must be 1-128 printable ASCII characters", 2)
        size := StrPut(command, "UTF-8")              ; includes the terminating NUL
        req := Buffer(size)
        StrPut(command, req, "UTF-8")
        out := Buffer(512, 0)
        name := this.PipeName()
        deadline := A_TickCount + this.TimeoutMs
        loop {
            read := 0
            left := Max(1, deadline - A_TickCount)
            ok := DllCall("CallNamedPipeW", "Str", name, "Ptr", req, "UInt", size - 1
                , "Ptr", out, "UInt", out.Size, "UInt*", &read, "UInt", left, "Int")
            if ok
                break
            err := A_LastError
            if ((err = 121 || err = 231) && A_TickCount < deadline) {   ; timeout / busy: retry
                Sleep 5
                continue
            }
            switch err {
                case 2:   throw WinAutoCorrectError("WinAutoCorrect is not running in this session, or its AutoHotkey integration is off (AutoCorrect.exe ahk on).", 7)
                case 5:   throw WinAutoCorrectError("Access denied. If WinAutoCorrect runs as administrator, run this script as administrator too.", 7)
                case 121, 231: throw WinAutoCorrectError("WinAutoCorrect did not answer in time.", 8)
                default:  throw WinAutoCorrectError("Windows error " err " talking to WinAutoCorrect.", 7)
            }
        }
        return this._ParseReply(RTrim(StrGet(out, read, "UTF-8"), "`r`n"))
    }

    static _ParseReply(line) {
        if (line == "OK" || SubStr(line, 1, 3) == "OK ") {
            m := Map()
            for tok in StrSplit(SubStr(line, 4), " ") {
                if (p := InStr(tok, "="))
                    m[SubStr(tok, 1, p - 1)] := SubStr(tok, p + 1)
            }
            return m
        }
        if RegExMatch(line, "^ERR (\d+) ?(.*)$", &mm)
            throw WinAutoCorrectError(mm[2], Integer(mm[1]))
        throw WinAutoCorrectError("unexpected reply: " SubStr(line, 1, 80), 8)
    }

    ; ---------------------------------------------------------------- CLI helpers
    ; Runs AutoCorrect.exe with the given arguments, hidden, and returns its exit code
    ; (0 = success; see AutoCorrect.exe --help). Example: RunCli("packs", "disable", "en-US-msp")
    static RunCli(args*) {
        return RunWait(this._CommandLine(args), , "Hide")
    }

    ; Same as RunCli, and also captures the printed output: returns {ExitCode, Output}.
    static CliOutput(args*) {
        tmp := A_Temp "\WinAutoCorrect_cli_" ProcessExist() "_" A_TickCount "_" Random(1000, 9999) ".txt"
        code := RunWait(A_ComSpec ' /d /s /c "' this._CommandLine(args) ' > "' tmp '" 2>&1"', , "Hide")
        out := ""
        try out := FileRead(tmp, "UTF-8")
        try FileDelete(tmp)
        return {ExitCode: code, Output: RTrim(out, "`r`n")}
    }

    ; Common CLI shortcuts (each returns true on success).
    static SetLanguage(code, on) => this.RunCli("languages", on ? "enable" : "disable", code) = 0
    static SetPack(code, on) => this.RunCli("packs", on ? "enable" : "disable", code) = 0
    static SetAggressiveness(level) => this.RunCli("aggressiveness", level) = 0
    static SetSuggestions(on) => this.RunCli("suggestions", on ? "on" : "off") = 0
    static AddWord(word) => this.RunCli("dict", "add-word", word) = 0

    static ExePath() {
        if (this.Exe != "")
            return this.Exe
        here := A_LineFile "\..\..\..\AutoCorrect.exe"
        if FileExist(here) {
            loop files here
                return A_LoopFileFullPath
        }
        if (pid := ProcessExist("AutoCorrect.exe"))
            return ProcessGetPath(pid)
        throw WinAutoCorrectError("AutoCorrect.exe not found: set WinAutoCorrect.Exe := 'C:\path\to\AutoCorrect.exe'", 7)
    }

    static _CommandLine(args) {
        cmd := '"' this.ExePath() '"'
        for a in args {
            a := String(a)
            ; Every argument is quoted; characters that cmd.exe or the quoting could reinterpret are refused.
            if RegExMatch(a, '["%^\r\n\x00]')
                throw WinAutoCorrectError("argument contains a character that is not allowed: " a, 2)
            cmd .= ' "' a '"'
        }
        return cmd
    }
}
