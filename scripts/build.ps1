# Builds the app and the installer on Windows. Output: Lumus-Setup-x64.exe
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot
Set-Location $root
function Run { & $args[0] $args[1..($args.Length - 1)]; if ($LASTEXITCODE) { throw "$($args -join ' ') failed" } }

Push-Location ui; Run npm.cmd ci; Run npm.cmd run build; Pop-Location
Run cargo build --release --locked -p lumus
$stage = Join-Path $root "target\stage"
if (Test-Path $stage) { Remove-Item $stage -Recurse }
New-Item $stage -ItemType Directory | Out-Null
Copy-Item target\release\lumus.exe $stage
Copy-Item LICENSE (Join-Path $stage "LICENSE.txt")
Run python scripts\notices.py (Join-Path $stage "third-party-licenses.txt")
Compress-Archive "$stage\*" target\payload.zip -Force

$env:LUMUS_PAYLOAD = Join-Path $root "target\payload.zip"
$env:LUMUS_VERSION = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
Run cargo build --release --locked --manifest-path installer\Cargo.toml
Copy-Item installer\target\release\lumus-setup.exe target\Lumus-Setup-x64.exe
Get-Item target\Lumus-Setup-x64.exe | Select-Object Name, Length
