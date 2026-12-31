[CmdletBinding()]
param([switch]$Release, [switch]$Check, [switch]$Offline)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $root
$target = Join-Path $root 'target'
$env:CARGO_TARGET_DIR = $target
$env:CMAKE_BUILD_PARALLEL_LEVEL = '4'
$env:CARGO_BUILD_JOBS = '4'
if (-not (Get-Command ninja.exe -ErrorAction SilentlyContinue)) {
    $finder = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio\Installer\vswhere.exe'
    $vs = & $finder -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    $ninja = Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja'
    if (-not (Test-Path -LiteralPath "$ninja\ninja.exe")) { throw 'Install Ninja or the Visual Studio C++ CMake tools.' }
    $env:PATH = "$ninja;$env:PATH"
}
$pin = Get-Content -Raw -LiteralPath "$PSScriptRoot\cef.json" | ConvertFrom-Json
$sdk = if ($env:FERRUM_SDK_CACHE) { [IO.Path]::GetFullPath($env:FERRUM_SDK_CACHE) } else { Join-Path $target 'sdk' }
$archive = Join-Path $sdk $pin.name
$directory = Join-Path $sdk ($pin.name -replace '\.tar\.bz2$', '')
$env:CEF_PATH = Join-Path $sdk $pin.sha256.Substring(0,16)
$stamp = Join-Path $env:CEF_PATH 'archive.json'
if (-not (Test-Path -LiteralPath $stamp)) {
    New-Item -ItemType Directory -Force -Path $sdk | Out-Null
    if (-not (Test-Path -LiteralPath $archive)) {
        if ($Offline) { throw 'Cannot find the pinned CEF archive in target\sdk.' }
        $uri = 'https://cef-builds.spotifycdn.com/' + $pin.name.Replace('+', '%2B')
        curl.exe --proto '=https' --proto-redir '=https' --fail --location --retry 2 -o "$archive.part" $uri
        if ($LASTEXITCODE) { throw 'CEF download failed.' }
        if ((Get-FileHash -LiteralPath "$archive.part" -Algorithm SHA256).Hash -ne $pin.sha256) { throw 'Untrusted CEF archive.' }
        Move-Item -LiteralPath "$archive.part" -Destination $archive
    }
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $pin.sha256) { throw 'CEF SHA-256 mismatch.' }
    tar.exe -xf $archive -C $sdk
    if ($LASTEXITCODE) { throw 'CEF extraction failed.' }
    # The cef-dll-sys build script expects a flat, pre-extracted CEF_PATH.
    New-Item -ItemType Directory -Path $env:CEF_PATH -Force | Out-Null
    foreach ($subdir in 'Release','Resources') {
        Get-ChildItem -LiteralPath "$directory\$subdir" | Copy-Item -Destination $env:CEF_PATH -Recurse -Force
    }
    foreach ($item in 'CMakeLists.txt','cmake','include','libcef_dll','CREDITS.html','LICENSE.txt') {
        Copy-Item -LiteralPath "$directory\$item" -Destination $env:CEF_PATH -Recurse -Force
    }
    Copy-Item -LiteralPath "$PSScriptRoot\cef.json" -Destination $stamp -Force
}
if ((Get-FileHash -LiteralPath $stamp).Hash -ne (Get-FileHash -LiteralPath "$PSScriptRoot\cef.json").Hash) {
    throw 'CEF cache manifest does not match the repository pin.'
}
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
cargo build -p ferrum @flags
if ($LASTEXITCODE) { throw 'Browser build failed.' }
Copy-Item -LiteralPath "$env:CEF_PATH\bootstrap.exe" -Destination "$target\$mode\Ferrum.exe" -Force
Write-Host "Built $target\$mode\Ferrum.exe"
