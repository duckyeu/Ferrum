[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedSha256
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot\sdk.ps1"
$package = Get-Item -LiteralPath $Directory
if (!$package.PSIsContainer -or $package.Name -notmatch '^Ferrum-([0-9.]+)-win64-dev-([a-f0-9]{12})$') {
    throw 'Select the versioned Ferrum development package directory.'
}
$prefix = $Matches[2]
if (!$ExpectedSha256) {
    $ExpectedSha256 = (Get-Content -Raw -LiteralPath ($package.FullName + '.sha256')).Trim()
}
if ($ExpectedSha256 -notmatch '^[a-f0-9]{64}$' -or $ExpectedSha256.Substring(0,12) -ne $prefix -or
    (Get-FerrumTreeDigest $package.FullName) -ne $ExpectedSha256) {
    throw 'Package integrity check failed.'
}
Write-Host "Verified package tree SHA-256 $ExpectedSha256"
Write-Host 'This integrity check does not authenticate the publisher.'
