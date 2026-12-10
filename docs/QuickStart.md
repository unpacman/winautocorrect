# WinAutoCorrect — QuickStart Guide

## 1. Extract & Launch (Zero Installation)
1. Extract the `WinAutoCorrect` folder to any writable directory (e.g., `C:\Tools\WinAutoCorrect\`).
2. Double-click `AutoCorrect.exe`. All settings, user dictionaries, backups, and exports stay inside subfolders right next to `AutoCorrect.exe`.

## 2. First-Run Startup Choice
- On first launch, WinAutoCorrect asks whether you want it to start automatically when you sign in to Windows (opt-in, uses standard HKCU `Run` without admin rights or Windows services).
- If you later move the portable folder, WinAutoCorrect detects the relocation and repairs the startup path automatically.

## 3. Enable & Test Autocorrection
- Autocorrection runs silently at word boundaries (Space, Tab, Enter, punctuation) with **suggestions off by default**.
- Press **Backspace** immediately after any automatic correction to restore the exact original word without triggering a re-correction loop.

## 4. Add a Custom Rule or Test in the Correction Laboratory
1. Open Settings (left-click or right-click the system tray icon -> **Open Settings**).
2. Navigate to **Dictionary & Lab**.
3. Type or paste sample text in the **Correction Laboratory** to inspect diffs, confidence scores, and why specific words were corrected or skipped.
4. Add custom words or rules, then click **Apply**.

## 5. Disable vs. Pause vs. Exit
- **Disable Autocorrection:** Pauses input processing while keeping the tray icon available.
- **Pause in Current App:** Temporarily pauses correction for the active application only.
- **Exit:** Cleanly releases the keyboard hook, worker threads, queues, GUI, tray icon, and any active MCP listener with zero lingering background processes.

## Common Troubleshooting
- **Not correcting in VS Code, terminals, games, or password fields?** Password managers and password fields are *always* excluded for security; IDEs, terminals, and fullscreen games are disabled by default (configurable under **App Exclusions**).
- **Not correcting in an Administrator window?** WinAutoCorrect runs without admin elevation by default and respects Windows UAC boundaries.
- **Folder is read-only?** Portable mode never silently writes to `AppData`; move the folder to a writable location and run `AutoCorrect.exe self-test`.
