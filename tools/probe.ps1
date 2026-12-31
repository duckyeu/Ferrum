[CmdletBinding()]
param([switch]$Release, [string]$Executable)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot\sandbox.ps1"
$mode = if ($Release) { 'release' } else { 'debug' }
if (!$Executable) { $Executable = "$PSScriptRoot\..\target\$mode\Ferrum.exe" }
$exe = (Resolve-Path -LiteralPath $Executable).Path
$browser = Start-Process -FilePath $exe -ArgumentList '--engine-probe' -WorkingDirectory (Split-Path -Parent $exe) -WindowStyle Hidden -PassThru
if (!$browser.WaitForExit(1700)) {
    Test-FerrumRendererSandbox $browser
} else {
    throw "Renderer probe exited early with code $($browser.ExitCode)"
}
if (!$browser.WaitForExit(17000)) { throw "Probe did not close (PID $($browser.Id))" }
if ($browser.ExitCode) { throw "Renderer probe failed ($($browser.ExitCode))" }
Write-Host 'The offline renderer executed JavaScript, found two case-sensitive matches and closed.'
