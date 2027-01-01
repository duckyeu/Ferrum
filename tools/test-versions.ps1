[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot\versions.ps1"

function New-TestBuild([string]$Cef, [string]$Engine, [string]$Channel = 'stable') {
    @{
        channel = $Channel
        chromium_version = $Engine
        cef_version = "$Cef+gface+chromium-$Engine"
        files = @(@{ name = "$Cef-minimal"; type = 'minimal'; sha1 = 'catalog-id' })
    }
}
$pin = @{ name = '99.0.9-minimal'; type = 'minimal'; sha1 = 'catalog-id' }
$current = New-TestBuild '99.0.9' '99.0.90.9'
$versions = @{ windows64 = @{ versions = @((New-TestBuild '101.0.0' '101.0.90.2' 'beta'),$current) } }
$chrome = @{ versions = @(@{ version = '99.0.90.9' }) }
$result = Compare-FerrumRuntime $pin $versions $chrome
if ($result.BehindChrome -or $result.UpdateCef) { throw 'A beta displaced stable.' }
$chrome.versions += @{ version = '99.0.90.10' }
$result = Compare-FerrumRuntime $pin $versions $chrome
if (!$result.BehindChrome -or $result.UpdateCef) { throw 'Missed a Chrome patch.' }
$versions.windows64.versions += New-TestBuild '99.0.10' '99.0.90.9'
$result = Compare-FerrumRuntime $pin $versions $chrome
if (!$result.UpdateCef) { throw 'Missed a CEF-only update.' }
$versions.windows64.versions += New-TestBuild '100.0.1' '100.0.99.1'
$result = Compare-FerrumRuntime $pin $versions $chrome
if ($result.Latest.Engine.Major -ne 100) { throw 'Selected the wrong stable train.' }

function Assert-CatalogRejected {
    $failed = $false
    try { $null = Compare-FerrumRuntime $pin $versions $chrome } catch { $failed = $true }
    if (!$failed) { throw 'An invalid catalog was accepted.' }
}
$pin.sha1 = 'invalid'
Assert-CatalogRejected
$pin.sha1 = 'catalog-id'
$versions.windows64.versions += $current
Assert-CatalogRejected
$versions.windows64.versions = @($current)
$chrome.versions = @()
Assert-CatalogRejected
$chrome.versions = @(@{ version = '99.0.90.9' })
$current.channel = 'beta'
Assert-CatalogRejected
Write-Host 'Runtime catalog ordering, channel, pin, version gap and malformed input checks passed.'
