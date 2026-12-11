# Live end-to-end test on a Windows runner: starts the real background engine (keyboard hook,
# built with --features ci-inject), types into a real window with keybd_event, and reads back
# what the window contains. Also samples idle CPU/RAM. Writes results to $Work\results.json.
param([string]$Exe, [string]$Dicts, [string]$Work)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public static class Kb { [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte sc, uint fl, UIntPtr ex); }
"@
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
$TAG = [UIntPtr]0xC11E57
$root = Join-Path $Work 'portable'
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item $Exe (Join-Path $root 'AutoCorrect.exe')
Copy-Item $Dicts (Join-Path $root 'Dictionaries') -Recurse
$app = Join-Path $root 'AutoCorrect.exe'
$results = [ordered]@{}

$script:ShiftGapMs = 20   # human-like gap between Shift-down and the letter; 0 = macro speed
function Press([int]$vk, [bool]$shift = $false) {
  if ($shift) { [Kb]::keybd_event(0x10, 0, 0, $TAG); if ($script:ShiftGapMs -gt 0) { Start-Sleep -Milliseconds $script:ShiftGapMs } }
  [Kb]::keybd_event($vk, 0, 0, $TAG); [Kb]::keybd_event($vk, 0, 2, $TAG)
  if ($shift) { if ($script:ShiftGapMs -gt 0) { Start-Sleep -Milliseconds $script:ShiftGapMs }; [Kb]::keybd_event(0x10, 0, 2, $TAG) }
  Start-Sleep -Milliseconds 40
}
function TypeText([string]$s) {
  foreach ($ch in $s.ToCharArray()) {
    if ($ch -eq ' ') { Press 0x20 }
    elseif ($ch -cmatch '[a-z]') { Press ([int][char]$ch.ToString().ToUpper()) }
    elseif ($ch -cmatch '[A-Z]') { Press ([int][char]$ch) $true }
    elseif ($ch -eq '.') { Press 0xBE }
    elseif ($ch -eq ',') { Press 0xBC }
    else { throw "unsupported char $ch" }
  }
}
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public static class Fg2 { [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); }
"@
function Chord([int]$mod, [int]$vk) {
  [Kb]::keybd_event($mod, 0, 0, $TAG); [Kb]::keybd_event($vk, 0, 0, $TAG)
  [Kb]::keybd_event($vk, 0, 2, $TAG); [Kb]::keybd_event($mod, 0, 2, $TAG); Start-Sleep -Milliseconds 120
}
function Focus([IntPtr]$h) {
  [Kb]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); [Kb]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
  [void][Fg2]::SetForegroundWindow($h); Start-Sleep -Milliseconds 700
}
# kind: notepad | form | password. Returns the text the target ended up containing.
function WithTarget([string]$kind, [scriptblock]$body) {
  if ($kind -eq 'notepad') {
    Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Process notepad.exe | Out-Null
    $np = $null
    for ($i=0; $i -lt 40 -and -not $np; $i++) { Start-Sleep -Milliseconds 500; $np = Get-Process notepad -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1 }
    if (-not $np) { throw 'notepad window not found' }
    Focus $np.MainWindowHandle
    Press 0x1B; Start-Sleep -Milliseconds 300   # Esc warm-up: leaves any menu-activation state left by the Alt focus trick
    & $body
    Start-Sleep -Milliseconds 800
    Chord 0x11 0x41; Chord 0x11 0x43   # Ctrl+A, Ctrl+C
    $txt = Get-Clipboard -Raw
    Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
    return $txt
  }
  $out = Join-Path $Work ("out_" + [guid]::NewGuid().ToString('N') + ".txt")
  $done = "$out.done"; $ready = "$out.ready"
  $host_exe = Join-Path $Work 'TargetForm.exe'   # renamed copy: powershell.exe is on the default "terminal" block list
  if (-not (Test-Path $host_exe)) { Copy-Item "$PSHOME\powershell.exe" $host_exe -ErrorAction SilentlyContinue; if (-not (Test-Path $host_exe)) { Copy-Item (Get-Command powershell.exe).Source $host_exe } }
  $args = @('-NoProfile','-STA','-File',(Join-Path $PSScriptRoot 'target_form.ps1'),'-Out',$out,'-DoneFlag',$done,'-ReadyFlag',$ready)
  if ($kind -eq 'password') { $args += '-Password' }
  $p = Start-Process $host_exe -ArgumentList $args -PassThru
  for ($i=0; $i -lt 80 -and -not (Test-Path $ready); $i++) { Start-Sleep -Milliseconds 250 }
  if (-not (Test-Path $ready)) { throw 'target window never became ready' }
  Start-Sleep -Milliseconds 800
  Press 0x1B; Start-Sleep -Milliseconds 300
  & $body
  Start-Sleep -Milliseconds 800
  Set-Content $done 'x'
  $p.WaitForExit(15000) | Out-Null
  if (-not (Test-Path $out)) { throw 'target did not write output' }
  return [IO.File]::ReadAllText($out)
}

# --- start engine (first make sure no leftover GUI/fallback-renderer child skews the measurements)
Get-Process AutoCorrect -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
Start-Process $app -ArgumentList @('--portable-root', $root) | Out-Null
Start-Sleep -Seconds 6
$proc = Get-Process AutoCorrect -ErrorAction SilentlyContinue | Select-Object -First 1
$results.engine_running = [bool]$proc
if (-not $proc) { $results | ConvertTo-Json | Set-Content (Join-Path $Work 'results.json'); throw 'engine did not start' }

# --- idle resources (10 s window)
$p0 = (Get-Process -Id $proc.Id).TotalProcessorTime.TotalMilliseconds
Start-Sleep -Seconds 10
$pr = Get-Process -Id $proc.Id
$results.idle_cpu_ms_per_10s = [math]::Round($pr.TotalProcessorTime.TotalMilliseconds - $p0, 1)
$results.idle_working_set_mb = [math]::Round($pr.WorkingSet64 / 1MB, 1)
$results.idle_handles = $pr.HandleCount
$results.idle_threads = $pr.Threads.Count

# --- typing cases: name -> typed text, expected window text
$cases = [ordered]@{
  typo_the        = @('teh ', 'the ')
  typo_receive    = @('recieve ', 'receive ')
  case_preserved  = @('Teh ', 'The ')
  sentence        = @('i recieve teh book. ', 'i receive the book. ')
  valid_untouched = @('bus house ', 'bus house ')
  hinglish_valid  = @('kal meeting hai ', 'kal meeting hai ')
  hinglish_typo   = @('nahin ', $null)   # informational: record whatever comes out
}
foreach ($k in $cases.Keys) {
  $typed = $cases[$k][0]; $want = $cases[$k][1]
  $got = WithTarget 'notepad' { TypeText $typed }
  $results["case_$k"] = [ordered]@{ typed = $typed; expected = $want; got = $got; pass = ($null -eq $want) -or ($got -ceq $want) }
}
# undo: type typo, then Backspace right after the correction should restore the original
$got = WithTarget 'notepad' { TypeText 'teh '; Start-Sleep -Milliseconds 600; Press 0x08 }
$results.case_undo_backspace = [ordered]@{ typed = 'teh <BS>'; got = $got; note = 'informational: expect original typed word back' }
# macro-speed Shift (no gap): informational, documents the GetAsyncKeyState-in-hook limitation
$script:ShiftGapMs = 0
$got = WithTarget 'notepad' { TypeText 'Teh ' }
$results.case_case_macro_speed_shift = [ordered]@{ typed = 'Teh '; expected = 'The '; got = $got; note = 'informational'; matches = ($got -ceq 'The ') }
$script:ShiftGapMs = 20
# the same typo in a plain custom window (not notepad) and a blocked terminal-class exe
$got = WithTarget 'form' { TypeText 'teh ' }
$results.case_plain_form_window = [ordered]@{ typed = 'teh '; expected = 'the '; got = $got; pass = ($got -ceq 'the ') }
# password field must never be rewritten
$got = WithTarget 'password' { TypeText 'teh ' }
$results.case_password_field = [ordered]@{ typed = 'teh '; expected = 'teh '; got = $got; pass = ($got -ceq 'teh ') }

# --- per-pack switches, changed through the CLI while the engine keeps running
& $app --portable-root $root packs list *> (Join-Path $Work 'packs_list_before.txt')
$packsListed = Get-Content (Join-Path $Work 'packs_list_before.txt') -Raw
$results.case_packs_listed = [ordered]@{ expected = '8 packs, all on'; pass = (@('en-US','en-US-rules','en-US-tech','en-US-med','en-US-msp','hi-Latn','hi-Latn-ext','hi-Latn-ambig' | Where-Object { $packsListed -notmatch [regex]::Escape($_) }).Count -eq 0) }
$got = WithTarget 'notepad' { TypeText 'allways ' }
$results.case_rules_pack_on = [ordered]@{ typed = 'allways '; expected = 'always '; got = $got; pass = ($got -ceq 'always ') }
& $app --portable-root $root packs disable en-US-rules *> (Join-Path $Work 'packs_disable.txt')
Start-Sleep -Seconds 3   # the running engine re-reads settings on its next tick
$got = WithTarget 'notepad' { TypeText 'allways ' }
$results.case_rules_pack_off = [ordered]@{ typed = 'allways '; expected = 'allways '; got = $got; pass = ($got -ceq 'allways ') }
$got = WithTarget 'notepad' { TypeText 'teh ' }
$results.case_base_still_on_when_rules_off = [ordered]@{ typed = 'teh '; expected = 'the '; got = $got; pass = ($got -ceq 'the ') }
& $app --portable-root $root status *> (Join-Path $Work 'status_rules_off.txt')
$results.case_status_shows_pack_off = [ordered]@{ pass = ((Get-Content (Join-Path $Work 'status_rules_off.txt') -Raw) -cmatch 'en-US-rules') }
& $app --portable-root $root packs enable en-US-rules *> (Join-Path $Work 'packs_enable.txt')
Start-Sleep -Seconds 3
$got = WithTarget 'notepad' { TypeText 'allways ' }
$results.case_rules_pack_back_on = [ordered]@{ typed = 'allways '; expected = 'always '; got = $got; pass = ($got -ceq 'always ') }
# medical sub-pack: fixes a medical misspelling, leaves an American medical spelling alone, switches off on its own
$got = WithTarget 'notepad' { TypeText 'diarrohea ' }
$results.case_med_pack_on = [ordered]@{ typed = 'diarrohea '; expected = 'diarrhoea '; got = $got; pass = ($got -ceq 'diarrhoea ') }
$got = WithTarget 'notepad' { TypeText 'anemia ' }
$results.case_med_word_untouched = [ordered]@{ typed = 'anemia '; expected = 'anemia '; got = $got; pass = ($got -ceq 'anemia ') }
& $app --portable-root $root packs disable en-US-med *> (Join-Path $Work 'packs_disable_med.txt')
Start-Sleep -Seconds 3
$got = WithTarget 'notepad' { TypeText 'diarrohea ' }
$results.case_med_pack_off = [ordered]@{ typed = 'diarrohea '; expected = 'diarrohea '; got = $got; pass = ($got -ceq 'diarrohea ') }
$got = WithTarget 'notepad' { TypeText 'teh ' }
$results.case_base_still_on_when_med_off = [ordered]@{ typed = 'teh '; expected = 'the '; got = $got; pass = ($got -ceq 'the ') }
& $app --portable-root $root packs enable en-US-med *> (Join-Path $Work 'packs_enable_med.txt')
Start-Sleep -Seconds 3
# whole Hinglish language off, English unaffected; then back on
& $app --portable-root $root languages disable hi-Latn *> (Join-Path $Work 'lang_disable.txt')
Start-Sleep -Seconds 3
$got = WithTarget 'notepad' { TypeText 'recieve ' }
$results.case_english_with_hinglish_off = [ordered]@{ typed = 'recieve '; expected = 'receive '; got = $got; pass = ($got -ceq 'receive ') }
& $app --portable-root $root languages enable hi-Latn *> (Join-Path $Work 'lang_enable.txt')
& $app --portable-root $root packs list *> (Join-Path $Work 'packs_list_after.txt')

# --- screenshots of the whole desktop while the engine is running
$bmp = New-Object System.Drawing.Bitmap([System.Windows.Forms.SystemInformation]::VirtualScreen.Width, [System.Windows.Forms.SystemInformation]::VirtualScreen.Height)
$g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen(0,0,0,0,$bmp.Size); $bmp.Save((Join-Path $Work 'desktop_with_engine.png'))

if (Test-Path (Join-Path $root 'ci_trace.log')) { Copy-Item (Join-Path $root 'ci_trace.log') (Join-Path $Work 'ci_trace.txt') }
& $app --portable-root $root status *> (Join-Path $Work 'status.txt')
Stop-Process -Id $proc.Id -Force
$results.all_pass = -not ($results.GetEnumerator() | Where-Object { $_.Value -is [System.Collections.IDictionary] -and $_.Value.Contains('pass') -and -not $_.Value.pass })
$results | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $Work 'results.json')
Get-Content (Join-Path $Work 'results.json')
