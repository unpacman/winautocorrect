# Live replay of the owner's real typing (tests/typing_sim/pairs.tsv, from his typing-sim runs)
# on a Windows runner. The words he actually typed are typed again, like a person (key holds,
# rollover, scan codes), into classic Notepad with the real background engine running
# (ci-inject build). The text Notepad ends up with is compared word by word with:
#   - the offline engine on the same text (`AutoCorrect --json lab ... --app notepad.exe`), and
#   - the word he meant to type.
# This answers whether the live path (hook, worker, replacement) loses fixes the engine makes.
#
# Informational by default: exit 1 only on a harness error, or when -MaxLostPercent is given and
# more than that share of the offline fixes is missing live.
# Results: $Work\replay_typing.json and $Work\replay_typing_diffs.tsv.
param(
  [string]$Exe, [string]$Dicts, [string]$Work,
  [string]$Pairs = 'tests/typing_sim/pairs.tsv',
  [int]$Words = 900,          # words to replay (first N typeable ones, in typing order)
  [int]$Chunk = 30,           # words per Notepad session
  [int]$GapMs = 70,           # time between key presses
  [int]$HoldMs = 110,         # how long each key is held (> gap: rollover)
  [double]$MaxLostPercent = -1
)
$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Pairs)) { "replay: $Pairs not found, skipped"; exit 0 }

Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Threading;
public static class Replay {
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
  public static bool Typeable(string s) {
    foreach (char ch in s) if (VkKeyScanW(ch) == -1) return false;
    return true;
  }
  struct Ev { public int At; public ushort Vk; public bool Up; public int Seq; }
  public static void Type(string text, int gapMs, int holdMs) {
    var evs = new List<Ev>();
    int t = 0, seq = 0, lead = Math.Min(40, gapMs);
    foreach (char ch in text) {
      short scan = VkKeyScanW(ch);
      ushort vk = (ushort)(scan & 0xFF);
      bool shift = (scan & 0x100) != 0;
      if (shift) {
        evs.Add(new Ev { At = t, Vk = 0x10, Up = false, Seq = seq++ });
        t += lead;
        evs.Add(new Ev { At = t, Vk = vk, Up = false, Seq = seq++ });
        evs.Add(new Ev { At = t + holdMs, Vk = vk, Up = true, Seq = seq++ });
        evs.Add(new Ev { At = t + holdMs + 5, Vk = 0x10, Up = true, Seq = seq++ });
        t += holdMs + 5 + gapMs;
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

# --- words in typing order -------------------------------------------------------------------
$rows = @()
foreach ($line in Get-Content $Pairs -Encoding UTF8) {
  if ($line.StartsWith('#') -or -not $line.Trim()) { continue }
  $f = $line -split "`t"
  if ($f.Count -lt 5) { continue }
  $typed = $f[3]; $target = $f[4]
  if (-not $typed -or $typed -match '\s' -or -not [Replay]::Typeable($typed)) { continue }
  $rows += [pscustomobject]@{ lang = $f[0]; kinds = $f[1]; typed = $typed; target = $target }
  if ($rows.Count -ge $Words) { break }
}
"replay: $($rows.Count) words, chunks of $Chunk, gap $GapMs ms, hold $HoldMs ms"

$root = Join-Path $Work 'portable_replay'
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item $Exe (Join-Path $root 'AutoCorrect.exe') -Force
if (-not (Test-Path (Join-Path $root 'Dictionaries'))) { Copy-Item $Dicts (Join-Path $root 'Dictionaries') -Recurse }
$app = Join-Path $root 'AutoCorrect.exe'

function InNotepad([string]$text) {
  Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Process notepad.exe | Out-Null
  $np = $null
  for ($i = 0; $i -lt 40 -and -not $np; $i++) { Start-Sleep -Milliseconds 500; $np = Get-Process notepad -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1 }
  if (-not $np) { throw 'notepad window not found' }
  [Replay]::Press(0x12)
  [void][Replay]::SetForegroundWindow($np.MainWindowHandle); Start-Sleep -Milliseconds 700
  [Replay]::Press(0x1B); Start-Sleep -Milliseconds 300
  [Replay]::Type($text, $GapMs, $HoldMs)
  Start-Sleep -Milliseconds 1000
  Set-Clipboard -Value 'EMPTY'
  [Replay]::Chord(0x11, 0x41); [Replay]::Chord(0x11, 0x43)
  Start-Sleep -Milliseconds 200
  $txt = Get-Clipboard -Raw
  Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
  return $txt
}

function Offline([string]$text) {
  $out = & $app --portable-root $root --json lab $text --app notepad.exe 2>$null | Out-String
  return ($out | ConvertFrom-Json).corrected_text
}

Get-Process AutoCorrect -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
Start-Process $app -ArgumentList @('--portable-root', $root) | Out-Null
Start-Sleep -Seconds 6
if (-not (Get-Process AutoCorrect -ErrorAction SilentlyContinue)) { throw 'engine did not start' }

$stats = [ordered]@{ words = 0; chunks = 0; harness_errors = 0
  typed_wrong = 0; offline_fixed = 0; live_fixed = 0
  offline_changed = 0; live_changed = 0; live_equals_offline = 0
  lost_live = 0; extra_live = 0; correct_broken_offline = 0; correct_broken_live = 0 }
$diffs = New-Object System.Collections.Generic.List[string]
$diffs.Add("typed`ttarget`toffline`tlive`tkinds")
$sw = [Diagnostics.Stopwatch]::StartNew()
for ($i = 0; $i -lt $rows.Count; $i += $Chunk) {
  $part = $rows[$i..([Math]::Min($i + $Chunk, $rows.Count) - 1)]
  $text = (($part | ForEach-Object { $_.typed }) -join ' ') + ' '
  $live = InNotepad $text
  $off = Offline $text.TrimEnd()
  $liveW = @(($live.TrimEnd()) -split ' ')
  $offW = @(($off.TrimEnd()) -split ' ')
  $stats.chunks++
  if ($liveW.Count -ne $part.Count -or $offW.Count -ne $part.Count) {
    # Word count changed (a fix that splits/joins words, or lost keys): record the chunk whole.
    $stats.harness_errors++
    $diffs.Add("CHUNK`t$text`t$off`t$live`tword-count live=$($liveW.Count) offline=$($offW.Count) typed=$($part.Count)")
    continue
  }
  for ($k = 0; $k -lt $part.Count; $k++) {
    $r = $part[$k]; $o = $offW[$k]; $l = $liveW[$k]
    $stats.words++
    $mistake = $r.typed -cne $r.target
    if ($mistake) { $stats.typed_wrong++ }
    if ($mistake -and $o -ceq $r.target) { $stats.offline_fixed++ }
    if ($mistake -and $l -ceq $r.target) { $stats.live_fixed++ }
    if (-not $mistake -and $o -cne $r.typed) { $stats.correct_broken_offline++ }
    if (-not $mistake -and $l -cne $r.typed) { $stats.correct_broken_live++ }
    if ($o -cne $r.typed) { $stats.offline_changed++ }
    if ($l -cne $r.typed) { $stats.live_changed++ }
    if ($l -ceq $o) { $stats.live_equals_offline++ } else {
      if ($o -cne $r.typed -and $l -ceq $r.typed) { $stats.lost_live++ } else { $stats.extra_live++ }
      $diffs.Add("$($r.typed)`t$($r.target)`t$o`t$l`t$($r.kinds)")
    }
  }
  "chunk {0,3}: {1,4} words, live==offline {2}/{3}, {4:n0} s" -f $stats.chunks, $stats.words, $stats.live_equals_offline, $stats.words, $sw.Elapsed.TotalSeconds
}
Get-Process AutoCorrect -ErrorAction SilentlyContinue | Stop-Process -Force

$pct = { param($a, $b) if ($b -gt 0) { [Math]::Round(100.0 * $a / $b, 2) } else { 0 } }
$summary = [ordered]@{
  settings = [ordered]@{ words = $Words; chunk = $Chunk; gap_ms = $GapMs; hold_ms = $HoldMs }
  counts = $stats
  live_equals_offline_pct = (& $pct $stats.live_equals_offline $stats.words)
  offline_fixed_pct = (& $pct $stats.offline_fixed $stats.typed_wrong)
  live_fixed_pct = (& $pct $stats.live_fixed $stats.typed_wrong)
  lost_of_offline_changes_pct = (& $pct $stats.lost_live $stats.offline_changed)
  seconds = [Math]::Round($sw.Elapsed.TotalSeconds)
}
$summary | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $Work 'replay_typing.json')
$diffs | Set-Content (Join-Path $Work 'replay_typing_diffs.tsv') -Encoding UTF8
$summary | ConvertTo-Json -Depth 4
"--- live/offline differences (first 60) ---"
$diffs | Select-Object -First 61
if ($stats.harness_errors -gt [Math]::Max(2, $stats.chunks / 5)) { Write-Host "too many chunks with a word-count mismatch"; exit 1 }
if ($MaxLostPercent -ge 0 -and $summary.lost_of_offline_changes_pct -gt $MaxLostPercent) {
  Write-Host "live path lost $($summary.lost_of_offline_changes_pct)% of offline fixes (limit $MaxLostPercent%)"; exit 1
}
"DONE"
