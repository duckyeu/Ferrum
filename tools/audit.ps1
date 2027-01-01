[CmdletBinding()]
param([switch]$Offline, [switch]$ReleaseGate, [string]$CargoAudit = 'cargo-audit.exe')

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($Offline -and $ReleaseGate) { throw 'A release check requires live advisory and runtime catalogs.' }
. "$PSScriptRoot\versions.ps1"
$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root 'target'
$null = New-Item -ItemType Directory -Force -Path $target
$audit = (Get-Command -CommandType Application $CargoAudit -ErrorAction Stop).Source
$arguments = @('audit','--db',"$target\advisory-db",'--file',"$root\Cargo.lock",'--json','--deny','warnings')
if ($Offline) { $arguments += @('--no-fetch','--no-yanked') }
$output = & $audit @arguments
$code = $LASTEXITCODE
if (!$output) { throw 'cargo-audit returned no report.' }
$report = $output | ConvertFrom-Json
Write-Host "RustSec checked $($report.lockfile.'dependency-count') entries against $($report.database.'advisory-count') advisories."
if ($code -or $report.vulnerabilities.found -or @($report.warnings.PSObject.Properties | ForEach-Object Name).Count) {
    $output | Write-Output
    throw 'The Rust dependency audit failed. Review the report above.'
}
if ($Offline) {
    Write-Warning 'Cached RustSec data only. Yanked crates and runtime versions were not checked.'
    return
}
if (!$report.database.'last-commit' -or @($report.settings.ignore).Count) {
    throw 'A refreshed advisory database without ignored advisories is required.'
}
Write-Host "RustSec revision $($report.database.'last-commit')"

function Read-FerrumCatalog([string]$Url) {
    $path = Join-Path $target ('catalog-' + [Guid]::NewGuid().ToString('N') + '.json')
    try {
        & curl.exe --disable --silent --show-error --fail --location --proto '=https' --proto-redir '=https' --max-time 90 --max-filesize 33554432 --output $path $Url
        if ($LASTEXITCODE) { throw 'Cannot refresh the upstream runtime catalog.' }
        $json = [IO.File]::ReadAllText($path)
        if ($PSVersionTable.PSEdition -eq 'Desktop') {
            # Windows PowerShell limits the size accepted by ConvertFrom-Json.
            Add-Type -AssemblyName System.Web.Extensions
            $reader = [System.Web.Script.Serialization.JavaScriptSerializer]::new()
            $reader.MaxJsonLength = 33554432
            return $reader.DeserializeObject($json)
        }
        return $json | ConvertFrom-Json -AsHashtable
    } finally {
        if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path }
    }
}

$cef = Read-FerrumCatalog 'https://cef-builds.spotifycdn.com/index.json'
$chrome = Read-FerrumCatalog 'https://versionhistory.googleapis.com/v1/chrome/platforms/win64/channels/stable/versions?page_size=3'
$pin = Get-Content -Raw -LiteralPath "$PSScriptRoot\cef.json" | ConvertFrom-Json
$result = Compare-FerrumRuntime $pin $cef $chrome
Write-Host "Pinned CEF $($result.Pinned.Cef) with Chromium $($result.Pinned.Engine)."
Write-Host "Highest stable CEF $($result.Latest.Cef) with Chromium $($result.Latest.Engine). Chrome stable $($result.Chrome)."
if ($result.UpdateCef) { Write-Warning 'A newer stable Windows CEF runtime is available.' }
if ($result.BehindChrome) { Write-Warning 'The pinned Chromium runtime trails Windows Chrome stable.' }
if ($ReleaseGate -and ($result.UpdateCef -or $result.BehindChrome)) {
    throw 'Runtime update required before distribution.'
}
