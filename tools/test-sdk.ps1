[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot\sdk.ps1"
$target = (Resolve-Path "$PSScriptRoot\..\target").Path
$source = if ($env:FERRUM_SDK_CACHE) { [IO.Path]::GetFullPath($env:FERRUM_SDK_CACHE) } else { Join-Path $target 'sdk' }
$pin = Get-Content -Raw -LiteralPath "$PSScriptRoot\cef.json" | ConvertFrom-Json
$name = 'sdk-test-' + [Guid]::NewGuid().ToString('N')
$cache = Join-Path $target $name
$null = New-Item -ItemType Directory -Path $cache

function Assert-CacheRejected {
    $rejected = $false
    try { $null = Initialize-FerrumSdk -Cache $cache -Offline }
    catch {
        if (!$_.Exception.Message.StartsWith('CEF cache failed verification')) { throw }
        $rejected = $true
    }
    if (!$rejected) { throw 'The altered test cache was accepted.' }
}

try {
    Copy-Item -LiteralPath (Join-Path $source $pin.name) -Destination $cache
    $sdk = Initialize-FerrumSdk -Cache $cache -Offline
    $marker = Join-Path $sdk 'unexpected.file'
    [IO.File]::WriteAllText($marker,'test')
    Assert-CacheRejected
    Remove-Item -LiteralPath $marker
    $file = Join-Path $sdk 'bootstrap.exe'
    $original = [IO.File]::ReadAllBytes($file)
    $original[0] = $original[0] -bxor 1
    [IO.File]::WriteAllBytes($file,$original)
    Assert-CacheRejected
    $original[0] = $original[0] -bxor 1
    [IO.File]::WriteAllBytes($file,$original)
    $null = Initialize-FerrumSdk -Cache $cache -Offline
    Write-Host 'Clean extraction, extra file, altered bootstrap and restored cache checks passed.'
} finally {
    $owned = (Resolve-Path -LiteralPath $cache).Path
    if ((Split-Path -Parent $owned) -ne $target -or (Split-Path -Leaf $owned) -ne $name) {
        throw 'Unexpected test directory. Cleanup skipped.'
    }
    Remove-Item -LiteralPath $owned -Recurse -Force
}
