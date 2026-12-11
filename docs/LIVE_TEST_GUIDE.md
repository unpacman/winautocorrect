# Final live test (you run this on your Windows PC; send me the results)

Use the release folder I give you. Do the steps in order; write PASS/FAIL and one line of what you saw. Send me the filled list and the files named in section 6.

## 1. Start
1. Unzip to `C:\ac-live-test\`. Double-click `AutoCorrect.exe`. (a) No console window stays open. (b) A green tray icon appears. (c) Launch it again: still ONE tray icon, and a Settings window opens (close it).
2. Task Manager -> Details -> AutoCorrect.exe: note *Memory (private working set)* at idle (target 15-30 MB).

## 2. Core behaviour (Notepad)
Type each followed by a space: `teh` -> the; `recieve` -> receive; `definately` -> definitely; `dont` -> don't; `Teh` -> The.
Press Backspace right after a correction: the original returns and is NOT corrected again. Type `kya haal hai bhai` and `nahi pata yaar`: nothing changes.
Type `https://example.com/teh`, `a@b.com`, `C:\temp\teh`, `my_var`, `iPhone`, `NASA`: nothing changes.
Click the mouse into the middle of a typed word, then press Space: nothing is rewritten.

## 3. Safety exclusions
Open a password box (e.g. Windows credential/Run-as dialog; the password field of Chrome, Edge and Firefox login pages): type `teh ` - must NOT change. Run Notepad as administrator, type `teh `: must not change and no error appears. Windows Terminal and VS Code terminal: no changes.

## 4. Settings window, tooltips, new features
Tray -> Open Settings: opens in <2 s. Hover over every control: each shows a tooltip. Hindi UI (if available): does Devanagari text show as letters (not boxes)?
Languages: English and Hinglish, each with its packs listed underneath and ticked (on). Untick `en-US-rules`, Apply, type `allways ` in Notepad: it stays. Tick it again, Apply: `allways ` becomes `always `. Backups & Restore: *Create backup now*, change a setting, Apply, then Restore the backup (two clicks). Learning & Personal Dictionary: add `Zorblax`, then type it: unchanged.
Advanced: tick *Keep the entire dictionary in RAM*, press Apply; Diagnostics shows the cache grow (~3.5 MB for English). Untick, Apply.

## 5. AI agent (optional but please try one)
Run `AutoCorrect.exe mcp config`, add it to your AI client, then ask the agent: *"What can you do with WinAutoCorrect?"* and *"Add the word Zorblax to my dictionary."* Check Backups & Restore now shows a backup labelled `mcp:autocorrect_add_words`; restore it and confirm the word is gone.

## 6. Send me
* The filled PASS/FAIL list; screenshots only of anything that FAILED.
* Output of: `AutoCorrect.exe --json status`, `AutoCorrect.exe --json resources`, and the contents of the `Diagnostics\` folder if it exists.
* Idle RAM number from step 1, and RAM after enabling full-RAM mode.
