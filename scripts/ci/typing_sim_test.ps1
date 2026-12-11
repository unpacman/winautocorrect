# Live test of tools/typing-sim (the random human-like typing tester; its own branch only).
# Runs on a GitHub Windows runner with classic Notepad:
#   A-E  without WinAutoCorrect: the box must end up exactly as intended (proves the typing and
#        every read-back method are faithful), Esc and window-switch stops, clipboard restored.
#   F    with AutoCorrect-TestMode.exe (feature test-mode): corrections must happen and get scored.
#   G    same engine, keys without the test marker: the engine must leave them alone (by design).
# Results: $Work\typing_sim\typing_sim_results.json plus every run's files. Exit 1 on a failure.
param([string]$Sim, [string]$Exe, [string]$Dicts, [string]$Work)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class TS {
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public UIntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public UIntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct U { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public U u; }
  [DllImport("user32.dll")] static extern uint SendInput(uint n, INPUT[] inputs, int size);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  static void Key(ushort vk, bool up) {
    var i = new INPUT[1]; i[0].type = 1; i[0].u.ki.wVk = vk; i[0].u.ki.dwFlags = up ? 2u : 0u;
    SendInput(1, i, Marshal.SizeOf(typeof(INPUT)));
  }
  public static void Press(ushort vk) { Key(vk, false); System.Threading.Thread.Sleep(60); Key(vk, true); System.Threading.Thread.Sleep(30); }
}
"@
$out = Join-Path $Work 'typing_sim'
New-Item -ItemType Directory -Force $out | Out-Null
$results = [ordered]@{}
$failed = 0

function Open-Notepad {
  Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep -Milliseconds 500
  Start-Process notepad.exe | Out-Null
  $np = $null
  for ($i = 0; $i -lt 40 -and -not $np; $i++) { Start-Sleep -Milliseconds 500; $np = Get-Process notepad -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1 }
  if (-not $np) { throw 'notepad window not found' }
  return $np
}
function Focus($h) { [TS]::Press(0x12); [void][TS]::SetForegroundWindow($h); Start-Sleep -Milliseconds 500 }

# Runs the tester against a fresh Notepad. $during runs while it types (e.g. press Esc).
function Run-Sim([string]$name, [string[]]$simArgs, [scriptblock]$during = $null, [int]$timeoutS = 240) {
  $np = Open-Notepad
  Focus $np.MainWindowHandle
  $before = @(Get-ChildItem $out -Filter 'run_*_details.json' | ForEach-Object Name)
  $p = Start-Process $Sim -ArgumentList ($simArgs + @('--countdown', '3', '--yes', '--out', $out)) -NoNewWindow -PassThru `
        -RedirectStandardOutput (Join-Path $out "$name.out.txt") -RedirectStandardError (Join-Path $out "$name.err.txt")
  Start-Sleep -Milliseconds 800
  Focus $np.MainWindowHandle
  if ($during) { & $during $np }
  if (-not $p.WaitForExit($timeoutS * 1000)) { $p.Kill(); throw "$name timed out" }
  $new = Get-ChildItem $out -Filter 'run_*_details.json' | Where-Object { $before -notcontains $_.Name } | Select-Object -First 1
  Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
  if (-not $new) { Get-Content (Join-Path $out "$name.out.txt"), (Join-Path $out "$name.err.txt") -ErrorAction SilentlyContinue; throw "$name wrote no details file (exit $($p.ExitCode))" }
  $stem = $new.FullName -replace '_details\.json$', ''
  $r = [ordered]@{
    exit     = $p.ExitCode
    details  = Get-Content $new.FullName -Raw | ConvertFrom-Json
    intended = Get-Content "${stem}_intended.txt" -Raw
    actual   = if (Test-Path "${stem}_actual.txt") { Get-Content "${stem}_actual.txt" -Raw } else { $null }
    score    = if (Test-Path "${stem}_score.txt") { Get-Content "${stem}_score.txt" -Raw } else { '' }
    stem     = Split-Path $stem -Leaf
  }
  Copy-Item (Join-Path $out "$name.out.txt") (Join-Path $out "$($r.stem)_console.txt") -ErrorAction SilentlyContinue
  return $r
}
function Check([string]$name, [bool]$pass, $info) {
  if (-not $pass) { $script:failed++ }
  $results[$name] = [ordered]@{ pass = $pass; info = $info }
  "{0,-44} pass={1}  {2}" -f $name, $pass, (($info | ConvertTo-Json -Compress -Depth 3) -replace '(.{300}).*', '$1...')
}
function Brief($r) { [ordered]@{ run = $r.stem; exit = $r.exit; stop = $r.details.stop_reason; capture = $r.details.capture_method; target = $r.details.target; keys = "$($r.details.keys_sent)/$($r.details.keys_planned)"; ms = $r.details.typing_ms; chars = ("$($r.intended)").Length } }

Get-Process AutoCorrect -ErrorAction SilentlyContinue | Stop-Process -Force

# A: plain read-back (WM_GETTEXT), 30 s, no engine -> exact
$r = Run-Sim 'A_text' @('--minutes', '0.5', '--seed', '101')
Check 'A_no_engine_text_readback_exact' ($r.exit -eq 0 -and $r.details.stop_reason -eq 'finished' -and $r.actual -ceq $r.intended -and $r.intended.Length -gt 50) (Brief $r)
# determinism: a dry run with the same seed plans the same text
& $Sim --dry-run --minutes 0.5 --seed 101 --out (Join-Path $out 'dry') *> $null
$dry = Get-ChildItem (Join-Path $out 'dry') -Filter '*_intended.txt' | Select-Object -First 1
Check 'A_same_seed_same_text' ((Get-Content $dry.FullName -Raw) -ceq $r.intended) @{ dry = $dry.Name }

# B: UI Automation read-back
$r = Run-Sim 'B_uia' @('--minutes', '0.25', '--seed', '102', '--capture', 'uia')
Check 'B_no_engine_uia_readback_exact' ($r.details.capture_method -eq 'uia' -and $r.actual -ceq $r.intended) (Brief $r)

# C: clipboard read-back, and the user's clipboard must come back
Set-Clipboard -Value 'KEEP-ME-123'
$r = Run-Sim 'C_clip' @('--minutes', '0.25', '--seed', '103', '--capture', 'clipboard')
$clip = Get-Clipboard -Raw
Check 'C_no_engine_clipboard_readback_exact' ($r.details.capture_method -like 'clipboard*' -and $r.actual -ceq $r.intended) (Brief $r)
Check 'C_clipboard_restored' ($clip -ceq 'KEEP-ME-123') @{ clipboard_after = $clip }

# D: Esc stops it early; what was typed so far is still recorded exactly
$r = Run-Sim 'D_esc' @('--minutes', '2', '--seed', '104') { param($np) Start-Sleep -Seconds 10; [TS]::Press(0x1B) }
Check 'D_esc_stops_early_and_files_match' ($r.details.stop_reason -eq 'esc' -and $r.details.typing_ms -lt 30000 -and $r.actual -ceq $r.intended -and $r.intended.Length -gt 10) (Brief $r)

# E: switching to another window stops it at once (no typing into the wrong window)
$r = Run-Sim 'E_focus' @('--minutes', '2', '--seed', '105') {
  param($np)
  Start-Sleep -Seconds 10
  $cm = Start-Process charmap.exe -PassThru
  for ($i = 0; $i -lt 20 -and $cm.MainWindowHandle -eq 0; $i++) { Start-Sleep -Milliseconds 300; $cm.Refresh() }
  Focus $cm.MainWindowHandle   # like the user clicking into another window
  Start-Sleep -Seconds 4
}
Get-Process charmap -ErrorAction SilentlyContinue | Stop-Process -Force
Check 'E_focus_change_stops_and_files_match' ($r.details.stop_reason -eq 'focus_changed' -and $r.details.typing_ms -lt 30000 -and $r.actual -ceq $r.intended) (Brief $r)

# F/G: with the test-mode engine running
$root = Join-Path $Work 'portable_typing_sim'
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item $Exe (Join-Path $root 'AutoCorrect-TestMode.exe') -Force
if (-not (Test-Path (Join-Path $root 'Dictionaries'))) { Copy-Item $Dicts (Join-Path $root 'Dictionaries') -Recurse }
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
Set-ItemProperty -Path $runKey -Name 'WinAutoCorrect' -Value '"C:\elsewhere\AutoCorrect.exe"'
$app = Join-Path $root 'AutoCorrect-TestMode.exe'
& $app --portable-root $root config set startup.start_with_windows true *> (Join-Path $out 'testmode_startup_set.txt')
Start-Process $app -ArgumentList @('--portable-root', $root) | Out-Null
Start-Sleep -Seconds 8
if (-not (Get-Process AutoCorrect-TestMode -ErrorAction SilentlyContinue)) { throw 'test-mode engine did not start' }

$r = Run-Sim 'F_engine' @('--minutes', '1.5', '--seed', '201', '--wpm', '45')
$fixedLine = ($r.score -split "`n" | Where-Object { $_ -match 'fixed to the meant word' } | Select-Object -First 1)
$fixed = if ($fixedLine -match ':\s+(\d+)') { [int]$Matches[1] } else { 0 }
$info = Brief $r
$info.fixed = $fixed
$info.score_head = ($r.score -split "`n" | Select-Object -First 16) -join "`n"
Check 'F_engine_corrects_and_is_scored' ($r.details.stop_reason -eq 'finished' -and $r.actual -cne $r.intended -and $fixed -gt 0) $info

$r = Run-Sim 'G_untagged' @('--minutes', '0.5', '--seed', '202', '--tag', 'none')
Check 'G_untagged_keys_ignored_by_engine' ($r.details.stop_reason -eq 'finished' -and $r.actual -ceq $r.intended) (Brief $r)

$val = (Get-ItemProperty -Path $runKey -Name 'WinAutoCorrect' -ErrorAction SilentlyContinue).WinAutoCorrect
Check 'H_testmode_never_touches_start_with_windows' ("$val" -eq '"C:\elsewhere\AutoCorrect.exe"') @{ run_entry = "$val" }
Remove-ItemProperty -Path $runKey -Name 'WinAutoCorrect' -ErrorAction SilentlyContinue

# Resource use of the tester itself while typing (one more short run, sampled).
$np = Open-Notepad; Focus $np.MainWindowHandle
$p = Start-Process $Sim -ArgumentList @('--minutes', '0.5', '--seed', '301', '--countdown', '3', '--yes', '--out', (Join-Path $out 'res')) -NoNewWindow -PassThru -RedirectStandardOutput (Join-Path $out 'res.out.txt')
Start-Sleep -Milliseconds 800; Focus $np.MainWindowHandle
Start-Sleep -Seconds 15
$pp = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
$cpu1 = $pp.TotalProcessorTime.TotalMilliseconds; Start-Sleep -Seconds 10; $pp.Refresh()
$cpu2 = $pp.TotalProcessorTime.TotalMilliseconds
$res = [ordered]@{ working_set_mb = [math]::Round($pp.WorkingSet64 / 1MB, 1); private_mb = [math]::Round($pp.PrivateMemorySize64 / 1MB, 1); cpu_percent_one_core = [math]::Round(($cpu2 - $cpu1) / 100, 2) }
[void]$p.WaitForExit(60000)
Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
Check 'I_tester_resource_use_small' ($res.working_set_mb -lt 40 -and $res.cpu_percent_one_core -lt 10) $res

Get-Process AutoCorrect-TestMode -ErrorAction SilentlyContinue | Stop-Process -Force
Copy-Item (Join-Path $root 'ci_trace.log') (Join-Path $out 'engine_ci_trace.log') -ErrorAction SilentlyContinue
$results | ConvertTo-Json -Depth 6 | Set-Content (Join-Path $out 'typing_sim_results.json')
if ($failed -gt 0) { Write-Host "$failed typing-sim check(s) failed"; exit 1 }
"ALL PASS"
