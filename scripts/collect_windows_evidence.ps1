<#
 collect_windows_evidence.ps1 - gathers RAW build and environment evidence for the project engineer.
 It builds the release exe and records command output. It does NOT run the test suite and makes no
 pass/fail judgements: the engineer interprets the files.
 Usage (from the project folder, in PowerShell):   .\scripts\collect_windows_evidence.ps1
 Output: .\evidence\ (many small text files) and .\evidence.zip
 NOTE: this script has not been executed by its author (no Windows machine); if it errors, send the
 error text verbatim - do not rewrite it.
#>
param([string]$Out = "evidence")
$ErrorActionPreference = "Continue"
if (Test-Path $Out) { Remove-Item $Out -Recurse -Force }
New-Item -ItemType Directory -Force -Path $Out | Out-Null

function Save([string]$name, [scriptblock]$block) {
    try { & $block *>&1 | Out-String | Out-File -FilePath (Join-Path $Out $name) -Encoding utf8 }
    catch { "SCRIPT ERROR: $_" | Out-File -FilePath (Join-Path $Out $name) -Encoding utf8 }
}

Save "00_os.txt" {
    [System.Environment]::OSVersion | Format-List
    Get-ComputerInfo -ErrorAction SilentlyContinue | Select-Object WindowsProductName, WindowsVersion, OsBuildNumber, OsArchitecture | Format-List
}
Save "01_toolchain.txt" { rustc --version --verbose; cargo --version; rustup show }
Save "02_git_and_lock.txt" { Get-FileHash Cargo.lock -Algorithm SHA256 | Format-List; Get-Content rust-toolchain.toml }
Save "03_build_release.txt" { cargo build --release }
Save "04_dictionary_hashes.txt" { Get-FileHash "Dictionaries\Languages\*.acpack" -Algorithm SHA256 | Format-Table -AutoSize; Get-ChildItem Dictionaries -Recurse | Select-Object FullName, Length | Format-Table -AutoSize }

$exe = "target\release\AutoCorrect.exe"
if (Test-Path $exe) {
    Save "10_exe_info.txt" { Get-Item $exe | Select-Object FullName, Length, LastWriteTime | Format-List; Get-FileHash $exe -Algorithm SHA256 | Format-List }
    $tmp = Join-Path $env:TEMP ("ac_evidence_" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    Copy-Item -Recurse -Force "Dictionaries" (Join-Path $tmp "Dictionaries")
    Save "11_cli_version.txt"        { & $exe --version }
    Save "12_cli_help.txt"           { & $exe --help }
    Save "13_cli_status.txt"         { & $exe --portable-root $tmp --json status }
    Save "14_cli_resources.txt"      { & $exe --portable-root $tmp --json resources }
    Save "15_cli_optional_packs.txt" { & $exe --portable-root $tmp --json optional-packs list }
    Save "15b_cli_packs.txt" { & $exe --portable-root $tmp --json packs list }
    Save "16_cli_aggressiveness.txt" { & $exe --portable-root $tmp --json aggressiveness }
    Save "17_cli_memory.txt"         { & $exe --portable-root $tmp --json memory status }
    Save "18_cli_update_status.txt"  { & $exe --portable-root $tmp --json update-status }
    Save "19_cli_backup_list.txt"    { & $exe --portable-root $tmp --json backup list }
    $mcpIn = Join-Path $tmp "mcp_in.jsonl"
    @(
        '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}',
        '{"jsonrpc":"2.0","method":"notifications/initialized"}',
        '{"jsonrpc":"2.0","id":2,"method":"tools/list"}',
        '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"autocorrect_check_text","arguments":{"text":"i recieve teh file definately"}}}'
    ) | Set-Content -Path $mcpIn -Encoding ascii
    Save "20_mcp_serve_transcript.txt" { Get-Content $mcpIn | & $exe --portable-root $tmp mcp serve }
    Save "21_mcp_config.txt"         { & $exe --portable-root $tmp mcp config }
    Save "22_tmp_folder_after_run.txt" { Get-ChildItem $tmp -Recurse | Select-Object FullName, Length | Format-Table -AutoSize }
} else {
    "AutoCorrect.exe was not produced; see 03_build_release.txt" | Out-File (Join-Path $Out "10_exe_info.txt")
}
if (Test-Path "evidence.zip") { Remove-Item "evidence.zip" -Force }
Compress-Archive -Path "$Out\*" -DestinationPath "evidence.zip"
Write-Host "Done. Send evidence.zip (and any console error text) back."
