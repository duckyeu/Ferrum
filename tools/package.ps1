[CmdletBinding()]
param([switch]$Offline, [switch]$Smoke)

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
$dist = Join-Path $project 'dist'
$null = New-Item -ItemType Directory -Force -Path $dist
$stageName = 'stage-' + [Guid]::NewGuid().ToString('N').Substring(0,16)
$stage = Join-Path $dist $stageName
$null = New-Item -ItemType Directory -Path $stage
$utf8 = [Text.UTF8Encoding]::new($false)

function Write-RustNotices {
    $licenses = Join-Path $stage 'licenses'
    $null = New-Item -ItemType Directory -Path $licenses
    $index = [Collections.Generic.List[string]]::new()
    $index.Add('Ferrum Rust dependencies for Windows x64, including build tools and test dependencies.')
    $index.Add('See CREDITS.html and LICENSE.txt for the CEF distribution and Chromium components.')
    $index.Add('')
    $missing = [Collections.Generic.List[string]]::new()
    foreach ($pkg in ($metadata.packages | Where-Object { $_.source } | Sort-Object name,version)) {
        $label = $pkg.name + '-' + $pkg.version
        if ($label -notmatch '^[A-Za-z0-9_][A-Za-z0-9._+-]+$') { throw 'Invalid package name.' }
        $dir = Split-Path -Parent $pkg.manifest_path
        $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object {
            $_.Name -match '^(LICENSE|COPYING|NOTICE|COPYRIGHT|UNLICENSE)([_.-]|$)'
        })
        if (!$files.Count -and $pkg.name -in 'cef','cef-dll-sys','download-cef') {
            # The crates use the MIT option in the upstream repository license.
            $files = @(Get-Item -LiteralPath "$project\third-party\cef-rs-MIT.txt")
        }
        if (!$files.Count) { $missing.Add($label); continue }
        $to = Join-Path $licenses $label
        $null = New-Item -ItemType Directory -Path $to
        foreach ($notice in $files) {
            if ($notice.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link in license directory.' }
            Copy-Item -LiteralPath $notice.FullName -Destination $to
        }
        $index.Add("$label    $($pkg.license)    https://crates.io/crates/$($pkg.name)/$($pkg.version)")
    }
    if ($missing.Count) { throw "Review missing crate notices for $($missing -join ', ')." }
    [IO.File]::WriteAllLines("$stage\RUST-DEPENDENCIES.txt",$index,$utf8)
}

try {
    # Use files from the verified distribution. Never recursively package the
    # Cargo output tree, which can include unrelated tooling, PDBs or stale DLLs.
    Copy-Item -LiteralPath "$project\target\release\ferrum.dll" -Destination $stage
    Copy-Item -LiteralPath "$cef\bootstrap.exe" -Destination "$stage\Ferrum.exe"
    foreach ($name in @(
        'chrome_elf.dll','libcef.dll','icudtl.dat','v8_context_snapshot.bin','resources.pak',
        'chrome_100_percent.pak','chrome_200_percent.pak','d3dcompiler_47.dll','dxcompiler.dll',
        'vk_swiftshader.dll','vk_swiftshader_icd.json','vulkan-1.dll','LICENSE.txt','CREDITS.html'
    )) { Copy-Item -LiteralPath (Join-Path $cef $name) -Destination $stage }
    Copy-Item -LiteralPath "$cef\locales" -Destination $stage -Recurse
    Write-RustNotices
    $build = [ordered]@{
        product = 'Ferrum'
        version = $version
        channel = 'local-development'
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
    [IO.File]::WriteAllText("$stage\DEVELOPMENT.txt",@'
Ferrum for Windows x64
Unsigned engineering build for local validation only. No automatic security updates.
Do not distribute, use for sensitive browsing or register as the default browser.
Keep Ferrum.exe, ferrum.dll, the Chromium runtime, locales and notices together.
Launch under a disposable profile with Ferrum.exe --profile evaluation
Local application state is stored in %LOCALAPPDATA%\Ferrum\Profiles\evaluation.
'@,$utf8)
    $hash = Get-FerrumTreeDigest $stage
    $name = "Ferrum-$version-win64-dev-" + $hash.Substring(0,12)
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
        & "$PSScriptRoot\probe.ps1" -Release -Executable $app
        & "$PSScriptRoot\smoke.ps1" -Release -Executable $app
        & "$PSScriptRoot\lifecycle.ps1" -Release -Executable $app
        if ((Get-FerrumTreeDigest $output) -ne $hash) { throw 'Package changed while running its checks.' }
    }
    [IO.File]::WriteAllText("$output.sha256",$hash,$utf8)
    Write-Host "Local development build at $output\Ferrum.exe"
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
