param(
  [string]$Exe = 'D:\my_projects\PD-Power-Mini\target\release\pd-power-mini.exe',
  [string]$Out = 'D:\my_projects\PD-Power-Mini\target\shot.png',
  [string]$AppArgs = '--mock',
  [int]$WaitSec = 7,
  [int]$PosX = 40,
  [int]$PosY = 30
)
$ErrorActionPreference = 'Continue'
$p = Start-Process -FilePath $Exe -ArgumentList $AppArgs -PassThru
Start-Sleep -Seconds $WaitSec
$p.Refresh()
if ($p.HasExited) { "app exited early"; exit 1 }
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class W32 {
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
  [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
}
"@
$h = $p.MainWindowHandle
[W32]::ShowWindow($h, 9) | Out-Null
[W32]::SetWindowPos($h, [IntPtr]::Zero, $PosX, $PosY, 0, 0, 0x0001 -bor 0x0004) | Out-Null
[W32]::BringWindowToTop($h) | Out-Null
[W32]::SetForegroundWindow($h) | Out-Null
Start-Sleep -Milliseconds 1200
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
"shot: $Out"
