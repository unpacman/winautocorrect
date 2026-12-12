# Human-like typing test on a Windows runner (classic Notepad), for the owner's real-PC report
# (2026-12-11, Windows 10 22H2): "teh" + Space came out as "htte h". The main live test presses
# each key down and up back-to-back; real typing holds keys ~60-120 ms and presses the next key
# before letting go of the previous one (rollover), and real keys carry scan codes.
#
# This script types with SendInput, real scan codes, key holds and rollover at several speeds
# into Notepad with the real background engine (ci-inject build) running, and records exactly
# what Notepad ends up containing. Results: $Work\human_typing.json. Exit 1 on any failed case.
param([string]$Exe, [string]$Dicts, [string]$Work, [string]$Ahk = '')
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Threading;
public static class Human {
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public UIntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public UIntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct U { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public U u; }
  [DllImport("user32.dll", SetLastError=true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);
  [DllImport("user32.dll")] static extern uint MapVirtualKeyW(uint code, uint type);
  [DllImport("user32.dll")] static extern short VkKeyScanW(char ch);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  public static UIntPtr Tag = (UIntPtr)0xC11E57u;
  static void Key(ushort vk, bool up) {
    var i = new INPUT[1];
    i[0].type = 1;
    i[0].u.ki.wVk = vk;
    i[0].u.ki.wScan = (ushort)MapVirtualKeyW(vk, 0);
    i[0].u.ki.dwFlags = up ? 2u : 0u;
    i[0].u.ki.dwExtraInfo = Tag;
    if (SendInput(1, i, Marshal.SizeOf(typeof(INPUT))) != 1) throw new Exception("SendInput failed " + Marshal.GetLastWin32Error());
  }
  struct Ev { public int At; public ushort Vk; public bool Up; public int Seq; }
  // Types `text` like a person: each key is held `holdMs`, keys start `gapMs` apart, so with
  // hold > gap the next key goes down before the previous one comes up (rollover). Shift is
  // pressed `shiftLeadMs` before a capital and released after it.
  public static void Type(string text, int gapMs, int holdMs, int shiftLeadMs) {
    var evs = new List<Ev>();
    int t = 0, seq = 0;
    foreach (char ch in text) {
      short scan = VkKeyScanW(ch);
      if (scan == -1) throw new Exception("no key for " + ch);
      ushort vk = (ushort)(scan & 0xFF);
      bool shift = (scan & 0x100) != 0;
      if (shift) {
        evs.Add(new Ev { At = t, Vk = 0x10, Up = false, Seq = seq++ });
        t += shiftLeadMs;
        evs.Add(new Ev { At = t, Vk = vk, Up = false, Seq = seq++ });
        evs.Add(new Ev { At = t + holdMs, Vk = vk, Up = true, Seq = seq++ });
        evs.Add(new Ev { At = t + holdMs + 5, Vk = 0x10, Up = true, Seq = seq++ });
        t += holdMs + 5 + gapMs;   // nobody rolls over a Shift chord
      } else {
        evs.Add(new Ev { At = t, Vk = vk, Up = false, Seq = seq++ });
        evs.Add(new Ev { At = t + holdMs, Vk = vk, Up = true, Seq = seq++ });
        t += gapMs;
      }
    }
    evs.Sort((a, b) => a.At != b.At ? a.At.CompareTo(b.At) : a.Seq.CompareTo(b.Seq));
    var sw = System.Diagnostics.Stopwatch.StartNew();
    foreach (var e in evs) {
      int wait = e.At - (int)sw.ElapsedMilliseconds;
      if (wait > 0) Thread.Sleep(wait);
      Key(e.Vk, e.Up);
    }
  }
  public static void Chord(ushort mod, ushort vk) { Key(mod, false); Key(vk, false); Key(vk, true); Key(mod, true); Thread.Sleep(150); }
  public static void Press(ushort vk) { Key(vk, false); Thread.Sleep(30); Key(vk, true); Thread.Sleep(30); }
}
"@
$root = Join-Path $Work 'portable_human'
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item $Exe (Join-Path $root 'AutoCorrect.exe') -Force
if (-not (Test-Path (Join-Path $root 'Dictionaries'))) { Copy-Item $Dicts (Join-Path $root 'Dictionaries') -Recurse }
$app = Join-Path $root 'AutoCorrect.exe'

function InNotepad([scriptblock]$body) {
  Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Process notepad.exe | Out-Null
  $np = $null
  for ($i = 0; $i -lt 40 -and -not $np; $i++) { Start-Sleep -Milliseconds 500; $np = Get-Process notepad -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1 }
  if (-not $np) { throw 'notepad window not found' }
  [Human]::Press(0x12)   # Alt tap lets SetForegroundWindow succeed
  [void][Human]::SetForegroundWindow($np.MainWindowHandle); Start-Sleep -Milliseconds 700
  [Human]::Press(0x1B); Start-Sleep -Milliseconds 300
  & $body
  Start-Sleep -Milliseconds 1000
  Set-Clipboard -Value 'EMPTY'
  [Human]::Chord(0x11, 0x41); [Human]::Chord(0x11, 0x43)
  Start-Sleep -Milliseconds 200
  $txt = Get-Clipboard -Raw
  Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
  return $txt
}

Get-Process AutoCorrect -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
Start-Process $app -ArgumentList @('--portable-root', $root) | Out-Null
Start-Sleep -Seconds 6
if (-not (Get-Process AutoCorrect -ErrorAction SilentlyContinue)) { throw 'engine did not start' }

$sentence = 'i tested : teh bronw fxo jumpded ovre abih diwra k upr see.'
$sentenceWant = 'i tested : the brown fox jumped over abhi diwar ke upar se.'
# speeds: name -> gap between key presses, key hold time (ms)
$speeds = [ordered]@{
  slow_no_rollover   = @(180, 70)
  normal_rollover    = @(110, 130)
  fast_rollover      = @(70, 120)
  very_fast_rollover = @(45, 110)
  # Bursts far faster than anyone types: keys arrive while the previous word is still being
  # fixed. Keys typed during a fix are held and replayed afterwards (replacement.hold_keys_during_fix),
  # so these must come out exactly right too.
  burst_rollover     = @(15, 40)
  machine_gun        = @(4, 12)
}
$cases = [ordered]@{
  the_only     = @('teh ', 'the ')
  the_mid      = @('i saw teh cat ', 'i saw the cat ')
  owner_report = @($sentence, $sentenceWant)
}
$results = [ordered]@{}
$failed = 0
foreach ($s in $speeds.Keys) {
  foreach ($c in $cases.Keys) {
    $typed = $cases[$c][0]; $want = $cases[$c][1]
    $gap = $speeds[$s][0]; $hold = $speeds[$s][1]
    $lead = [Math]::Min(40, $gap)
    $got = InNotepad { [Human]::Type($typed, $gap, $hold, $lead) }
    $pass = $got -ceq $want
    if (-not $pass) { $failed++ }
    $results["${s}__$c"] = [ordered]@{ typed = $typed; expected = $want; got = $got; gap_ms = $gap; hold_ms = $hold; pass = $pass }
    "{0,-22} {1,-13} pass={2}  got=[{3}]" -f $s, $c, $pass, $got
  }
}
# Before/after evidence for key holding: the burst speeds again with holding switched off.
# Recorded only (not counted as failures): without holding, fixes may be skipped at these speeds.
& $app --portable-root $root config set replacement.hold_keys_during_fix false *> $null
Start-Sleep -Seconds 3
foreach ($s in @('burst_rollover', 'machine_gun')) {
  foreach ($c in $cases.Keys) {
    $typed = $cases[$c][0]; $want = $cases[$c][1]
    $got = InNotepad { [Human]::Type($typed, $speeds[$s][0], $speeds[$s][1], 10) }
    $results["hold_off__${s}__$c"] = [ordered]@{ typed = $typed; expected = $want; got = $got; pass = ($got -ceq $want); counted = $false }
    "hold_off {0,-20} {1,-13} pass={2}  got=[{3}]  (not counted)" -f $s, $c, ($got -ceq $want), $got
  }
}
& $app --portable-root $root config set replacement.hold_keys_during_fix true *> $null
Start-Sleep -Seconds 3

# The owner runs small AutoHotkey scripts all day (Ctrl+Shift+T: new text file in Explorer;
# Ctrl+Space: toggle always-on-top). Run look-alikes, with and without AutoHotkey's own keyboard
# hook, and type the same sentences again.
if ($Ahk -and (Test-Path $Ahk)) {
  $variants = [ordered]@{
    ahk_hotkeys      = "#Requires AutoHotkey v2.0`n#SingleInstance Force`n^+t::FileAppend('', A_Temp '\ahk_new.txt')`n^Space::WinSetAlwaysOnTop(-1, 'A')`n"
    ahk_keyboardhook = "#Requires AutoHotkey v2.0`n#SingleInstance Force`nInstallKeybdHook`n#UseHook`n^+t::FileAppend('', A_Temp '\ahk_new.txt')`n^Space::WinSetAlwaysOnTop(-1, 'A')`n"
  }
  foreach ($v in $variants.Keys) {
    $ahkFile = Join-Path $Work "$v.ahk"
    Set-Content -Path $ahkFile -Value $variants[$v] -Encoding UTF8
    $ap = Start-Process $Ahk -ArgumentList @('/ErrorStdOut', $ahkFile) -PassThru
    Start-Sleep -Seconds 2
    foreach ($s in @('normal_rollover', 'very_fast_rollover', 'burst_rollover')) {
      foreach ($c in @('the_only', 'owner_report')) {
        $typed = $cases[$c][0]; $want = $cases[$c][1]
        $got = InNotepad { [Human]::Type($typed, $speeds[$s][0], $speeds[$s][1], [Math]::Min(40, $speeds[$s][0])) }
        $pass = $got -ceq $want
        if (-not $pass) { $failed++ }
        $results["${v}__${s}__$c"] = [ordered]@{ typed = $typed; expected = $want; got = $got; pass = $pass }
        "{0,-18} {1,-20} {2,-13} pass={3}  got=[{4}]" -f $v, $s, $c, $pass, $got
      }
    }
    Stop-Process -Id $ap.Id -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
  }
} else { "AutoHotkey not given: AutoHotkey look-alike cases skipped" }

# the same with the engine off: proves the harness itself types exactly what it is given
& $app --portable-root $root toggle off *> $null
Start-Sleep -Seconds 3
$got = InNotepad { [Human]::Type($sentence, 45, 110, 40) }
$results.harness_engine_off = [ordered]@{ typed = $sentence; expected = $sentence; got = $got; pass = ($got -ceq $sentence) }
if ($got -cne $sentence) { $failed++ }
"harness_engine_off pass=$($got -ceq $sentence) got=[$got]"
& $app --portable-root $root toggle on *> $null

Get-Process AutoCorrect -ErrorAction SilentlyContinue | Stop-Process -Force
$results | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $Work 'human_typing.json')
if ($failed -gt 0) { Write-Host "$failed human-typing case(s) failed"; exit 1 }
"ALL PASS"
