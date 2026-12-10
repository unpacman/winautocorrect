# Hosts a text box in a real Win32 window for the live hook test. Writes its text to $Out when
# the file $DoneFlag appears, then exits.
param([string]$Out, [string]$DoneFlag, [switch]$Password, [string]$ReadyFlag)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public static class Fg { [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte sc, uint fl, UIntPtr ex); }
"@
$f = New-Object System.Windows.Forms.Form
$f.Text = if ($Password) { "AC Target Password" } else { "AC Target Text" }
$f.Width = 600; $f.Height = 300; $f.TopMost = $true; $f.StartPosition = 'CenterScreen'
$t = New-Object System.Windows.Forms.TextBox
$t.Multiline = -not $Password; $t.Dock = 'Fill'; $t.Font = New-Object System.Drawing.Font('Consolas', 14)
if ($Password) { $t.UseSystemPasswordChar = $true; $t.Dock = 'Top' }
$f.Controls.Add($t)
$f.Add_Shown({
  $f.Activate()
  # Alt key tap lets SetForegroundWindow succeed from a background process.
  [Fg]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); [Fg]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
  [void][Fg]::SetForegroundWindow($f.Handle); $t.Focus()
  Set-Content -Path $ReadyFlag -Value 'ready'
})
$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 300
$timer.Add_Tick({ if (Test-Path $DoneFlag) { [IO.File]::WriteAllText($Out, $t.Text); $timer.Stop(); $f.Close() } })
$timer.Start()
[void]$f.ShowDialog()
