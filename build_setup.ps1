# Builds Output\Video-Converter-Setup.exe. Needs Rust and Inno Setup 6.5 or newer:
#   winget install Rustlang.Rustup JRSoftware.InnoSetup
# Run: powershell -ExecutionPolicy Bypass -File build_setup.ps1
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-Ctarget-feature=+crt-static'              # no Visual C++ runtime needed on the other PC
    "--remap-path-prefix=$cargoHome=cargo"      # keeps this PC's folder and user names out of the exe
    "--remap-path-prefix=$PSScriptRoot=src"
    '-Clink-arg=/PDBALTPATH:%_PDB%'
) -join [char]0x1f
cargo build --release
if ($LASTEXITCODE) { throw 'cargo build failed' }

$iscc = "$env:LOCALAPPDATA\Programs", ${env:ProgramFiles(x86)}, $env:ProgramFiles |
    ForEach-Object { "$_\Inno Setup 6\ISCC.exe" } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup not found. Run: winget install JRSoftware.InnoSetup' }
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
& $iscc /Qp "/DAppVersion=$version" setup.iss
if ($LASTEXITCODE) { throw 'Inno Setup failed' }
Get-Item Output\Video-Converter-Setup.exe | Select-Object FullName, Length
