[CmdletBinding()]
param([switch]$Release)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot\sandbox.ps1"
$mode = if ($Release) { 'release' } else { 'debug' }
$dir = (Resolve-Path "$PSScriptRoot\..\target\$mode").Path
$browser = Start-Process -FilePath "$dir\Ferrum.exe" -ArgumentList '--engine-probe' -WorkingDirectory $dir -WindowStyle Hidden -PassThru
if (!$browser.WaitForExit(1700)) {
    Test-FerrumRendererSandbox $browser
} else {
    throw "Renderer probe exited early with code $($browser.ExitCode)"
}
if (!$browser.WaitForExit(17000)) { throw "Probe did not close (PID $($browser.Id))" }
if ($browser.ExitCode) { throw "Renderer probe failed ($($browser.ExitCode))" }
Write-Host 'The offline renderer executed JavaScript, found two case-sensitive matches and closed.'
