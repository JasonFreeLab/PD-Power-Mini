# 只截「客户区」（不含 Windows 边框/阴影），并量出内容到客户区四边的像素距离。
#
# 用法:  powershell -File tools\measure-client.ps1 [-Exe path] [-Out png]
param(
    [string]$Exe = 'D:\my_projects\PD-Power-Mini\target\release\pd-power-mini.exe',
    [string]$Out = 'D:\my_projects\PD-Power-Mini\target\measure-client.png',
    [string]$AppArgs = '--mock',
    [int]$WaitSec = 6
)
$ErrorActionPreference = 'Continue'
Add-Type @"
using System;using System.Runtime.InteropServices;
public class Cli {
  [StructLayout(LayoutKind.Sequential)] public struct RECT{public int L,T,R,B;}
  [StructLayout(LayoutKind.Sequential)] public struct POINT{public int X,Y;}
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
}
"@
$p = Start-Process -FilePath $Exe -ArgumentList $AppArgs -PassThru
Start-Sleep -Seconds $WaitSec
$p.Refresh()
if ($p.HasExited) { "app exited"; exit 1 }
$h = $p.MainWindowHandle
[Cli]::ShowWindow($h, 9) | Out-Null
[Cli]::SetForegroundWindow($h) | Out-Null
Start-Sleep -Milliseconds 900

$cr = New-Object Cli+RECT
[Cli]::GetClientRect($h, [ref]$cr) | Out-Null
$pt = New-Object Cli+POINT
[Cli]::ClientToScreen($h, [ref]$pt) | Out-Null
$w = $cr.R - $cr.L
$hh = $cr.B - $cr.T

Add-Type -AssemblyName System.Drawing
$bmp = New-Object System.Drawing.Bitmap $w, $hh
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($pt.X, $pt.Y, 0, 0, $bmp.Size)
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue

"client capture: $Out ($w x $hh)"
