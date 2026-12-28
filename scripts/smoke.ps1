# Installs, starts and removes the finished build, the way a person would.
$ErrorActionPreference = "Stop"
$setup = Resolve-Path "$PSScriptRoot\..\target\Lumus-Setup-x64.exe"
$dir = "$env:LOCALAPPDATA\Programs\Lumus"
$data = "$env:LOCALAPPDATA\Lumus"
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumus"
function Check($ok, $what) { if (-not $ok) { Get-Content "$env:TEMP\lumus-setup.log" -ErrorAction SilentlyContinue; throw "FAILED: $what" }; "ok: $what" }

$p = Start-Process $setup "--silent" -Wait -PassThru
Check ($p.ExitCode -eq 0) "silent install"
Check (Test-Path "$dir\lumus.exe") "app is in place"
Check (Test-Path $key) "listed in Installed apps"
Check ((Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -Filter "Lumus.lnk").Count -eq 1) "Start menu shortcut"

$app = Start-Process "$dir\lumus.exe" -PassThru
$up = $false
foreach ($i in 1..40) { Start-Sleep 1; try { if ((Invoke-WebRequest http://127.0.0.1:4517/health -UseBasicParsing).Content -eq "ok") { $up = $true; break } } catch {} }
Check $up "app starts and its local server answers"
Start-Sleep 6
Check (-not $app.HasExited) "app keeps running"
$app.Refresh()
Check ($app.MainWindowTitle -eq "Lumus") "window is open"
if ($env:SHOT) {
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
  $bmp.Save($env:SHOT)
}

$p = Start-Process $setup "--silent" -Wait -PassThru
Check ($p.ExitCode -eq 0) "install over a running copy"

# Lumus is closed here, so Claude Code's go-between has to open it.
Check (-not (Get-Process lumus -ErrorAction SilentlyContinue)) "nothing is running"
python "$PSScriptRoot\ask.py" "$dir\lumus.exe"
Check ($LASTEXITCODE -eq 0) "Claude Code can open Lumus and use its tools"
$app = Get-Process lumus
[void]$app.CloseMainWindow()
Check ($app.WaitForExit(20000)) "and it closes again"

# Live mode: its window opens over the desktop with the shortcut, and goes away again.
$file = "$data\settings.json"
$set = Get-Content $file -Raw | ConvertFrom-Json
$set.live.on = $true
$set | ConvertTo-Json -Depth 20 | Set-Content $file -Encoding utf8NoBOM
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Live {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w, out Rect r);
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr w, int i);
  [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr w, uint m, IntPtr a, IntPtr b);
  public static void Close(string title) { PostMessage(FindWindow(null, title), 0x10, IntPtr.Zero, IntPtr.Zero); }
  public struct Rect { public int L, T, R, B; }
  public static int Width() { Rect r; IntPtr w = FindWindow(null, "Lumus live"); return w == IntPtr.Zero ? -1 : GetWindowRect(w, out r) ? r.R - r.L : -2; }
  public static bool InFront() { return GetForegroundWindow() == FindWindow(null, "Lumus live"); }
  public static bool ClicksPass() { return (GetWindowLong(FindWindow(null, "Lumus live"), -20) & 0x20) != 0; }
  public static void Press(params byte[] k) { foreach (byte b in k) keybd_event(b, 0, 0, UIntPtr.Zero); Array.Reverse(k); foreach (byte b in k) keybd_event(b, 0, 2, UIntPtr.Zero); }
}
"@
$app = Start-Process "$dir\lumus.exe" -PassThru
foreach ($i in 1..30) { Start-Sleep 1; if ([Live]::Width() -ge 0) { break } }
Start-Sleep 4
$small = [Live]::Width()
Check ($small -ge 0 -and $small -lt 200) "live mode waits out of the way ($small)"
[Live]::Press(0x11, 0x12, 0x4C)
Start-Sleep 3
$wide = [Live]::Width()
if ($env:SHOT) {
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
  $bmp.Save(($env:SHOT -replace "window", "live"))
}
Check ($wide -ge 1000) "the shortcut opens it over the desktop ($wide)"
Check ([Live]::ClicksPass() -and -not [Live]::InFront()) "it does not get in the way of the mouse and keyboard"
[Live]::Press(0x1B)
Start-Sleep 3
Check ([Live]::Width() -lt 200) "Esc closes it"
foreach ($title in "Lumus", "Lumus live") {
  [Live]::Close($title)
  Check ($app.WaitForExit(20000)) "closing the window '$title' ends Lumus"
  if ($title -eq "Lumus") {
    $app = Start-Process "$dir\lumus.exe" -PassThru
    foreach ($i in 1..30) { Start-Sleep 1; if ([Live]::Width() -ge 0) { break } }
    Start-Sleep 4
  }
}

# A pretend release with the same installer in it, to see an update arrive and install by itself.
$fake = Join-Path $env:TEMP "lumus-fake-github"
New-Item "$fake\repos\FerraroGage\lumus" -ItemType Directory -Force | Out-Null
Copy-Item $setup "$fake\setup.exe"
$sha = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
$at = "http://127.0.0.1:8099"
ConvertTo-Json -Depth 5 -InputObject @(@{ tag_name = "v9.9.9"; draft = $false; prerelease = $false; body = "Test"; html_url = $at
  assets = @(@{ name = "Lumus-Setup-x64.exe"; size = (Get-Item $setup).Length; digest = "sha256:$sha"; browser_download_url = "$at/setup.exe" }) }) |
  Set-Content "$fake\repos\FerraroGage\lumus\releases" -Encoding utf8NoBOM
$web = Start-Process python "-m http.server 8099 --bind 127.0.0.1 --directory `"$fake`"" -PassThru
$env:LUMUS_GITHUB_API = $at
$app = Start-Process "$dir\lumus.exe" -PassThru
$got = $false
foreach ($i in 1..60) { Start-Sleep 1; if (Select-String "$data\logs\*" -Pattern "version 9.9.9 is downloaded" -Quiet) { $got = $true; break } }
if (-not $got) { Get-Content "$data\logs\*" -Tail 30 }
Check $got "update downloads in the background"
$before = (Get-Item "$dir\install.json").LastWriteTimeUtc
$app.Refresh(); [void]$app.CloseMainWindow()
$new = $false
foreach ($i in 1..60) { Start-Sleep 1; if ((Test-Path "$dir\install.json") -and (Get-Item "$dir\install.json").LastWriteTimeUtc -gt $before) { $new = $true; break } }
Check $new "update installs when the app closes"
Start-Sleep 3
Check (-not (Get-Process lumus -ErrorAction SilentlyContinue)) "and does not open it again"
Stop-Process $web
Remove-Item Env:LUMUS_GITHUB_API
$p = Start-Process "$dir\uninstall.exe" "--uninstall --silent" -Wait -PassThru
Check ($p.ExitCode -eq 0) "silent uninstall"
foreach ($i in 1..20) { if (-not (Test-Path $dir)) { break }; Start-Sleep 1 }
Check (-not (Test-Path "$dir\lumus.exe")) "app is removed"
Check (-not (Test-Path $key)) "no longer listed"
Check (Test-Path "$data\settings.json") "personal data is kept"
