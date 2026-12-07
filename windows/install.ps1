# Builds and installs aegis for the current user. No administrator rights.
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

function Stop-Meter {
    $old = @(Get-Process power-meter -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $meter })
    if ($old) {
        $old | Stop-Process -Force
        $old | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
    }
}

if ($Uninstall) {
    Stop-Meter
    Remove-ItemProperty $run -Name 'aegis power-meter' -ErrorAction SilentlyContinue
    foreach ($f in $link, $meter, (Join-Path $bin 'aegis.exe')) {
        if (Test-Path $f) { Remove-Item $f }
    }
    "Uninstalled. Kept: $config (tariff) and $data (deleting it removes all history)."
    exit 0
}

$repo = Split-Path $PSScriptRoot
Push-Location $repo
try { cargo build --release } finally { Pop-Location }
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

Stop-Meter
New-Item -ItemType Directory -Force $bin, $config | Out-Null
Copy-Item "$repo\target\release\aegis.exe", "$repo\target\release\power-meter.exe" $bin

# Never overwrite a real tariff: it is the user's contract, not a default.
$tariff = Join-Path $config 'tariff'
if (Test-Path $tariff) {
    "tariff kept: $tariff"
} else {
    Copy-Item "$repo\config\tariff.example" $tariff
    "tariff installed (example rate - edit it): $tariff"
}

# The sampler starts with the session.
Set-ItemProperty $run -Name 'aegis power-meter' -Value "`"$meter`""
Start-Process $meter

# In Windows Terminal when it is there: the old console lacks some glyphs.
$exe = Join-Path $bin 'aegis.exe'
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
$wt = Get-Command wt.exe -ErrorAction SilentlyContinue
if ($wt) {
    $s.TargetPath = $wt.Source
    $s.Arguments = "-w new --size 110,34 --title aegis `"$exe`""
} else {
    $s.TargetPath = $exe
}
$s.Save()
"Installed. Open 'aegis' from the Start menu."
