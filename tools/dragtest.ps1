param(
  [string]$Exe = 'D:\my_projects\PD-Power-Mini\release\pd-power-mini.exe',
  [int]$FromX = 300,
  [int]$FromY = 20,
  [int]$Dx = 140,
  [int]$Dy = 90
)
$ErrorActionPreference = 'Continue'
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class DragTest {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
  [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  public const uint DOWN = 0x0002, UP = 0x0004;
}
"@

$p = Start-Process -FilePath $Exe -ArgumentList '--mock' -PassThru
Start-Sleep -Seconds 4
$p.Refresh()
if ($p.HasExited) { "app exited"; exit 1 }
$h = $p.MainWindowHandle
[DragTest]::ShowWindow($h, 9) | Out-Null
[DragTest]::BringWindowToTop($h) | Out-Null
[DragTest]::SetForegroundWindow($h) | Out-Null
Start-Sleep -Milliseconds 600

$r0 = New-Object DragTest+RECT
[DragTest]::GetWindowRect($h, [ref]$r0) | Out-Null
"window   : hwnd=$h  L=$($r0.Left) T=$($r0.Top) ($($r0.Right-$r0.Left)x$($r0.Bottom-$r0.Top))"
"foregrnd : $([DragTest]::GetForegroundWindow())"

$x = $r0.Left + $FromX
$y = $r0.Top + $FromY
[DragTest]::SetCursorPos($x, $y) | Out-Null
Start-Sleep -Milliseconds 200
$pt = New-Object DragTest+POINT
$pt.X = $x; $pt.Y = $y
"cursor   : ($x,$y)  windowUnder=$([DragTest]::WindowFromPoint($pt))"

[DragTest]::mouse_event([DragTest]::DOWN, 0, 0, 0, [IntPtr]::Zero)
Start-Sleep -Milliseconds 150
for ($i = 1; $i -le 12; $i++) {
  [DragTest]::SetCursorPos($x + [int]($Dx * $i / 12), $y + [int]($Dy * $i / 12)) | Out-Null
  Start-Sleep -Milliseconds 40
}
[DragTest]::mouse_event([DragTest]::UP, 0, 0, 0, [IntPtr]::Zero)
Start-Sleep -Milliseconds 500

$r1 = New-Object DragTest+RECT
[DragTest]::GetWindowRect($h, [ref]$r1) | Out-Null
"after    : L=$($r1.Left) T=$($r1.Top)"
"moved    : dx=$($r1.Left - $r0.Left) dy=$($r1.Top - $r0.Top)"
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
