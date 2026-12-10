<#
  Milestone 1 compile/test gate for WinAutoCorrect (Windows PowerShell 5.1 or PowerShell 7).

  Usage (from the repository root, i.e. the folder containing Cargo.toml):
      powershell -ExecutionPolicy Bypass -File scripts\verify.ps1
      powershell -ExecutionPolicy Bypass -File scripts\verify.ps1 -SkipClippy

  Behaviour:
    * Runs every step even if an earlier one fails (so you get ALL errors in one pass).
    * Each step's full stdout+stderr goes to verify_logs\<NN>_<name>.log.
    * Prints a PASS/FAIL table and writes verify_logs\SUMMARY.txt (paste this + failing logs back).
    * Never touches your real portable folders: CLI smoke tests use a temp --portable-root.
    * Sends nothing over the network except what cargo itself does to fetch crates.
#>
param(
    [switch]$SkipClippy,
    [switch]$SkipSmoke
)

$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$logDir = Join-Path $root 'verify_logs'
if (Test-Path $logDir) { Remove-Item $logDir -Recurse -Force }
New-Item -ItemType Directory -Path $logDir | Out-Null

$results = New-Object System.Collections.ArrayList
$script:n = 0

function Resolve-Exe([string]$name) {
    $c = Get-Command $name -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($c) { return $c.Source } else { return $null }
}

function Run-Step([string]$name, [string]$exe, [string]$argLine) {
    $script:n++
    $id = '{0:D2}_{1}' -f $script:n, $name
    $log = Join-Path $logDir "$id.log"
    $out = Join-Path $logDir "$id.out.tmp"
    $err = Join-Path $logDir "$id.err.tmp"
    Write-Host ("[{0}] {1} {2}" -f $id, (Split-Path $exe -Leaf), $argLine) -ForegroundColor Cyan
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = Start-Process -FilePath $exe -ArgumentList $argLine -NoNewWindow -Wait -PassThru `
         -RedirectStandardOutput $out -RedirectStandardError $err -WorkingDirectory $root
    $sw.Stop()
    $code = $p.ExitCode
    ("# cmd: {0} {1}`r`n# exit: {2}`r`n# secs: {3:N1}`r`n`r`n--- stdout ---" -f $exe, $argLine, $code, $sw.Elapsed.TotalSeconds) | Set-Content $log -Encoding UTF8
    Get-Content $out -ErrorAction SilentlyContinue | Add-Content $log -Encoding UTF8
    "--- stderr ---" | Add-Content $log -Encoding UTF8
    Get-Content $err -ErrorAction SilentlyContinue | Add-Content $log -Encoding UTF8
    Remove-Item $out, $err -ErrorAction SilentlyContinue
    $status = if ($code -eq 0) { 'PASS' } else { 'FAIL' }
    $col = if ($code -eq 0) { 'Green' } else { 'Red' }
    Write-Host ("      -> {0} (exit {1}, {2:N1}s)" -f $status, $code, $sw.Elapsed.TotalSeconds) -ForegroundColor $col
    [void]$results.Add([pscustomobject]@{ Step = $id; Status = $status; Exit = $code; Secs = [math]::Round($sw.Elapsed.TotalSeconds, 1) })
    return $code
}

function Sha([string]$path) {
    if (Test-Path $path) { return (Get-FileHash -Algorithm SHA256 $path).Hash.ToLower() } else { return 'MISSING' }
}

$cargo = Resolve-Exe 'cargo'
$rustc = Resolve-Exe 'rustc'
if (-not $cargo -or -not $rustc) {
    Write-Host "cargo/rustc not found on PATH. Install Rust from https://rustup.rs (default MSVC toolchain), reopen the terminal, and rerun." -ForegroundColor Red
    exit 10
}

# 00: environment record (no secrets; no env dump)
$envLog = Join-Path $logDir '00_environment.log'
@(
    "date: $(Get-Date -Format s)",
    "os: $([System.Environment]::OSVersion.VersionString)",
    "rustc: $(& $rustc --version)",
    "cargo: $(& $cargo --version)",
    "host: $((& $rustc -vV | Select-String '^host:').ToString())"
) | Set-Content $envLog -Encoding UTF8
Get-Content $envLog | ForEach-Object { Write-Host $_ }

# 01: dictionary pack rebuild must be byte-identical to the shipped packs (determinism check)
$py = Resolve-Exe 'python'
$pyArgs = 'scripts\build_dictpacks.py'
if (-not $py) { $py = Resolve-Exe 'py'; $pyArgs = '-3 scripts\build_dictpacks.py' }
if ($py) {
    $packs = @('Dictionaries\Languages\en-US.acpack', 'Dictionaries\Languages\hi-Latn.acpack')
    $before = @{}; foreach ($p in $packs) { $before[$p] = Sha (Join-Path $root $p) }
    [void](Run-Step 'dictpack_rebuild' $py $pyArgs)
    $same = $true
    $cmp = @()
    foreach ($p in $packs) {
        $after = Sha (Join-Path $root $p)
        $ok = ($before[$p] -eq $after)
        if (-not $ok) { $same = $false }
        $cmp += ("{0}: before={1} after={2} identical={3}" -f $p, $before[$p], $after, $ok)
    }
    $cmp | Add-Content (Join-Path $logDir '01_dictpack_rebuild.log') -Encoding UTF8
    $st = if ($same) { 'PASS' } else { 'FAIL' }
    [void]$results.Add([pscustomobject]@{ Step = '01b_dictpack_identical'; Status = $st; Exit = [int](-not $same); Secs = 0 })
    Write-Host "      -> pack determinism: $st" -ForegroundColor $(if ($same) { 'Green' } else { 'Red' })
} else {
    Write-Host "python not found; skipping dictpack rebuild check (optional)." -ForegroundColor Yellow
}

# 02..: Rust gates
[void](Run-Step 'fmt_check'  $cargo 'fmt --all -- --check')
$checkCode = Run-Step 'cargo_check' $cargo 'check --workspace --all-targets'
if ($checkCode -eq 0) {
    [void](Run-Step 'cargo_test' $cargo 'test --workspace --no-fail-fast')
    # Full-strength dictionary gate (all valid words, accuracy samples): needs an optimised build.
    [void](Run-Step 'pack_gate_release' $cargo 'test -p ac-dictpack --test shipped_packs --release')
    if (-not $SkipClippy) {
        [void](Run-Step 'cargo_clippy' $cargo 'clippy --workspace --all-targets -- -D warnings')
    }
} else {
    Write-Host "cargo check failed: skipping test/clippy/smoke (they cannot run until it compiles)." -ForegroundColor Yellow
}

# CLI smoke tests against a throwaway portable root
if ((-not $SkipSmoke) -and ($checkCode -eq 0)) {
    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("ac_smoke_" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    # give the temp root the shipped language packs so mounted-pack paths are exercised
    $dst = Join-Path $tmp 'Dictionaries\Languages'
    New-Item -ItemType Directory -Path $dst -Force | Out-Null
    Copy-Item (Join-Path $root 'Dictionaries\Languages\*.acpack') $dst
    $base = "run -p ac-app -- --portable-root `"$tmp`""
    [void](Run-Step 'smoke_status'    $cargo "$base status --json")
    [void](Run-Step 'smoke_self_test' $cargo "$base self-test --json")
    [void](Run-Step 'smoke_lab'       $cargo "$base lab `"THis is teh recieve test. Kal meeting hai, bahot theke ka kaam hai.`" --json")
    # BUG-10 regression: `mcp start` must block (here ~1 s) and then exit 0 instead of returning instantly
    [void](Run-Step 'smoke_mcp_start_timeout' $cargo "$base mcp start --timeout-secs 1 --json")
    # Unknown settings section must be rejected (exit 2) WITHOUT opening a window
    $code = Run-Step 'smoke_settings_bad_section' $cargo "$base settings --section bogus"
    if ($code -eq 2) { $results[$results.Count - 1].Status = 'PASS'; $results[$results.Count - 1].Exit = 0 }
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

# Summary
$sum = Join-Path $logDir 'SUMMARY.txt'
$results | Format-Table -AutoSize | Out-String | Set-Content $sum -Encoding UTF8
Get-Content $envLog | Add-Content $sum -Encoding UTF8
Write-Host ""
Write-Host "================ SUMMARY ================"
$results | Format-Table -AutoSize
$failed = @($results | Where-Object { $_.Status -eq 'FAIL' })
Write-Host "Logs: $logDir   (paste SUMMARY.txt plus the logs of any FAIL steps)"
if ($failed.Count -gt 0) { exit 1 } else { exit 0 }
