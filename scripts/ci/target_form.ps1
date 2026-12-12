# Hosts a text box in a real Win32 window for the live hook test. Writes its text to $Out when
# the file $DoneFlag appears, then exits.
param([string]$Out, [string]$DoneFlag, [switch]$Password, [string]$ReadyFlag, [switch]$Chat)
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
# -Chat: a chat-style box. Enter "sends" the line (appends it to SENT and clears the box) and
# Tab moves to a second field that already holds "keep" (Tab selects all of it, as in real forms).
$script:sent = New-Object System.Collections.Generic.List[string]
if ($Chat) {
  $t.Multiline = $false; $t.Dock = 'Top'; $t.AcceptsTab = $false; $t.TabIndex = 0
  $t2 = New-Object System.Windows.Forms.TextBox
  $t2.Dock = 'Bottom'; $t2.Text = 'keep'; $t2.TabIndex = 1; $t2.Font = $t.Font
  $f.Controls.Add($t2)
  $t.Add_KeyDown({ param($s, $e) if ($e.KeyCode -eq 'Return') { $script:sent.Add($t.Text); $t.Clear(); $e.SuppressKeyPress = $true } })
}
$f.Add_Shown({
  $f.Activate()
  # Alt key tap lets SetForegroundWindow succeed from a background process.
  [Fg]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); [Fg]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
  [void][Fg]::SetForegroundWindow($f.Handle); $t.Focus()
  Set-Content -Path $ReadyFlag -Value 'ready'
})
$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 300
$timer.Add_Tick({ if (Test-Path $DoneFlag) {
  $txt = if ($Chat) { 'SENT[' + ($script:sent -join '|') + '] BOX[' + $t.Text + '] NEXT[' + $t2.Text + ']' } else { $t.Text }
  [IO.File]::WriteAllText($Out, $txt); $timer.Stop(); $f.Close() } })
$timer.Start()
[void]$f.ShowDialog()
