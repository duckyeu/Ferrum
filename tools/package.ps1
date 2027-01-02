[CmdletBinding()]
# -Public makes the folder that tools/release.ps1 publishes. Without it the package says that it
# is for local checks only.
param([switch]$Offline, [switch]$Smoke, [switch]$Public)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$project = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $project
. "$PSScriptRoot\sdk.ps1"
& "$PSScriptRoot\build.ps1" -Release -Check -Offline:$Offline
$cef = $env:CEF_PATH
$pin = Get-Content -Raw -LiteralPath "$PSScriptRoot\cef.json" | ConvertFrom-Json
$metadata = cargo metadata --format-version 1 --offline --locked --filter-platform x86_64-pc-windows-msvc
if ($LASTEXITCODE) { throw 'Unable to resolve locked license metadata.' }
$metadata = $metadata | ConvertFrom-Json
$version = ($metadata.packages | Where-Object { !$_.source -and $_.name -eq 'ferrum' }).version
$revision = git rev-parse --verify HEAD
if ($LASTEXITCODE) { throw 'A source revision is required for a versioned package.' }
$changes = @(git status --porcelain --untracked-files=normal)
if ($LASTEXITCODE) { throw 'Could not identify source state.' }
if ($Public -and $changes.Count) { throw 'A public package needs a clean source tree.' }
$kind = if ($Public) { 'stable' } else { 'dev' }
$dist = Join-Path $project 'dist'
$null = New-Item -ItemType Directory -Force -Path $dist
$stageName = 'stage-' + [Guid]::NewGuid().ToString('N').Substring(0,16)
$stage = Join-Path $dist $stageName
$null = New-Item -ItemType Directory -Path $stage
$utf8 = [Text.UTF8Encoding]::new($false)

. "$PSScriptRoot\notices.ps1"

try {
    # Use files from the verified distribution. Never recursively package the
    # Cargo output tree, which can include unrelated tooling, PDBs or stale DLLs.
    Copy-Item -LiteralPath "$project\target\release\ferrum.dll" -Destination $stage
    Copy-Item -LiteralPath "$cef\bootstrap.exe" -Destination "$stage\Ferrum.exe"
    Copy-Item -LiteralPath "$project\target\release\ferrum-launcher.exe" -Destination "$stage\Install-Ferrum.exe"
    foreach ($name in @(
        'chrome_elf.dll','libcef.dll','icudtl.dat','v8_context_snapshot.bin','resources.pak',
        'chrome_100_percent.pak','chrome_200_percent.pak','d3dcompiler_47.dll','dxcompiler.dll',
        'vk_swiftshader.dll','vk_swiftshader_icd.json','vulkan-1.dll','LICENSE.txt','CREDITS.html'
    )) { Copy-Item -LiteralPath (Join-Path $cef $name) -Destination $stage }
    Copy-Item -LiteralPath "$cef\locales" -Destination $stage -Recurse
    Write-RustNotices -Metadata $metadata -Stage $stage
    $build = [ordered]@{
        product = 'Ferrum'
        version = $version
        channel = if ($Public) { 'stable' } else { 'local-development' }
        signed = $false
        sourceRevision = $revision
        sourceModified = ($changes.Count -gt 0)
        target = 'x86_64-pc-windows-msvc'
        rust = (rustc --version)
        cargo = (cargo --version)
        cargoLockSha256 = (Get-FileHash -LiteralPath "$project\Cargo.lock").Hash.ToLowerInvariant()
        cefDistribution = $pin.name
        cefArchiveSha256 = $pin.sha256
        cefTreeSha256 = (Get-Content -Raw -LiteralPath "$PSScriptRoot\sdk.sha256").Trim()
    }
    [IO.File]::WriteAllText("$stage\BUILD.json",($build | ConvertTo-Json),$utf8)
    if ($Public) {
        [IO.File]::WriteAllText("$stage\README.txt",@'
Ferrum for Windows x64

Start Install-Ferrum.exe to install Ferrum for your Windows account. It needs no administrator
and keeps itself up to date. The folder can be deleted afterwards.

Ferrum.exe also runs from this folder without an installation. Such a copy does not update
itself, so it does not get security fixes.

The programs carry no Windows signature, so Windows may warn before the first start. Only take
this file from https://github.com/duckyeu/Ferrum/releases.
Notices are in LICENSE.txt, CREDITS.html, RUST-DEPENDENCIES.txt and licenses.
'@,$utf8)
    } else {
        [IO.File]::WriteAllText("$stage\DEVELOPMENT.txt",@'
Ferrum for Windows x64
Unsigned engineering build for local validation only. No automatic security updates.
Do not distribute, use for sensitive browsing or register as the default browser.
Keep Ferrum.exe, ferrum.dll, the Chromium runtime, locales and notices together.
Launch under a disposable profile with Ferrum.exe --profile evaluation
Local application state is stored in %LOCALAPPDATA%\Ferrum\Profiles\evaluation.
'@,$utf8)
    }
    # The lists of files that an installation and an update compare with.
    if ($pin.name -notmatch 'chromium-(\d+\.\d+\.\d+\.\d+)') { throw 'The SDK pin has no Chromium version.' }
    cargo run -q -p ferrum-release --locked --offline -- index --folder $stage --version $version --engine $Matches[1]
    if ($LASTEXITCODE) { throw 'The lists of files could not be written.' }
    $hash = Get-FerrumTreeDigest $stage
    $name = "Ferrum-$version-win64-$kind-" + $hash.Substring(0,12)
    $output = Join-Path $dist $name
    $owned = (Resolve-Path -LiteralPath $stage).Path
    if ((Split-Path -Parent $owned) -ne $dist -or (Split-Path -Leaf $owned) -ne $stageName -or
        (Split-Path -Parent $output) -ne $dist) { throw 'Unexpected package path.' }
    if (Test-Path -LiteralPath $output) {
        if ((Get-FerrumTreeDigest $output) -ne $hash) { throw 'Existing package contents have changed.' }
    } else {
        [IO.Directory]::Move($owned,$output)
    }
    if ($Smoke) {
        $app = "$output\Ferrum.exe"
        cargo run -p browser-tests --locked --offline -- --exe $app
        if ($LASTEXITCODE) { throw 'The packaged browser did not pass its tests.' }
        if ((Get-FerrumTreeDigest $output) -ne $hash) { throw 'Package changed while running its checks.' }
    }
    [IO.File]::WriteAllText("$output.sha256",$hash,$utf8)
    Write-Host "Package at $output"
    Write-Host "Tree SHA-256 $hash"
} finally {
    if (Test-Path -LiteralPath $stage) {
        $owned = (Resolve-Path -LiteralPath $stage).Path
        if ((Split-Path -Parent $owned) -ne $dist -or (Split-Path -Leaf $owned) -ne $stageName) {
            throw 'Unexpected package staging path. Cleanup skipped.'
        }
        Remove-Item -LiteralPath $owned -Recurse -Force
    }
}
