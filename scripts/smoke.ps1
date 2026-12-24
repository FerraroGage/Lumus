# Installs, starts and removes the finished build, the way a person would.
$ErrorActionPreference = "Stop"
$setup = Resolve-Path "$PSScriptRoot\..\target\Luminaire-Setup-x64.exe"
$dir = "$env:LOCALAPPDATA\Programs\Luminaire"
$data = "$env:LOCALAPPDATA\Luminaire"
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Luminaire"
function Check($ok, $what) { if (-not $ok) { Get-Content "$env:TEMP\luminaire-setup.log" -ErrorAction SilentlyContinue; throw "FAILED: $what" }; "ok: $what" }

$p = Start-Process $setup "--silent" -Wait -PassThru
Check ($p.ExitCode -eq 0) "silent install"
Check (Test-Path "$dir\luminaire.exe") "app is in place"
Check (Test-Path $key) "listed in Installed apps"
Check ((Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -Filter "Luminaire.lnk").Count -eq 1) "Start menu shortcut"

$app = Start-Process "$dir\luminaire.exe" -PassThru
$up = $false
foreach ($i in 1..40) { Start-Sleep 1; try { if ((Invoke-WebRequest http://127.0.0.1:4517/health -UseBasicParsing).Content -eq "ok") { $up = $true; break } } catch {} }
Check $up "app starts and its local server answers"
Start-Sleep 6
Check (-not $app.HasExited) "app keeps running"
$app.Refresh()
Check ($app.MainWindowTitle -eq "Luminaire") "window is open"
if ($env:SHOT) {
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
  $bmp.Save($env:SHOT)
}

$p = Start-Process $setup "--silent" -Wait -PassThru
Check ($p.ExitCode -eq 0) "install over a running copy"
$p = Start-Process "$dir\uninstall.exe" "--uninstall --silent" -Wait -PassThru
Check ($p.ExitCode -eq 0) "silent uninstall"
foreach ($i in 1..20) { if (-not (Test-Path $dir)) { break }; Start-Sleep 1 }
Check (-not (Test-Path "$dir\luminaire.exe")) "app is removed"
Check (-not (Test-Path $key)) "no longer listed"
Check (Test-Path "$data\settings.json") "personal data is kept"
