#Requires AutoHotkey v2.0
#SingleInstance Force
; Example hotkeys for WinAutoCorrect. Copy what you like into your own script.
; Needs: Settings > Advanced > "Let AutoHotkey scripts control WinAutoCorrect" (or: AutoCorrect.exe ahk on).
; Pick hotkeys that do not clash with WinAutoCorrect's own shortcuts (Settings > Shortcuts).
#Include WinAutoCorrect.ahk

; If this folder is not inside the WinAutoCorrect release folder, say where the exe is:
; WinAutoCorrect.Exe := "C:\Tools\WinAutoCorrect\AutoCorrect.exe"

; Win+F8: turn autocorrect on/off and show the new state.
#F8:: {
    try ToolTip("Autocorrect " (WinAutoCorrect.Toggle() ? "ON" : "OFF")), SetTimer(() => ToolTip(), -1200)
    catch WinAutoCorrectError as e
        MsgBox(e.Message, "WinAutoCorrect", "Icon!")
}

; Win+F9: undo the last correction.
#F9:: {
    try WinAutoCorrect.Undo()
}

; Win+F10: pause/resume autocorrect in the current app only.
#F10:: {
    try {
        r := WinAutoCorrect.PauseApp()
        ToolTip((r["app_paused"] = "1" ? "Paused in " : "Resumed in ") r["app"]), SetTimer(() => ToolTip(), -1500)
    }
}

; Win+F11: switch Hinglish on/off (uses the CLI; works with the integration on or off).
#F11:: {
    static hinglishOn := true
    hinglishOn := !hinglishOn
    ok := WinAutoCorrect.SetLanguage("hi-Latn", hinglishOn)
    ToolTip("Hinglish " (hinglishOn ? "ON" : "OFF") (ok ? "" : " (failed)")), SetTimer(() => ToolTip(), -1200)
}

; Win+F12: open the Languages page of Settings.
#F12:: {
    try WinAutoCorrect.OpenSettings("languages")
}

; Turn autocorrect off while a specific program is active, and back on afterwards.
; (WinAutoCorrect also has per-app exclusions in Settings; this shows a script-driven variant.)
; SetTimer(WatchGame, 1000)
; WatchGame() {
;     static wasOff := false
;     inGame := WinActive("ahk_exe mygame.exe")
;     if (inGame && !wasOff)
;         try WinAutoCorrect.Disable(), wasOff := true
;     else if (!inGame && wasOff)
;         try WinAutoCorrect.Enable(), wasOff := false
; }
