# P3 - Windows build and raw evidence (paste below the line into Antigravity on the Windows 10/11 PC; project folder open)

---

You are the local build partner for the Rust project **WinAutoCorrect**. The project engineer has only compiled this for a Windows target on Linux and has never seen it run on Windows. Your job is to **build it and collect raw evidence**. The engineer does all analysis and testing. Do NOT run `cargo test` or any test script, do NOT "fix" code, and do NOT judge results as pass/fail.

## Prerequisites to check and report (do not install silently)
Windows version/build, Rust (`rustc --version`, needs 1.95 or newer), "Visual Studio Build Tools" with the C++ workload and a Windows SDK (needed for `ring`/MSVC). If something is missing, STOP and list what is missing and how you would install it; ask me before installing.

## Steps
1. From the project folder run: `powershell -ExecutionPolicy Bypass -File .\scripts\collect_windows_evidence.ps1`
   (This builds the release exe and records raw output. It does not run tests.)
2. If the script itself errors, copy the error text verbatim; do not rewrite the script. If `cargo build --release` fails, keep the COMPLETE compiler output (do not trim) and also run `cargo build --release 2>&1 | Select-String -Pattern "error" -Context 3,6` and include that extract.
3. Additionally, collect (save as text files inside the `evidence` folder before it is zipped; re-run the zip command from the script's last lines if needed):
   * `30_dumpbin_or_peinfo.txt`: the list of DLLs the exe imports (use `dumpbin /dependents target\release\AutoCorrect.exe` if available, else say it is not available).
   * `31_exe_sizes.txt`: size in bytes of `target\release\AutoCorrect.exe` and of the Dictionaries folder.
   * `32_installed_fonts_check.txt`: whether these files exist: `%WINDIR%\Fonts\Nirmala.ttf`, `%WINDIR%\Fonts\Nirmala.ttc`, `%WINDIR%\Fonts\segoeui.ttf`.
4. Do NOT start the background app or open the Settings window; the engineer will give the live-test instructions separately after analysing your evidence.

## Self-checks (completeness only)
Confirm in the report: `evidence.zip` exists, lists N files, and none is empty (list any empty ones); the build step output file ends with either `Finished` or an error (quote the last 5 lines).

## Output
Send `evidence.zip` and paste `report.md`: 1. Environment (Windows version, rustc, VS Build Tools version). 2. Exact commands run. 3. The last 15 lines of `03_build_release.txt`. 4. File table of the evidence folder (name | bytes). 5. Any console errors verbatim. 6. Anything unexpected you noticed (without interpretation). 7. What you could not do and why.
