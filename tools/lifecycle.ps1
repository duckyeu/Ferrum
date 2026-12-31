[CmdletBinding()]
param([switch]$Release, [string]$Executable, [string]$WorkerToken, [switch]$KeepEvidence)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$project = Split-Path -Parent $PSScriptRoot
$target = (Resolve-Path "$project\target").Path
$mode = if ($Release) { 'release' } else { 'debug' }
if (!$Executable) { $Executable = "$target\$mode\Ferrum.exe" }
$exe = (Resolve-Path -LiteralPath $Executable).Path
if (-not ('FerrumTest.TestDesktop' -as [type])) { Add-Type -Path "$PSScriptRoot\test-desktop.cs" }

if (!$WorkerToken) {
    $id = [Guid]::NewGuid().ToString('N')
    $root = Join-Path $target "lifecycle-$id"
    $null = New-Item -ItemType Directory -Path "$root\temp"
    $arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + $PSCommandPath +
        '" -WorkerToken ' + $id + ' -Executable "' + $exe + '"'
    $code = [FerrumTest.TestDesktop]::Run("FerrumTest-$id","$PSHOME\powershell.exe",$arguments,$project)
    if (Test-Path -LiteralPath "$root\steps.txt") { Get-Content -LiteralPath "$root\steps.txt" }
    if ($code -or !(Test-Path -LiteralPath "$root\result.json")) {
        throw "Lifecycle test failed ($code). Test-only evidence in $root"
    }
    $result = Get-Content -Raw -LiteralPath "$root\result.json" | ConvertFrom-Json
    $result | Format-List
    Copy-Item -LiteralPath "$root\result.json" -Destination "$target\lifecycle-$mode.json" -Force
    if (!$KeepEvidence) {
        $owned = (Resolve-Path -LiteralPath $root).Path
        if ((Split-Path -Parent $owned) -ne $target -or (Split-Path -Leaf $owned) -ne "lifecycle-$id") {
            throw 'Unexpected test directory. Cleanup skipped.'
        }
        Remove-Item -LiteralPath $owned -Recurse -Force
    }
    return
}

if ($WorkerToken -notmatch '^[a-f0-9]{32}$' -or ![FerrumTest.TestDesktop]::IsCurrent("FerrumTest-$WorkerToken")) {
    throw 'Modal interaction requires an isolated test desktop.'
}
$root = Join-Path $target "lifecycle-$WorkerToken"
function Record-Step([string]$Message) {
    Add-Content -LiteralPath "$root\steps.txt" -Value $Message -Encoding UTF8
}
function Wait-Title([string]$Title) {
    Wait-FerrumCondition { [FerrumTest.Native]::Title($window).StartsWith("$Title  ") } "Missing expected test title ($Title)."
}
function Get-ProcessTreeSample {
    # Query only the test process and its Ferrum descendants. The operating
    # system owns renderer groups. No attempt is made to assign them to a URL.
    $all = @(Get-CimInstance Win32_Process -Filter "Name='Ferrum.exe'" -Property ProcessId,ParentProcessId,CreationDate)
    $known = @{}
    $known[[int]$instance.Process.Id] = $instance.Process.StartTime
    do {
        $old = $known.Count
        foreach ($child in $all) {
            $parentId = [int]$child.ParentProcessId
            if ($known.ContainsKey($parentId) -and $child.CreationDate -ge $known[$parentId]) {
                $known[[int]$child.ProcessId] = $child.CreationDate
            }
        }
    } until ($old -eq $known.Count)
    $sum = [long]0
    foreach ($processId in $known.Keys) {
        $p = [Diagnostics.Process]::GetProcessById($processId)
        try {
            $p.Refresh()
            if ([Math]::Abs(($p.StartTime - $known[$processId]).TotalMilliseconds) -gt 1) { throw 'Process identity changed.' }
            $sum += $p.PrivateMemorySize64
        } finally { $p.Dispose() }
    }
    if ($known.Count -lt 2 -or $sum -le 0) { throw 'Incomplete process measurement.' }
    return [PSCustomObject]@{ Bytes=$sum; Count=$known.Count }
}
function Measure-PrivateCommit {
    $set = foreach ($n in 1..3) {
        Start-Sleep -Milliseconds 180
        Get-ProcessTreeSample
    }
    return ($set | Sort-Object Bytes)[1]
}
function Get-TestDialog {
    return [FerrumTest.Native]::FindWindow($instance.Process.Id,'#32770')
}
function Answer-Dialog([int]$Button) {
    Wait-FerrumCondition { (Get-TestDialog) -ne [IntPtr]::Zero } 'Missing browser-owned confirmation dialog.' 5
    $dialog = Get-TestDialog
    if ([FerrumTest.Native]::Title($dialog) -ne 'Ferrum') { throw 'Unexpected dialog title.' }
    [FerrumTest.Native]::DialogButton($dialog,$Button)
    Wait-FerrumCondition { (Get-TestDialog) -eq [IntPtr]::Zero } 'Browser-owned dialog did not close.'
}
function Invoke-ManualDiscard([int]$Answer) {
    [FerrumTest.Native]::Context($window,90,22)
    Wait-FerrumCondition { [FerrumTest.Native]::FindWindow($instance.Process.Id,'#32768') -ne [IntPtr]::Zero } 'Missing native tab menu.' 4
    $menu = [FerrumTest.Native]::FindWindow($instance.Process.Id,'#32768')
    # A context menu starts without a keyboard selection. Down traverses Pin,
    # Duplicate, Mute and Discard on this unpinned background page.
    foreach ($key in 40,40,40,40,13) { [FerrumTest.Native]::Key($menu,$key) }
    Answer-Dialog $Answer
}
$instance = $null
$site = $null
$failed = $false
try {
    Record-Step 'Running modal tests on a disposable desktop.'
    . "$PSScriptRoot\native-test.ps1"
    Add-Type -Path "$PSScriptRoot\fixture.cs"
    $env:LOCALAPPDATA = $root
    $env:TEMP = "$root\temp"
    $env:TMP = $env:TEMP
    $site = [FerrumTest.Fixture]::new()
    $instance = Start-FerrumTest $exe @('--profile','memory')
    $window = $instance.Window
    [FerrumTest.Native]::Text($window,1001,($site.Origin + '/memory'),$true)
    Wait-Title 'Allocated 1'
    [FerrumTest.Native]::Click($window,294,21,$false)
    Wait-Title 'New tab'
    if ([FerrumTest.Native]::Child($window,'CefBrowserWindow',$false) -eq [IntPtr]::Zero) {
        throw 'Background browser unexpectedly missing.'
    }
    Start-Sleep -Milliseconds 500
    $before = Measure-PrivateCommit
    Record-Step 'Recorded the background page with its retained 64 MiB buffer.'
    Invoke-ManualDiscard 7
    if ([FerrumTest.Native]::Child($window,'CefBrowserWindow',$false) -eq [IntPtr]::Zero) {
        throw 'Cancelled discard closed the view.'
    }
    Record-Step 'Cancelled discard preserved the live browser.'
    Invoke-ManualDiscard 6
    Wait-FerrumCondition { [FerrumTest.Native]::Child($window,'CefBrowserWindow',$false) -eq [IntPtr]::Zero } 'Discard did not release its browser window.'
    Start-Sleep -Milliseconds 900
    $after = Measure-PrivateCommit
    Record-Step 'Confirmed discard released the child window.'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    [FerrumTest.Native]::Click($window,90,21,$false)
    Wait-Title 'Allocated 2'
    $timer.Stop()
    if ($site.Count('/memory') -ne 2) { throw 'Unexpected restoration request count.' }
    $restored = Measure-PrivateCommit
    Record-Step 'Selecting the dormant page created a new browser and reloaded the page once.'
    [FerrumTest.Native]::Text($window,1001,($site.Origin + '/unsent'),$true)
    Wait-Title 'Page unavailable'
    $initialAttempts = $site.Count('/lost')
    [FerrumTest.Native]::Key($window,0x74)
    Start-Sleep -Milliseconds 400
    $attempts = $site.Count('/lost')
    $cleared = [string]::IsNullOrEmpty([FerrumTest.Native]::Address($window))
    # The network stack can retry a dropped connection before showing an
    # error. No GET is permitted, and F5 must issue no further requests.
    if ($initialAttempts -lt 1 -or $attempts -ne $initialAttempts -or
        $site.Count('POST /lost') -ne $attempts -or !$cleared) {
        throw "Failed POST state mismatch. Before F5 $initialAttempts, after $attempts, no retry address $cleared."
    }
    Record-Step 'Reload did not replay a failed POST.'
    [FerrumTest.Native]::Text($window,1001,($site.Origin + '/dirty'),$true)
    Wait-Title 'Edit page'
    [FerrumTest.Native]::Click([FerrumTest.Native]::Child($window,'Chrome_WidgetWin_1',$true),80,80,$false)
    Wait-Title 'Edited'
    [FerrumTest.Native]::Close($window)
    Answer-Dialog 7
    Wait-Title 'Edited'
    if ($instance.Process.HasExited -or $site.Count('/dirty') -ne 1) { throw 'Unload veto lost the live document.' }
    [FerrumTest.Native]::Close($window)
    Answer-Dialog 6
    if (!$instance.Process.WaitForExit(15000) -or $instance.Process.ExitCode -ne 0) { throw 'Confirmed unload did not exit cleanly.' }
    $instance = $null
    Record-Step 'Page unload cancellation and confirmed exit passed.'
    [ordered]@{
        utc = [DateTime]::UtcNow.ToString('o')
        workload = 'One background page holding a touched 64 MiB buffer'
        scope = 'Private commit across Ferrum processes, median of three samples'
        beforeBytes = $before.Bytes
        discardedBytes = $after.Bytes
        restoredBytes = $restored.Bytes
        observedDeltaMiB = [Math]::Round(($before.Bytes - $after.Bytes) / 1MB, 1)
        processesBefore = $before.Count
        processesDiscarded = $after.Count
        processesRestored = $restored.Count
        clickToObservedTitleMs = $timer.ElapsedMilliseconds
    } | ConvertTo-Json | Set-Content -Encoding UTF8 -LiteralPath "$root\result.json"
} catch {
    $failed = $true
    Record-Step ("Failure at line " + $_.InvocationInfo.ScriptLineNumber + " " + $_.Exception.Message)
} finally {
    if ($instance -and !$instance.Process.HasExited) {
        # Only this worker's disposable profile and windows are affected.
        [FerrumTest.Native]::Key($window,27)
        [FerrumTest.Native]::Close($window)
        $until = [DateTime]::UtcNow.AddSeconds(12)
        while (!$instance.Process.WaitForExit(150) -and [DateTime]::UtcNow -lt $until) {
            $dialog = Get-TestDialog
            if ($dialog -ne [IntPtr]::Zero -and [FerrumTest.Native]::Title($dialog) -eq 'Ferrum') {
                [FerrumTest.Native]::DialogButton($dialog,6)
            }
        }
        if (!$instance.Process.HasExited) { Record-Step "Browser PID $($instance.Process.Id) is still waiting for shutdown." }
    }
    if ($site) { $site.Dispose() }
}
if ($failed) { exit 1 }
