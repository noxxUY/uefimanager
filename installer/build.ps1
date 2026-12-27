# Builds target\dist\uefimanager.exe and its installer. Needs Rust and Inno Setup 6.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)

$version = (cargo metadata --no-deps --format-version 1 --locked | ConvertFrom-Json).packages[0].version
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }

# Keep the paths of this computer out of the program.
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-Ctarget-feature=+crt-static'
    "--remap-path-prefix=$cargoHome=cargo"
    "--remap-path-prefix=$PWD=uefimanager"
) -join [char]0x1f
cargo build --release --locked --target-dir target\dist-build
if ($LASTEXITCODE) { throw 'The build failed.' }
New-Item -ItemType Directory -Force target\dist | Out-Null
Copy-Item target\dist-build\release\uefimanager.exe target\dist

$iscc = @("$env:LOCALAPPDATA\Programs", ${env:ProgramFiles(x86)}, $env:ProgramFiles) |
    ForEach-Object { "$_\Inno Setup 6\ISCC.exe" } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Install Inno Setup 6 first: winget install JRSoftware.InnoSetup' }
& $iscc /Q "/DVersion=$version" installer\uefimanager.iss
if ($LASTEXITCODE) { throw 'The installer could not be built.' }
Get-ChildItem target\dist
