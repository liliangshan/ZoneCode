param(
    [Parameter(Mandatory=$true, Position=0)][int]$ProbePid,
    [Parameter(Mandatory=$true, Position=1)][string]$Destination
)

# Capture one known WebView2 test window only. Do not substitute a desktop or browser screenshot.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

/// <summary>Window-only capture for the locally launched preview test process.</summary>
public static class PreviewWindow {
    /// <summary>Physical screen bounds returned by user32.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct Bounds { public int Left, Top, Right, Bottom; }
    /// <summary>Request physical coordinates for monitors with different scale factors.</summary>
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    /// <summary>Return the window's current owning process.</summary>
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    /// <summary>Check that the native window is shown.</summary>
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    /// <summary>Reject minimized windows.</summary>
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
    /// <summary>Return the active window.</summary>
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    /// <summary>Measure the window, including its frame.</summary>
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Bounds bounds);
    /// <summary>Draw the identified window into a dedicated bitmap.</summary>
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr dc, uint flags);
}
'@
$process = Get-Process -Id $ProbePid
$handle = $process.MainWindowHandle
$owner = [uint32]0
[void][PreviewWindow]::GetWindowThreadProcessId($handle, [ref]$owner)
if ($owner -ne $ProbePid -or $process.ProcessName -ne 'zonecode' -or
    $process.MainWindowTitle -notlike 'ZoneCode*Same-page preview*' -or
    -not [PreviewWindow]::IsWindowVisible($handle) -or [PreviewWindow]::IsIconic($handle) -or
    [PreviewWindow]::GetForegroundWindow() -ne $handle) {
    throw 'Probe window is not the visible foreground window.'
}
[void][PreviewWindow]::SetThreadDpiAwarenessContext([IntPtr](-4))
$rect = New-Object PreviewWindow+Bounds
if (-not [PreviewWindow]::GetWindowRect($handle, [ref]$rect)) { throw 'No probe window bounds.' }
$bitmap = [System.Drawing.Bitmap]::new(($rect.Right-$rect.Left), ($rect.Bottom-$rect.Top))
try {
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
        $dc = $graphics.GetHdc()
        try {
            if (-not [PreviewWindow]::PrintWindow($handle, $dc, 2)) { throw 'PrintWindow failed.' }
        } finally { $graphics.ReleaseHdc($dc) }
    } finally { $graphics.Dispose() }
    $bitmap.Save($Destination, [System.Drawing.Imaging.ImageFormat]::Png)
} finally { $bitmap.Dispose() }
Write-Output $handle.ToInt64()
