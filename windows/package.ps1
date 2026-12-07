# Builds the download for a GitHub release: target\aegis-<version>-windows-x64.zip
#   powershell -ExecutionPolicy Bypass -File windows\package.ps1
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
Set-Location $repo

$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "(.+?)"').Groups[1].Value
$name = "aegis-$version-windows-x64"
$out = Join-Path $repo "target\$name"

# RUSTFLAGS replaces the flags in .cargo\config.toml, so crt-static is repeated.
# The remaps keep this PC's user name and folders out of the programs.
$env:RUSTFLAGS = "-C target-feature=+crt-static --remap-path-prefix=$cargoHome=cargo --remap-path-prefix=$repo=aegis"
cargo build --release --locked --target-dir target\package
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

if (Test-Path $out) { Remove-Item $out -Recurse }
New-Item -ItemType Directory $out | Out-Null
Copy-Item target\package\release\aegis.exe, target\package\release\aegis-app.exe, target\package\release\power-meter.exe, `
    windows\install.ps1, config\tariff.example, LICENSE $out

# The licenses of everything compiled in.
$text = @('ascii-magic-art', (Get-Content vendor\ascii-magic\LICENSE -Raw), (Get-Content vendor\ascii-magic\NOTICE -Raw))
$text += "`n==== JetBrains Mono (OFL-1.1)", (Get-Content assets\font\OFL.txt -Raw -Encoding UTF8)
$crates = cargo tree --locked -e normal --prefix none -f '{p}|{l}' |
    ForEach-Object { $_ -replace ' \(.*\)\|', '|' -replace ' \(\*\)$', '' } |
    Where-Object { $_ -notmatch '^aegis ' } | Sort-Object -Unique
if ($LASTEXITCODE -ne 0) { throw 'cargo tree failed' }
foreach ($c in $crates) {
    $id, $license = $c -split '\|'
    $text += "`n==== $id ($license)"
    $dir = Join-Path $cargoHome ('registry\src\*\' + ($id -replace ' v', '-') + '\*')
    Get-ChildItem $dir -File | Where-Object { $_.Name -match '^(LICEN[CS]E|COPYING|NOTICE)' } |
        ForEach-Object { $text += Get-Content $_.FullName -Raw -Encoding UTF8 }
}
$text | Out-File "$out\THIRD-PARTY.txt" -Encoding utf8

$zip = "$out.zip"
Compress-Archive "$out\*" $zip -Force
"$zip"
"SHA256 $((Get-FileHash $zip).Hash)"
