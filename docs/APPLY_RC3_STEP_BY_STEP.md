# Applying release candidate 3 on your Windows PC - step by step

You will receive ONE file: `WinAutoCorrect-rc3-project.zip` (a complete project folder, not a patch). You replace the old folder with it, so there are no per-file conflicts to resolve.
Everything below is typed in **Windows PowerShell** (Start menu -> type "PowerShell" -> open). Lines starting with `#` are comments; do not type them.

## Step 1 - find your current project folder and back it up
1. Open File Explorer and find the folder that contains `Cargo.toml`, `crates`, `scripts`, `Dictionaries` (it is called `win-autocorrect` unless you renamed it). Remember its full path, for example `D:\Projects\win-autocorrect`.
2. In PowerShell, replace the path below with yours and run it. It makes a full copy next to the original; the original stays untouched:
   ```
   $old = "D:\Projects\win-autocorrect"
   Copy-Item -Recurse -Force $old "$old-rc2-backup"
   ```
3. Check the backup exists: `Test-Path "$old-rc2-backup\Cargo.toml"` must print `True`.

## Step 2 - note what is only on your PC (do not lose it)
These are NOT in the zip and must be carried over if you have them. Check each; skip any that do not exist:
- `update_private*` files or any signing key (never inside the zip) - they stay in the old folder: `Get-ChildItem -Recurse $old -Filter "update_private*"`
- your own settings/personal dictionary if you ran the app from this folder: look for a `Config` or `Data` folder inside `$old` and any `*.json` you created.
- a `.git` folder, if you use Git: `Test-Path "$old\.git"`
- the `target` folder (compiled files) is NOT needed; it will be rebuilt.

## Step 3 - unpack the new version into a NEW folder
1. Save `WinAutoCorrect-rc3-project.zip` somewhere simple, e.g. `D:\Downloads\`.
2. Check the download is intact (compare with the hash I give you in the chat):
   ```
   Get-FileHash "D:\Downloads\WinAutoCorrect-rc3-project.zip" -Algorithm SHA256
   ```
3. Unpack into a new folder (it must not already exist):
   ```
   Expand-Archive "D:\Downloads\WinAutoCorrect-rc3-project.zip" -DestinationPath "D:\Projects\rc3-unpacked"
   ```
   You now have `D:\Projects\rc3-unpacked\win-autocorrect\` containing `Cargo.toml`.

## Step 4 - swap the folders
```
$new = "D:\Projects\rc3-unpacked\win-autocorrect"
Rename-Item $old "$(Split-Path $old -Leaf)-rc2-old"     # e.g. win-autocorrect -> win-autocorrect-rc2-old
Move-Item $new (Split-Path $old -Parent)                   # new folder takes the original name
```
Result: `D:\Projects\win-autocorrect` is rc3; `...-rc2-old` and `...-rc2-backup` are your safety copies. Delete them only after Step 6 passes.
If a command says "Access denied" or "in use": close editors/terminals and the Antigravity agents that have the folder open, then repeat that one command.
If `Rename-Item` complains the name exists, a previous attempt left a folder: look at `Get-ChildItem D:\Projects` and rename the stray one.

## Step 5 - carry over what you noted in Step 2
- Git users: `Copy-Item -Recurse "D:\Projects\win-autocorrect-rc2-old\.git" "D:\Projects\win-autocorrect\.git"`, then `cd D:\Projects\win-autocorrect; git status` shows exactly which files rc3 changed (review it; commit if you are happy).
- Private keys / personal files: copy them back into the same relative place in the new folder. Never commit them. (`scripts\scan_secrets.py` checks for leaks.)
- If you had edited any source file yourself, compare it with `Compare-Object (Get-Content old\file) (Get-Content new\file)`; tell me and I will merge it.

## Step 6 - verify on Windows (this is the first real Windows run of rc3 - paste the result back to me)
Prerequisites: Rust via https://rustup.rs (stable, MSVC) and Python 3. Then:
```
cd D:\Projects\win-autocorrect
powershell -ExecutionPolicy Bypass -File scripts\verify.ps1
```
It writes `verify_logs\SUMMARY.txt` (and one log per step). Paste `SUMMARY.txt` and any failing log into the chat. It runs fmt, clippy, tests, and CLI smoke tests; it sends nothing over the network except cargo downloading crates.
Then build and try the program: `cargo build --release` -> `target\release\AutoCorrect.exe`; follow `docs\WINDOWS_TEST_CHECKLIST.md`.

## Step 7 - add the real Wikipedia RETF data (needs internet; one time)
```
cd D:\Projects\win-autocorrect
python scripts\wikipedia_typos.py fetch
python scripts\wikipedia_typos.py build --retf datasets_optional\en-US-msp\raw\retf.txt --flat datasets_optional\en-US-msp\raw\flat.txt --manifest datasets_optional\en-US-msp\raw\fetch_manifest.json
cargo test -p ac-dictpack --release
```
`fetch` downloads exactly two Wikipedia pages (the only network use, nothing is sent), `build` prints statistics - paste them to me (and any test failure). Then run `python scripts\package_release.py --help` when you want a release zip.

## If something goes wrong
Nothing in the old folders was modified. Delete the new `win-autocorrect` folder and rename `...-rc2-old` back to `win-autocorrect`.
