[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot\notices.ps1"
$project = Split-Path -Parent $PSScriptRoot
$target = (Resolve-Path "$project\target").Path
$token = 'notice-test-' + [Guid]::NewGuid().ToString('N')
$root = Join-Path $target $token
$metadata = cargo metadata --format-version 1 --manifest-path "$project\Cargo.toml" --locked --offline --filter-platform x86_64-pc-windows-msvc
if ($LASTEXITCODE) { throw 'Locked metadata unavailable.' }
$metadata = $metadata | ConvertFrom-Json
$null = New-Item -ItemType Directory -Path $root
try {
    Write-RustNotices $metadata $root
    $expected = @($metadata.packages | Where-Object { $_.source }).Count
    $actual = @(Get-ChildItem -LiteralPath "$root\licenses" -Directory).Count
    if ($expected -le 0 -or $expected -ne $actual) { throw 'Incomplete license directory.' }
    $pkg = $metadata.packages | Where-Object { $_.name -eq 'accesskit' }
    $other = Join-Path $root 'wrong-source'
    $null = New-Item -ItemType Directory -Path $other
    $pkg.repository = 'https://example.invalid'
    $rejected = $false
    try { Write-RustNotices @{ packages = @($pkg) } $other }
    catch {
        if (!$_.Exception.Message.StartsWith('Review license provenance for accesskit-')) { throw }
        $rejected = $true
    }
    if (!$rejected) { throw 'Accepted a mismatched license origin.' }
    Write-Host "Verified $actual Windows dependencies, including rejection of an unexpected source."
} finally {
    $owned = (Resolve-Path -LiteralPath $root).Path
    if ((Split-Path -Parent $owned) -ne $target -or (Split-Path -Leaf $owned) -ne $token) {
        throw 'Unexpected notice test directory. Cleanup skipped.'
    }
    Remove-Item -LiteralPath $owned -Recurse -Force
}
