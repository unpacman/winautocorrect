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
# Runner has only the GDI OpenGL 1.1 driver: drop in Mesa llvmpipe (software GL 4.x) next to the exe.
# This is a CI-only measure to be able to render the GUI; end users use their GPU driver.
if ($env:USE_MESA -eq '1') {
  $m = Join-Path $Work 'mesa'; New-Item -ItemType Directory -Force $m | Out-Null
  $rel = gh api repos/pal1000/mesa-dist-win/releases/latest | ConvertFrom-Json
  $asset = $rel.assets | Where-Object { $_.name -match 'release-msvc\.7z$' } | Select-Object -First 1
  Invoke-WebRequest $asset.browser_download_url -OutFile (Join-Path $m 'mesa.7z')
  & 7z x (Join-Path $m 'mesa.7z') "-o$m" -y | Out-Null
  Get-ChildItem $m -Recurse -Filter *.dll | Select-Object -First 30 | ForEach-Object { $_.FullName } | Set-Content (Join-Path $Work 'mesa_files.txt')
  $x64 = Get-ChildItem $m -Recurse -Directory -Filter x64 | Select-Object -First 1
  Copy-Item (Join-Path $x64.FullName '*.dll') $root -Force
  $env:GALLIUM_DRIVER = 'llvmpipe'
  $env:MESA_GL_VERSION_OVERRIDE = '4.5COMPAT'
}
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
  # winit exposes a tiny helper window as MainWindowHandle, so capture the whole desktop instead.
  $vs = [System.Windows.Forms.SystemInformation]::VirtualScreen
  $bmp = New-Object System.Drawing.Bitmap($vs.Width, $vs.Height)
  $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($vs.Left, $vs.Top, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path $shots "$s.png")); $w = $vs.Width; $ht = $vs.Height
  $pr = Get-Process -Id $p.Id
  $report += "$s : ok ${w}x${ht} ws=$([math]::Round($pr.WorkingSet64/1MB,1))MB"
  Get-Process AutoCorrect -ErrorAction SilentlyContinue | Stop-Process -Force   # also the fallback-renderer child
}
$report | Set-Content (Join-Path $Work 'gui_report.txt')
$report
