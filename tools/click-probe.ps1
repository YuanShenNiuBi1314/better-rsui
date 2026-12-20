param(
    [Parameter(Mandatory = $true)][string]$Page,
    [Parameter(Mandatory = $true)][int]$X,
    [Parameter(Mandatory = $true)][int]$Y,
    [string]$OutPath,
    [string]$Exe = "C:\Users\zhang\Doubao\chats\2026-12-11\new-chat\better-rsui-0.2-workplan\_shared-target\release\examples\showcase-engine.exe",
    [string]$Winshot = "C:\Users\zhang\Doubao\chats\2026-12-11\new-chat\ui-duel\winshot.ps1"
)
# Drive one real Win32 click through the engine's message path (PostMessage
# WM_LBUTTONDOWN/UP at client coords) without moving the physical cursor,
# optionally capture the resulting frame.
$ErrorActionPreference = "Stop"
Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public static class CapClick {
  public delegate bool EP(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EP cb, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, UIntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref P p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
  public struct P { public int X, Y; }
  public static IntPtr Find(uint targetPid, string prefix) {
    IntPtr best = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid != targetPid || !IsWindowVisible(h)) return true;
      var sb = new StringBuilder(256); GetWindowText(h, sb, 256);
      if (sb.ToString().StartsWith(prefix)) { best = h; return false; }
      return true;
    }, IntPtr.Zero);
    return best;
  }
}
"@

$env:RSUI_CORE_DEMO_MS = "20000"
$env:RSUI_CORE_PAGE = $Page
$env:RSUI_CORE_SIZE = "1360x720"

Get-Process -Name 'showcase-engine' -ErrorAction SilentlyContinue | ForEach-Object { $_.Kill() }
Start-Sleep -Milliseconds 400
$p = Start-Process -FilePath $Exe -PassThru
$hwnd = [IntPtr]::Zero
for ($i = 0; $i -lt 100 -and $hwnd -eq [IntPtr]::Zero -and -not $p.HasExited; $i++) {
    Start-Sleep -Milliseconds 100
    $p.Refresh()
    if (-not $p.HasExited) { $hwnd = [CapClick]::Find([uint32]$p.Id, "better-rsui · Showcase Engine") }
}
if ($hwnd -eq [IntPtr]::Zero) { throw "window not found" }
Start-Sleep -Milliseconds 1500

[CapClick]::BringWindowToTop($hwnd) | Out-Null
[CapClick]::SetForegroundWindow($hwnd) | Out-Null
Start-Sleep -Milliseconds 300

$pt = [CapClick+P]@{ X = $X; Y = $Y }
[CapClick]::ClientToScreen($hwnd, [ref]$pt) | Out-Null
[CapClick]::SetCursorPos($pt.X, $pt.Y) | Out-Null
Start-Sleep -Milliseconds 150
[CapClick]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)  # left down
[CapClick]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)  # left up
Start-Sleep -Milliseconds 700

if ($OutPath) {
    & $Winshot -Hwnd $hwnd.ToInt64() -Path $OutPath -Mode screen
}
$p.Kill()
$p.WaitForExit(3000) | Out-Null
"clicked ($X,$Y) on page '$Page'"
