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
