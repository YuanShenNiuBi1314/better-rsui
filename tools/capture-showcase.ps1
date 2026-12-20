param(
    [Parameter(Mandatory = $true)][string]$Page,
    [Parameter(Mandatory = $true)][string]$OutPath,
    [string]$Exe = "C:\Users\zhang\Doubao\chats\2026-12-11\new-chat\better-rsui-0.2-workplan\_targets\ws13\release\examples\showcase-engine.exe",
    [string]$Winshot = "C:\Users\zhang\Doubao\chats\2026-12-11\new-chat\ui-duel\winshot.ps1",
    [int]$DemoMs = 20000,
    [string]$Size = "1360x720",
    [string]$Mode = "screen"
)
# Launch the showcase-engine example on one page, capture a PrintWindow
# screenshot, then stop the process. Used by WS13 to produce
# docs/engine-showcase-<page>.png.
$ErrorActionPreference = "Stop"

Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class CapWin {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  public static IntPtr Find(uint targetPid, string prefix) {
    IntPtr best = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid != targetPid || !IsWindowVisible(h)) return true;
      var sb = new StringBuilder(256);
      GetWindowText(h, sb, 256);
      if (sb.ToString().StartsWith(prefix)) { best = h; return false; }
      return true;
    }, IntPtr.Zero);
    return best;
  }
}
"@

$env:RSUI_CORE_DEMO_MS = "$DemoMs"
$env:RSUI_CORE_PAGE = $Page
$env:RSUI_CORE_SIZE = $Size
$env:RSUI_CORE_LOG_DIR = (Split-Path -Parent $OutPath)

Get-Process -Name 'showcase-engine' -ErrorAction SilentlyContinue | ForEach-Object { $_.Kill() }
Start-Sleep -Milliseconds 400

$p = Start-Process -FilePath $Exe -PassThru
$hwnd = [IntPtr]::Zero
for ($i = 0; $i -lt 100 -and $hwnd -eq [IntPtr]::Zero -and -not $p.HasExited; $i++) {
    Start-Sleep -Milliseconds 100
    $p.Refresh()
    if (-not $p.HasExited) { $hwnd = [CapWin]::Find([uint32]$p.Id, "better-rsui · Showcase Engine") }
}
if ($hwnd -eq [IntPtr]::Zero) { throw "window for page '$Page' not found (exited=$($p.HasExited))" }

# Let the first frames settle before capturing.
Start-Sleep -Milliseconds 2500
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class CapFg {
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
  [DllImport("user32.dll")] public static extern bool SetActiveWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
}
"@
[CapFg]::ShowWindow($hwnd, 9) | Out-Null
# HWND_TOPMOST (-1), SWP_NOMOVE|SWP_NOSIZE|SWP_SHOWWINDOW (0x0001|0x0002|0x0040)
[CapFg]::SetWindowPos($hwnd, [IntPtr](-1), 0, 0, 0, 0, 0x0001 -bor 0x0002 -bor 0x0040) | Out-Null
[CapFg]::BringWindowToTop($hwnd) | Out-Null
$fg = [CapFg]::GetForegroundWindow()
[uint32]$fgPid = 0
[CapFg]::GetWindowThreadProcessId($fg, [ref]$fgPid) | Out-Null
$curThread = [CapFg]::GetCurrentThreadId()
$fgThread = [CapFg]::GetWindowThreadProcessId($fg, [ref]$fgPid)
[CapFg]::AttachThreadInput($curThread, $fgThread, $true) | Out-Null
[CapFg]::SetActiveWindow($hwnd) | Out-Null
[CapFg]::SetForegroundWindow($hwnd) | Out-Null
[CapFg]::AttachThreadInput($curThread, $fgThread, $false) | Out-Null
Start-Sleep -Milliseconds 800
& $Winshot -Hwnd $hwnd.ToInt64() -Path $OutPath -Mode $Mode
$p.Kill()
$p.WaitForExit(3000) | Out-Null
"captured $Page -> $OutPath (hwnd=$($hwnd.ToInt64()))"
