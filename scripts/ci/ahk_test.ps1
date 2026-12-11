# Live Windows test of the optional AutoHotkey integration against the REAL AutoCorrect.exe
# (built with --features ci-inject so injected test keystrokes reach the hook) and a REAL
# AutoHotkey v2 interpreter. Covers: off by default (no pipe, no thread), live switching on/off,
# rapid toggling, the full AHK library, typing regression with the integration off and on,
# pipe-driven disable/enable/undo/pause in a real window, Settings launch, hostile clients,
# a non-elevated client against the elevated app, a second instance, quit, cold start with the
# setting on, and resource use (threads, handles, RAM, idle CPU, leak check over 1000 calls).
# Writes $Work\ahk\ahk_results.json. Every check is recorded; nothing is skipped silently.
param([string]$Exe, [string]$Dicts, [string]$Work, [string]$Ahk)
$ErrorActionPreference = 'Continue'
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public static class AThr {
  [DllImport("kernel32.dll", SetLastError=true)] public static extern IntPtr OpenThread(uint access, bool inherit, uint tid);
  [DllImport("kernel32.dll")] public static extern int GetThreadDescription(IntPtr h, out IntPtr desc);
  [DllImport("kernel32.dll")] public static extern IntPtr LocalFree(IntPtr p);
  [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
  public static string Name(uint tid) {
    IntPtr h = OpenThread(0x0800, false, tid); if (h == IntPtr.Zero) return null;
    try { IntPtr d; if (GetThreadDescription(h, out d) < 0) return null; string s = Marshal.PtrToStringUni(d); LocalFree(d); return s; }
    finally { CloseHandle(h); }
  }
}
public static class AKb { [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte sc, uint fl, UIntPtr ex);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); }
"@
$TAG = [UIntPtr]0xC11E57
$W = Join-Path $Work 'ahk'
New-Item -ItemType Directory -Force $W | Out-Null
$root = Join-Path $W 'portable'
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item $Exe (Join-Path $root 'AutoCorrect.exe')
Copy-Item $Dicts (Join-Path $root 'Dictionaries') -Recurse
$app = Join-Path $root 'AutoCorrect.exe'
$sid = (Get-Process -Id $PID).SessionId
$pipeShort = "WinAutoCorrect.AHK.$sid"
$Results = [ordered]@{ pipe = "\\.\pipe\$pipeShort"; elevated = ((whoami /groups) -match 'S-1-16-12288').Count -gt 0 }   # elevated = token has the High Mandatory Level

function Rec([string]$name, $pass, $detail = '') { $Results[$name] = [ordered]@{ pass = [bool]$pass; detail = "$detail" }; Write-Host ("{0,-48} {1}  {2}" -f $name, ($(if ($pass) { 'PASS' } else { 'FAIL' })), $detail) }
function Info([string]$name, $value) { $Results[$name] = $value; Write-Host ("{0,-48} {1}" -f $name, ($value | ConvertTo-Json -Compress -Depth 4)) }
# Threads of the app named ac-ahk-pipe (Rust names its threads with SetThreadDescription).
function PipeThreads($p) { @((Get-Process -Id $p.Id).Threads | Where-Object { [AThr]::Name([uint32]$_.Id) -eq 'ac-ahk-pipe' }).Count }
function ThreadNames($p) { (@((Get-Process -Id $p.Id).Threads | ForEach-Object { [AThr]::Name([uint32]$_.Id) }) | Where-Object { $_ }) -join ',' }
function PipeExists { [bool]([System.IO.Directory]::GetFiles('\\.\pipe\') | Where-Object { $_ -like "*\$pipeShort" }) }
# NB: not named 'Cli': PowerShell's alias cli (Clear-Item) takes precedence over a function of that name.
function Wac { $o = & $app --portable-root $root @args 2>&1 | Out-String; [pscustomobject]@{ Code = $LASTEXITCODE; Out = $o.Trim() } }
function Main { Get-Process AutoCorrect -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $app } | Sort-Object StartTime | Select-Object -First 1 }
function Snap($p, [int]$cpuWindowSec = 10) {
  $p = Get-Process -Id $p.Id; $c0 = $p.TotalProcessorTime.TotalMilliseconds
  Start-Sleep -Seconds $cpuWindowSec
  $p = Get-Process -Id $p.Id
  [ordered]@{ threads = $p.Threads.Count; handles = $p.HandleCount; working_set_mb = [math]::Round($p.WorkingSet64 / 1MB, 2); private_mb = [math]::Round($p.PrivateMemorySize64 / 1MB, 2); idle_cpu_ms = [math]::Round($p.TotalProcessorTime.TotalMilliseconds - $c0, 1); window_s = $cpuWindowSec }
}
function WaitFor([scriptblock]$cond, [int]$ms = 5000) { $t = [Diagnostics.Stopwatch]::StartNew(); while ($t.ElapsedMilliseconds -lt $ms) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 100 }; return [bool](& $cond) }
function RawCall([byte[]]$bytes, [int]$timeout = 3000) {
  $c = New-Object System.IO.Pipes.NamedPipeClientStream('.', $pipeShort, [System.IO.Pipes.PipeDirection]::InOut)
  try {
    $c.Connect($timeout); $c.ReadMode = [System.IO.Pipes.PipeTransmissionMode]::Message
    $c.Write($bytes, 0, $bytes.Length); $c.Flush()
    $buf = New-Object byte[] 1024; $n = $c.Read($buf, 0, 1024)
    return [Text.Encoding]::ASCII.GetString($buf, 0, $n).TrimEnd()
  } finally { $c.Dispose() }
}
function RunAhk([string]$mode) {
  $out = Join-Path $W "ahk_$mode.txt"
  $p = Start-Process $Ahk -ArgumentList @('/ErrorStdOut', (Join-Path $PSScriptRoot 'ahk_selftest.ahk'), $mode, $app, $root) -PassThru -RedirectStandardOutput $out -RedirectStandardError "$out.err"
  if (-not $p.WaitForExit(240000)) { Stop-Process -Id $p.Id -Force; Rec "ahk_script_${mode}_finished" $false 'killed after 240 s' }
  $lines = @(Get-Content $out -ErrorAction SilentlyContinue)
  $err = Get-Content "$out.err" -Raw -ErrorAction SilentlyContinue
  foreach ($l in $lines) { if ($l -match '^RESULT (\S+) (pass|fail) ?(.*)$') { Rec "ahk_$($Matches[1])" ($Matches[2] -eq 'pass') $Matches[3] } }
  Rec "ahk_script_${mode}_exit0" (($p.ExitCode -eq 0) -and $lines.Count -gt 0) "exit=$($p.ExitCode) lines=$($lines.Count) stderr=$err"
}
# --- typing helpers (subset of live_test.ps1; injected keys carry the ci-inject tag)
function Press([int]$vk) { [AKb]::keybd_event($vk, 0, 0, $TAG); [AKb]::keybd_event($vk, 0, 2, $TAG); Start-Sleep -Milliseconds 40 }
function TypeText([string]$s) { foreach ($ch in $s.ToCharArray()) { if ($ch -eq ' ') { Press 0x20 } elseif ($ch -cmatch '[a-z]') { Press ([int][char]$ch.ToString().ToUpper()) } else { throw "unsupported char $ch" } } }
function Chord([int]$mod, [int]$vk) { [AKb]::keybd_event($mod, 0, 0, $TAG); [AKb]::keybd_event($vk, 0, 0, $TAG); [AKb]::keybd_event($vk, 0, 2, $TAG); [AKb]::keybd_event($mod, 0, 2, $TAG); Start-Sleep -Milliseconds 120 }
function InNotepad([scriptblock]$body) {
  Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Process notepad.exe | Out-Null
  $np = $null
  for ($i = 0; $i -lt 40 -and -not $np; $i++) { Start-Sleep -Milliseconds 500; $np = Get-Process notepad -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1 }
  if (-not $np) { return '<no notepad>' }
  [AKb]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); [AKb]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
  [void][AKb]::SetForegroundWindow($np.MainWindowHandle); Start-Sleep -Milliseconds 700
  Press 0x1B; Start-Sleep -Milliseconds 300
  & $body
  Start-Sleep -Milliseconds 800
  Chord 0x11 0x41; Chord 0x11 0x43
  $t = Get-Clipboard -Raw
  Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
  return $t
}
function TypeCase([string]$name, [string]$typed, [string]$want, [scriptblock]$before = {}) {
  $got = InNotepad { & $before; TypeText $typed }
  Rec $name ($got -ceq $want) "typed='$typed' expected='$want' got='$got'"
}

# ============================================================ phase 0: AutoHotkey itself
Info 'ahk_interpreter' ((Get-Item $Ahk).VersionInfo.ProductVersion)
RunAhk 'lib-only'

# ============================================================ phase 1: default (integration OFF)
Get-Process AutoCorrect -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
$cfg = Wac config get
Rec 'off_default_in_config' ($cfg.Out -match '"ahk_enabled":\s*false') ''
Start-Process $app -ArgumentList @('--portable-root', $root) | Out-Null
Start-Sleep -Seconds 6
$main = Main
Rec 'engine_running' ([bool]$main) ''
if (-not $main) { $Results | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $W 'ahk_results.json'); throw 'engine did not start' }
Rec 'off_no_pipe' (-not (PipeExists)) ''
$off = Snap $main
Info 'res_off' $off
Info 'thread_names_off' (ThreadNames $main)
Rec 'off_no_pipe_thread' ((PipeThreads $main) -eq 0) ''
$t = [Diagnostics.Stopwatch]::StartNew(); $r = Wac remote ping; $t.Stop()
Rec 'off_remote_ping_exit7' ($r.Code -eq 7) "exit=$($r.Code) $($t.ElapsedMilliseconds)ms out=$($r.Out)"
RunAhk 'off'
TypeCase 'off_typing_corrects' 'teh ' 'the '
TypeCase 'off_valid_untouched' 'bus house ' 'bus house '

# ============================================================ phase 2: switch ON while running
$r = Wac ahk on
Rec 'cli_ahk_on' ($r.Code -eq 0) $r.Out
Rec 'on_pipe_appears_live' (WaitFor { PipeExists } 5000) ''
$r = Wac remote ping
Rec 'on_remote_ping' ($r.Code -eq 0 -and $r.Out -like 'OK app=WinAutoCorrect*') "exit=$($r.Code) $($r.Out)"
$on = Snap $main
Info 'res_on' $on
Info 'thread_names_on' (ThreadNames $main)
Rec 'on_exactly_one_pipe_thread' ((PipeThreads $main) -eq 1) ''
Info 'res_thread_totals_note' "total thread counts include Windows thread-pool threads that come and go; the named-thread checks are the precise ones"
Rec 'res_on_idle_cpu_small' ($on.idle_cpu_ms -le ($off.idle_cpu_ms + 50)) "off=$($off.idle_cpu_ms)ms on=$($on.idle_cpu_ms)ms per 10 s"
Rec 'res_on_ram_delta_under_2mb' (($on.private_mb - $off.private_mb) -lt 2) "off=$($off.private_mb)MB on=$($on.private_mb)MB"
# pipe security descriptor
try {
  $acl = Get-Acl -Path "\\.\pipe\$pipeShort" -ErrorAction Stop
  $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
  $who = @($acl.Access | ForEach-Object { "$($_.AccessControlType):" + $_.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value })
  Rec 'sec_acl_current_user_only' (($who.Count -eq 1) -and ($who[0] -eq "Allow:$me")) "$($acl.Sddl) | entries: $($who -join ' ') | me: $me"
} catch { Rec 'sec_acl_current_user_only' $false "Get-Acl failed: $_" }
$st = Wac ahk status --json
Info 'ahk_status_json' $st.Out

RunAhk 'on'

# typing regression with the integration ON, and pipe-driven state changes in a real window
TypeCase 'on_typing_corrects' 'teh ' 'the '
TypeCase 'on_valid_untouched' 'bus house ' 'bus house '
TypeCase 'on_remote_disable_stops_corrections' 'teh ' 'teh ' { $null = Wac remote disable; Start-Sleep -Milliseconds 300 }
TypeCase 'on_remote_enable_restores' 'teh ' 'the ' { $null = Wac remote enable; Start-Sleep -Milliseconds 300 }
# the tray icon is always present while the program runs, whether autocorrect is on or off
$r = Wac remote status
Rec 'tray_icon_present_when_on' ($r.Out -match 'enabled=1' -and $r.Out -match 'tray_icon=1') $r.Out
$null = Wac remote disable; Start-Sleep -Milliseconds 1200
$r = Wac remote status
Rec 'tray_icon_stays_when_off' ($r.Out -match 'enabled=0' -and $r.Out -match 'tray_icon=1') $r.Out
$null = Wac remote enable; Start-Sleep -Milliseconds 300
$got = InNotepad { TypeText 'teh '; Start-Sleep -Milliseconds 700; $null = Wac remote undo; Start-Sleep -Milliseconds 700 }
Rec 'on_remote_undo_restores_original' ($got -ceq 'teh ') "got='$got'"
$pa = $null
TypeCase 'on_remote_pause_app' 'teh ' 'teh ' { $script:pa = Wac remote pause-app; Start-Sleep -Milliseconds 300 }
Info 'pause_reply' $pa.Out
Rec 'on_pause_names_notepad' ($pa.Out -match 'app_paused=1' -and $pa.Out -match 'app=notepad.exe') $pa.Out
$pb = $null
TypeCase 'on_remote_resume_app' 'teh ' 'the ' { $script:pb = Wac remote pause-app; Start-Sleep -Milliseconds 300 }
Rec 'on_resume_reply' ($pb.Out -match 'app_paused=0') $pb.Out

# Settings window through the pipe (and only one, however often it is asked)
$before = @(Get-Process AutoCorrect -ErrorAction SilentlyContinue).Count
$r = Wac remote settings languages
$opened = WaitFor { @(Get-Process AutoCorrect -ErrorAction SilentlyContinue).Count -gt $before } 8000
Rec 'on_remote_settings_opens_window' ($r.Code -eq 0 -and $opened) "exit=$($r.Code) $($r.Out)"
Start-Sleep -Seconds 4   # Settings may restart itself once with the fallback renderer (no OpenGL 2 on the runner)
$afterFirst = @(Get-Process AutoCorrect -ErrorAction SilentlyContinue).Count
$r2 = Wac remote settings
Start-Sleep -Seconds 3
$afterSecond = @(Get-Process AutoCorrect -ErrorAction SilentlyContinue).Count
Rec 'on_remote_settings_single_window' ($r2.Code -eq 0 -and $afterSecond -eq $afterFirst) "processes: before=$before after first=$afterFirst after second=$afterSecond"
$r = Wac remote settings no-such-section
Rec 'on_remote_settings_bad_section_exit2' ($r.Code -eq 2) $r.Out
Get-Process AutoCorrect -ErrorAction SilentlyContinue | Where-Object { $_.Id -ne $main.Id } | Stop-Process -Force
Start-Sleep -Seconds 1

# ============================================================ phase 3: hostile and unusual clients
# Oversized: the server answers ERR 2, or drops the connection; both are safe as long as it stays up.
try { $x = RawCall ([Text.Encoding]::ASCII.GetBytes(('A' * 300))); Rec 'sec_oversized_rejected' ($x -like 'ERR 2*') $x } catch { Rec 'sec_oversized_rejected' $true "connection dropped: $_" }
try { $x = RawCall ([byte[]](0x50, 0x00, 0xFF, 0x0A, 0x1B)); Rec 'sec_binary_rejected' ($x -like 'ERR 2*') $x } catch { Rec 'sec_binary_rejected' $false "$_" }
try { $x = RawCall ([Text.Encoding]::ASCII.GetBytes("PING`nQUIT")); Rec 'sec_two_lines_rejected' ($x -like 'ERR 2*') $x } catch { Rec 'sec_two_lines_rejected' $false "$_" }
try { $x = RawCall ([Text.Encoding]::ASCII.GetBytes('TYPE hello')); Rec 'sec_no_typing_verb' ($x -like 'ERR 2*') $x } catch { Rec 'sec_no_typing_verb' $false "$_" }
Rec 'sec_alive_after_hostile' ((Wac remote ping).Code -eq 0) ''
# a client that connects and never writes must not block others for long
$silent = New-Object System.IO.Pipes.NamedPipeClientStream('.', $pipeShort, [System.IO.Pipes.PipeDirection]::InOut)
try {
  $silent.Connect(3000)
  $t = [Diagnostics.Stopwatch]::StartNew(); $r = Wac remote ping --timeout-ms 6000; $t.Stop()
  Rec 'sec_silent_client_times_out' ($r.Code -eq 0 -and $t.ElapsedMilliseconds -lt 5000) "served after $($t.ElapsedMilliseconds)ms exit=$($r.Code)"
} catch { Rec 'sec_silent_client_times_out' $false "$_" } finally { $silent.Dispose() }
# a non-elevated (medium integrity) process against the elevated app must be refused
if ($Results.elevated) {
  $probeOut = Join-Path $W 'medium_probe.txt'
  Remove-Item $probeOut -ErrorAction SilentlyContinue
  $probe = Join-Path $W 'medium_probe.ps1'
  @"
`$c = New-Object System.IO.Pipes.NamedPipeClientStream('.', '$pipeShort', [System.IO.Pipes.PipeDirection]::InOut)
`$il = ((whoami /groups) | Select-String 'Mandatory Label') -join ' '
try { `$c.Connect(3000); ('CONNECTED ' + `$il) | Set-Content '$probeOut' } catch [System.UnauthorizedAccessException] { ('DENIED ' + `$il) | Set-Content '$probeOut' } catch { ('OTHER ' + `$_.Exception.GetType().Name + ' ' + `$_) | Set-Content '$probeOut' } finally { `$c.Dispose() }
"@ | Set-Content $probe
  & runas.exe /trustlevel:0x20000 "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$probe`"" 2>&1 | Out-Null
  $got = if (WaitFor { Test-Path $probeOut } 15000) { (Get-Content $probeOut -Raw).Trim() } else { '<probe did not run>' }
  if ($got -eq '<probe did not run>') { Info 'sec_medium_il_client_denied' "NOT TESTED: runas /trustlevel did not start the probe" }
  elseif ($got -notmatch 'Medium Mandatory') { Info 'sec_medium_il_client_denied' "NOT TESTED: the probe did not run at Medium integrity: $got" }
  else { Rec 'sec_medium_il_client_denied' ($got -like 'DENIED*') $got }
} else { Info 'sec_medium_il_client_denied' 'NOT TESTED: runner not elevated' }

# leak / stability check: 1000 raw round trips
$p0 = Get-Process -Id $main.Id
$ok = 0; $t = [Diagnostics.Stopwatch]::StartNew()
for ($i = 0; $i -lt 1000; $i++) { try { if ((RawCall ([Text.Encoding]::ASCII.GetBytes('STATUS'))) -like 'OK *') { $ok++ } } catch {} }
$t.Stop()
Start-Sleep -Seconds 1
$p1 = Get-Process -Id $main.Id
Rec 'stress_1000_calls_all_ok' ($ok -eq 1000) "ok=$ok in $($t.ElapsedMilliseconds)ms ($([math]::Round($t.ElapsedMilliseconds / 1000.0, 2)) ms each)"
Rec 'stress_no_handle_leak' (($p1.HandleCount - $p0.HandleCount) -lt 20) "handles $($p0.HandleCount) -> $($p1.HandleCount)"
Rec 'stress_no_memory_growth' ((($p1.PrivateMemorySize64 - $p0.PrivateMemorySize64) / 1MB) -lt 2) ("private MB {0:N2} -> {1:N2}" -f ($p0.PrivateMemorySize64 / 1MB), ($p1.PrivateMemorySize64 / 1MB))
# concurrent clients: 4 jobs x 50 calls
$jobs = 1..4 | ForEach-Object { Start-Job -ArgumentList $pipeShort -ScriptBlock { param($n) $ok = 0; for ($i = 0; $i -lt 50; $i++) { $c = New-Object System.IO.Pipes.NamedPipeClientStream('.', $n, [System.IO.Pipes.PipeDirection]::InOut); try { $c.Connect(5000); $c.ReadMode = 'Message'; $b = [Text.Encoding]::ASCII.GetBytes('PING'); $c.Write($b, 0, $b.Length); $buf = New-Object byte[] 512; $k = $c.Read($buf, 0, 512); if ([Text.Encoding]::ASCII.GetString($buf, 0, $k) -like 'OK *') { $ok++ } } catch {} finally { $c.Dispose() } }; $ok } }
$sum = ($jobs | Wait-Job -Timeout 120 | Receive-Job | Measure-Object -Sum).Sum
$jobs | Remove-Job -Force
Rec 'stress_concurrent_200_calls' ($sum -eq 200) "ok=$sum of 200"
Rec 'stress_typing_after_load' ((InNotepad { TypeText 'teh ' }) -ceq 'the ') ''

# ============================================================ phase 4: switch OFF live, rapid toggling
$r = Wac ahk off
Rec 'cli_ahk_off' ($r.Code -eq 0) $r.Out
Rec 'off_again_pipe_gone' (WaitFor { -not (PipeExists) } 5000) ''
$after = Snap $main
Info 'res_after_off' $after
Info 'thread_names_after_off' (ThreadNames $main)
Rec 'off_again_no_pipe_thread' ((PipeThreads $main) -eq 0) ''
Rec 'off_again_remote_exit7' ((Wac remote ping).Code -eq 7) ''
for ($i = 0; $i -lt 10; $i++) { $null = Wac ahk on; Start-Sleep -Milliseconds 150; $null = Wac ahk off; Start-Sleep -Milliseconds 150 }
$null = Wac ahk on
Rec 'rapid_toggle_ends_on' (WaitFor { (Wac remote ping).Code -eq 0 } 6000) ''
$null = Wac ahk off
Rec 'rapid_toggle_ends_off' (WaitFor { -not (PipeExists) } 6000) ''
Rec 'rapid_toggle_engine_alive' ([bool](Get-Process -Id $main.Id -ErrorAction SilentlyContinue)) ''
TypeCase 'rapid_toggle_typing_ok' 'teh ' 'the '

# ============================================================ phase 5: second instance, quit, cold start
$null = Wac ahk on
$null = WaitFor { PipeExists } 5000
$root2 = Join-Path $W 'portable2'
New-Item -ItemType Directory -Force $root2 | Out-Null
Copy-Item $app (Join-Path $root2 'AutoCorrect.exe')
Copy-Item $Dicts (Join-Path $root2 'Dictionaries') -Recurse
$app2 = Join-Path $root2 'AutoCorrect.exe'
& $app2 --portable-root $root2 ahk on *> $null
& $app2 --portable-root $root2 toggle off *> $null   # keep it from correcting while both run
Start-Process $app2 -ArgumentList @('--portable-root', $root2) | Out-Null
Start-Sleep -Seconds 6
$second = Get-Process AutoCorrect -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $app2 } | Select-Object -First 1
Rec 'second_instance_runs_without_pipe' ([bool]$second) 'pipe name already taken: the second copy keeps working without the channel'
$r = Wac remote status
Rec 'first_instance_still_answers' ($r.Code -eq 0 -and $r.Out -match 'enabled=1') $r.Out
if ($second) { Stop-Process -Id $second.Id -Force }

$t = [Diagnostics.Stopwatch]::StartNew(); $r = Wac remote quit
Rec 'remote_quit_reply' ($r.Code -eq 0 -and $r.Out -match 'quit=1') "$($r.Out) after $($t.ElapsedMilliseconds)ms"
Rec 'remote_quit_exits_process' (WaitFor { -not (Get-Process -Id $main.Id -ErrorAction SilentlyContinue) } 8000) ''
Rec 'remote_quit_pipe_gone' (WaitFor { -not (PipeExists) } 3000) ''

Start-Process $app -ArgumentList @('--portable-root', $root) | Out-Null
Rec 'cold_start_with_ahk_on' (WaitFor { (Wac remote ping).Code -eq 0 } 10000) ''
$main = Main
TypeCase 'cold_start_typing_ok' 'teh ' 'the '
$r = Wac remote status
Rec 'cold_start_tray_icon' ($r.Out -match 'tray_icon=1') $r.Out
$null = Wac ahk off
Rec 'final_off_pipe_gone' (WaitFor { -not (PipeExists) } 5000) ''
if ($main) { Stop-Process -Id $main.Id -Force }

$Results.all_pass = -not ($Results.GetEnumerator() | Where-Object { $_.Value -is [System.Collections.IDictionary] -and $_.Value.Contains('pass') -and -not $_.Value.pass })
$Results | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $W 'ahk_results.json')
Write-Host "ALL PASS: $($Results.all_pass)"
if (-not $Results.all_pass) { exit 1 }
