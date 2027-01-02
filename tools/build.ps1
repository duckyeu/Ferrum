[CmdletBinding()]
param([switch]$Release, [switch]$Check, [switch]$Offline, [switch]$Smoke)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $root
$target = Join-Path $root 'target'
. "$PSScriptRoot\sdk.ps1"
$rust = @(rustc -vV)
if ($LASTEXITCODE -or $rust -notcontains 'host: x86_64-pc-windows-msvc' -or $env:CARGO_BUILD_TARGET) {
    throw 'Build from a Windows x64 MSVC Rust toolchain without a CARGO_BUILD_TARGET override.'
}
if ($env:FLATPAK -or $env:NIX_CEF_BINARY) { throw 'Platform CEF overrides are incompatible with this Windows build.' }
$env:CARGO_TARGET_DIR = $target
if (!$env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = '2' }
if (!$env:CMAKE_BUILD_PARALLEL_LEVEL) { $env:CMAKE_BUILD_PARALLEL_LEVEL = '2' }
if (-not (Get-Command ninja.exe -ErrorAction SilentlyContinue)) {
    $finder = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio\Installer\vswhere.exe'
    $vs = & $finder -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    $ninja = Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja'
    if (-not (Test-Path -LiteralPath "$ninja\ninja.exe")) { throw 'Install Ninja or the Visual Studio C++ CMake tools.' }
    $env:PATH = "$ninja;$env:PATH"
}
$cache = if ($env:FERRUM_SDK_CACHE) { [IO.Path]::GetFullPath($env:FERRUM_SDK_CACHE) } else { Join-Path $target 'sdk' }
$env:CEF_PATH = Initialize-FerrumSdk -Cache $cache -Offline:$Offline
$flags = @('--locked')
if ($Offline) { $flags += '--offline' }
if ($Check) {
    cargo fmt --all -- --check
    if ($LASTEXITCODE) { throw 'Formatting check failed.' }
    cargo clippy --workspace --all-targets @flags -- -D warnings
    if ($LASTEXITCODE) { throw 'Clippy failed.' }
    cargo test --workspace @flags
    if ($LASTEXITCODE) { throw 'Tests failed.' }
}
$mode = 'debug'
if ($Release) { $flags += '--release'; $mode = 'release' }
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
if ($Release) {
    # A fresh Windows has no Visual C++ runtime, and nobody needs to know where this was
    # built. Later paths win, so the more exact ones come last.
    $homes = @(@($env:USERPROFILE,'~'), @($cargo,'cargo'), @($root,'ferrum'))
    $maps = $homes | ForEach-Object { "--remap-path-prefix=$($_[0])=$($_[1])" }
    $env:CARGO_ENCODED_RUSTFLAGS = (@('-Ctarget-feature=+crt-static') + $maps) -join [char]0x1f
}
try {
    cargo build -p ferrum -p ferrum-launcher @flags
    if ($LASTEXITCODE) { throw 'Browser build failed.' }
} finally {
    Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
}
Copy-Item -LiteralPath "$env:CEF_PATH\bootstrap.exe" -Destination "$target\$mode\Ferrum.exe" -Force
Write-Host "Built $target\$mode\Ferrum.exe"
if ($Smoke) {
    # The driver is the same for every build. It runs each case on a desktop of its own.
    $driver = @('--locked')
    if ($Offline) { $driver += '--offline' }
    cargo run -p browser-tests @driver -- --exe "$target\$mode\Ferrum.exe"
    if ($LASTEXITCODE) { throw 'The browser did not pass its tests.' }
}
