# Installs aegis for the current user. No administrator rights. In the release
# download it uses the programs next to it; in the repository it builds them.
#   powershell -ExecutionPolicy Bypass -File windows\install.ps1
#   powershell -ExecutionPolicy Bypass -File windows\install.ps1 -Uninstall
param([switch]$Uninstall)
$ErrorActionPreference = 'Stop'

$bin = Join-Path $env:LOCALAPPDATA 'Programs\aegis'
$data = Join-Path $env:LOCALAPPDATA 'aegis'
$config = Join-Path $env:APPDATA 'aegis'
$link = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\aegis.lnk'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$meter = Join-Path $bin 'power-meter.exe'

$app = Join-Path $bin 'aegis-app.exe'

function Stop-Aegis {
    $old = @(Get-Process power-meter, aegis-app -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -in $meter, $app })
    if ($old) {
        $old | Stop-Process -Force
        $old | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
    }
}

if ($Uninstall) {
    Stop-Aegis
    Remove-ItemProperty $run -Name 'aegis power-meter', 'aegis' -ErrorAction SilentlyContinue
    foreach ($f in $link, $meter, $app, (Join-Path $bin 'aegis.exe')) {
        if (Test-Path $f) { Remove-Item $f }
    }
    "Uninstalled. Kept: $config (tariff) and $data (deleting it removes all history)."
    exit 0
}

if (Test-Path (Join-Path $PSScriptRoot 'aegis.exe')) {
    $from = $PSScriptRoot
    $example = Join-Path $PSScriptRoot 'tariff.example'
} else {
    $repo = Split-Path $PSScriptRoot
    Push-Location $repo
    try { cargo build --release } finally { Pop-Location }
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    $from = Join-Path $repo 'target\release'
    $example = Join-Path $repo 'config\tariff.example'
}

Stop-Aegis
New-Item -ItemType Directory -Force $bin, $config | Out-Null
foreach ($f in 'aegis.exe', 'aegis-app.exe', 'power-meter.exe') {
    Copy-Item (Join-Path $from $f) $bin
    # Downloaded files are marked, and Windows would ask at every logon.
    Unblock-File (Join-Path $bin $f)
}

# Never overwrite a real tariff: it is the user's contract, not a default.
$tariff = Join-Path $config 'tariff'
if (Test-Path $tariff) {
    "tariff kept: $tariff"
} else {
    Copy-Item $example $tariff
    "tariff installed (example rate - edit it): $tariff"
}

# The sampler and the icon by the clock start with the session.
Set-ItemProperty $run -Name 'aegis power-meter' -Value "`"$meter`""
Set-ItemProperty $run -Name 'aegis' -Value "`"$app`" --tray"
Start-Process $meter
Start-Process $app -ArgumentList '--tray'

$s = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
$s.TargetPath = $app
$s.Arguments = '' # older versions opened Windows Terminal here
$s.Save()
"Installed. Open 'aegis' from the Start menu, with Ctrl+Alt+P, or from its icon by the clock."
