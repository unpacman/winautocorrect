# Opens every Settings section in the real GUI and saves a screenshot of each window.
param([string]$Exe, [string]$Dicts, [string]$Work, [int]$Dpi = 100)
$ErrorActionPreference = 'Continue'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public static class W { [StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rt,B; }
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); }
"@
$root = Join-Path $Work 'portable-gui'
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item $Exe (Join-Path $root 'AutoCorrect.exe') -Force
if (-not (Test-Path (Join-Path $root 'Dictionaries'))) { Copy-Item $Dicts (Join-Path $root 'Dictionaries') -Recurse }
$app = Join-Path $root 'AutoCorrect.exe'
$shots = Join-Path $Work 'shots'; New-Item -ItemType Directory -Force $shots | Out-Null
$sections = 'general','autocorrection','dictionary','languages','exclusions','startup','import-export','mcp','diagnostics','advanced','about'
$report = @()
foreach ($s in $sections) {
  $err = Join-Path $Work "gui_$s.err"
  $p = Start-Process $app -ArgumentList @('--portable-root', $root, 'settings', '--section', $s) -PassThru -RedirectStandardError $err
  $h = [IntPtr]::Zero
  for ($i=0; $i -lt 40; $i++) { Start-Sleep -Milliseconds 500; $p.Refresh(); if ($p.HasExited) { break }; if ($p.MainWindowHandle -ne [IntPtr]::Zero) { $h = $p.MainWindowHandle; break } }
  if ($h -eq [IntPtr]::Zero) {
    $report += "$s : NO WINDOW (exited=$($p.HasExited) code=$(if($p.HasExited){$p.ExitCode}))  stderr: $(Get-Content $err -Raw)"
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
    continue
  }
  [void][W]::SetForegroundWindow($h); Start-Sleep -Seconds 2
  $r = New-Object W+R; [void][W]::GetWindowRect($h, [ref]$r)
  $w = $r.Rt - $r.L; $ht = $r.B - $r.T
  $bmp = New-Object System.Drawing.Bitmap($w, $ht)
  $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path $shots "$s.png"))
  $pr = Get-Process -Id $p.Id
  $report += "$s : ok ${w}x${ht} ws=$([math]::Round($pr.WorkingSet64/1MB,1))MB"
  Stop-Process -Id $p.Id -Force
}
$report | Set-Content (Join-Path $Work 'gui_report.txt')
$report
