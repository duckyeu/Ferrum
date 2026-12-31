[CmdletBinding()]
param([switch]$Release, [string]$Executable, [switch]$KeepEvidence)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot\native-test.ps1"
. "$PSScriptRoot\sandbox.ps1"
if (-not ('FerrumTest.Fixture' -as [type])) { Add-Type -Path "$PSScriptRoot\fixture.cs" }
$mode = if ($Release) { 'release' } else { 'debug' }
$target = (Resolve-Path "$PSScriptRoot\..\target").Path
if (!$Executable) { $Executable = "$target\$mode\Ferrum.exe" }
$exe = (Resolve-Path -LiteralPath $Executable).Path
$scratch = Join-Path $target ('smoke-' + [Guid]::NewGuid().ToString('N'))
$before = @($env:LOCALAPPDATA, $env:TEMP, $env:TMP)
$instance = $null
$site = $null
$passed = $false

function Assert-That([bool]$Condition, [string]$Failure) {
    if (!$Condition) { throw $Failure }
}

function Wait-Page([string]$Expected) {
    Wait-FerrumCondition {
        $instance.Process.HasExited -or [FerrumTest.Native]::Title($window).StartsWith("$Expected  ")
    } "Timed out waiting for '$Expected' in the test window."
    Assert-That (!$instance.Process.HasExited) "The test browser exited unexpectedly."
}

function Open-Page([string]$Address, [string]$Expected, [int]$Edit=1001) {
    if ($Address.StartsWith('/')) { $Address = $site.Origin + $Address }
    [FerrumTest.Native]::Text($window,$Edit,$Address,$true)
    Wait-Page $Expected
    Wait-FerrumCondition { [FerrumTest.Native]::Address($window) -eq $Address } 'The committed address did not reach the native address bar.'
}

function Select-Control([int]$X, [int]$Y, [switch]$Middle) {
    [FerrumTest.Native]::Click($window,$X,$Y,$Middle.IsPresent)
}

function Save-Evidence([string]$Name) {
    if ($KeepEvidence) { [FerrumTest.Native]::Capture($window,"$scratch\$Name.png") }
}

function Test-Storage([string[]]$Switches, [string]$Expected) {
    $test = $null
    try {
        $test = Start-FerrumTest $exe ($Switches + @($site.Origin + '/storage'))
        Wait-FerrumCondition { [FerrumTest.Native]::Title($test.Window).StartsWith("$Expected  ") } 'Chromium storage did not match the selected profile.'
        if ($Switches -contains '--private') {
            Assert-That ([FerrumTest.Native]::Title($test.Window).EndsWith('Private')) 'Missing private indicator.'
        }
    } finally { Stop-FerrumTest $test }
}

try {
    $null = New-Item -ItemType Directory -Path "$scratch\temp"
    $env:LOCALAPPDATA = $scratch
    $env:TEMP = "$scratch\temp"
    $env:TMP = $env:TEMP
    $site = [FerrumTest.Fixture]::new()
    $instance = Start-FerrumTest $exe @('--profile','test')
    $window = $instance.Window
    $state = "$scratch\Ferrum\Profiles\test\state.json"
    Wait-Page 'New tab'
    Assert-That ([FerrumTest.Native]::Child($window,'CefBrowserWindow',$false) -eq [IntPtr]::Zero) 'New tabs should not create a CEF child.'
    Save-Evidence 'newtab'
    Open-Page '/input' 'Ready for input' 1002
    $content = [FerrumTest.Native]::Child($window,'Chrome_WidgetWin_1',$true)
    Assert-That ($content -ne [IntPtr]::Zero) 'No windowed Chromium content.'
    [FerrumTest.Native]::Click($content,42,46,$false)
    Wait-Page 'Page received click'
    Write-Host 'Native search, windowed web content and page mouse input passed.'
    Open-Page '/frame' 'Subframe loaded'
    Test-FerrumRendererSandbox $instance.Process
    Open-Page '/internal' 'Restricted origin'
    Start-Sleep -Milliseconds 300
    Assert-That ([FerrumTest.Native]::Address($window) -eq ($site.Origin + '/internal')) 'Website opened a trusted route.'
    Open-Page 'http://127.0.0.1:1/' 'Page unavailable'
    Save-Evidence 'error'
    Open-Page '/one' 'First rendered'
    Open-Page '/two' 'Second rendered'
    Select-Control 26 66
    Wait-Page 'First rendered'
    Select-Control 62 66
    Wait-Page 'Second rendered'
    Select-Control 26 66
    Wait-Page 'First rendered'
    Save-Evidence 'web'
    Select-Control ([FerrumTest.Native]::Width($window) - 109) 66
    Wait-FerrumCondition {
        (Test-Path -LiteralPath $state) -and ((Get-Content -Raw -Encoding UTF8 -LiteralPath $state | ConvertFrom-Json).bookmarks.Count -eq 1)
    } 'Failed to bookmark a live web page.'
    Select-Control 294 21
    Wait-Page 'New tab'
    Open-Page 'ferrum://performance' 'Performance'
    Assert-That ([FerrumTest.Native]::Child($window,'CefBrowserWindow',$true) -eq [IntPtr]::Zero) 'A background view overlaps native content.'
    Assert-That ([FerrumTest.Native]::Child($window,'CefBrowserWindow',$false) -ne [IntPtr]::Zero) 'Hiding a tab destroyed its browser.'
    Select-Control 22 21
    Wait-FerrumCondition { [FerrumTest.Native]::Width([FerrumTest.Native]::GetDlgItem($window,1001)) -lt 745 } 'Vertical layout did not move the toolbar.'
    Select-Control 98 66
    Wait-Page 'First rendered'
    $child = [FerrumTest.Native]::Child($window,'CefBrowserWindow',$true)
    Wait-FerrumCondition { [FerrumTest.Native]::Width($child) -lt 940 } 'Viewport did not resize with the sidebar.'
    [FerrumTest.Native]::Arrange($window,850,620)
    Wait-FerrumCondition { [FerrumTest.Native]::Width($child) -lt 700 } 'Viewport did not track window resizing.'
    [FerrumTest.Native]::Arrange($window,1120,760)
    Select-Control 98 106
    Wait-Page 'Performance'
    Save-Evidence 'vertical'
    Stop-FerrumTest $instance
    $instance = $null
    $data = Get-Content -Raw -Encoding UTF8 -LiteralPath $state | ConvertFrom-Json
    Assert-That ($data.tabs.Count -eq 2 -and $data.active -eq 1 -and $data.settings.layout -eq 'Left') 'Profile lost selection, layout or tab order.'
    Assert-That ($data.tabs[0].forward[-1] -eq ($site.Origin + '/two')) 'Forward trail was lost.'
    Assert-That ($data.tabs[0].back -notcontains 'http://127.0.0.1:1/') 'Failed URL survived in session history.'
    Write-Host 'Navigation, failed-load recovery, trusted routes, bookmarks, live layout and resize passed.'

    $visits = $site.Count('/one')
    $instance = Start-FerrumTest $exe @('--profile','test')
    $window = $instance.Window
    Wait-Page 'Performance'
    Assert-That ([FerrumTest.Native]::Child($window,'CefBrowserWindow',$false) -eq [IntPtr]::Zero) 'A dormant web view materialized on startup.'
    Assert-That ($site.Count('/one') -eq $visits) 'Restoring a background tab issued a request.'
    Select-Control 98 66
    Wait-FerrumCondition { $site.Count('/one') -gt $visits } 'Selecting a dormant tab did not load it.'
    Wait-Page 'First rendered'
    Select-Control 294 24
    Wait-Page 'Second rendered'
    Select-Control 98 66 -Middle
    Wait-Page 'Performance'
    Wait-FerrumCondition { [FerrumTest.Native]::Child($window,'CefBrowserWindow',$false) -eq [IntPtr]::Zero } 'Closed page retained its CEF window.'
    Select-Control 206 22
    Wait-FerrumCondition { [FerrumTest.Native]::Width([FerrumTest.Native]::GetDlgItem($window,1001)) -gt 745 } 'Failed to restore the top tab bar.'
    Open-Page 'ferrum://settings' 'Settings'
    Save-Evidence 'settings'
    Select-Control 713 268
    Wait-FerrumCondition { (Get-Content -Raw -Encoding UTF8 -LiteralPath $state | ConvertFrom-Json).settings.theme -eq 'Light' } 'Settings did not persist.'
    Open-Page 'ferrum://bookmarks' 'Bookmarks'
    Open-Page 'ferrum://history' 'History'
    [FerrumTest.Native]::Text($window,1001,($site.Origin + '/post'),$true)
    Wait-Page 'Posted'
    Stop-FerrumTest $instance
    $instance = $null
    $text = Get-Content -Raw -Encoding UTF8 -LiteralPath $state
    Assert-That (!$text.Contains('/receipt')) 'A POST response entered saved state.'
    $instance = Start-FerrumTest $exe @('--profile','test')
    $window = $instance.Window
    Wait-Page 'New tab'
    Assert-That ($site.Count('/receipt') -eq 1) 'A POST response was replayed after relaunch.'
    Stop-FerrumTest $instance
    $instance = $null
    Write-Host 'Lazy restart, session navigation, close confirmation, native settings and POST exclusion passed.'

    Test-Storage @('--profile','first') 'Isolated storage'
    Test-Storage @('--profile','first') 'Saved storage'
    Test-Storage @('--profile','second') 'Isolated storage'
    $roots = @(Get-ChildItem -LiteralPath "$scratch\Ferrum\Profiles" -Directory).Count
    Test-Storage @('--private') 'Isolated storage'
    Test-Storage @('--private') 'Isolated storage'
    Assert-That (@(Get-ChildItem -LiteralPath "$scratch\Ferrum\Profiles" -Directory).Count -eq $roots) 'Private mode wrote a persistent profile.'
    Assert-That (@(Get-ChildItem -LiteralPath "$scratch\temp" -Filter 'ferrum-private-*' -Force).Count -eq 0) 'Private mode left a temporary browser root.'
    Write-Host 'Profile separation, persistent Chromium storage and clean private-window exit passed.'
    $passed = $true
} finally {
    $env:LOCALAPPDATA, $env:TEMP, $env:TMP = $before
    if ($site) { $site.Dispose() }
    Stop-FerrumTest $instance
    if ($passed -and !$KeepEvidence) {
        $owned = (Resolve-Path -LiteralPath $scratch).Path
        if ((Split-Path -Parent $owned) -ne $target -or (Split-Path -Leaf $owned) -notmatch '^smoke-[a-f0-9]{32}$') {
            throw 'Unexpected test directory. Cleanup skipped.'
        }
        Remove-Item -LiteralPath $owned -Recurse -Force
    } else {
        Write-Host "Test profile and any requested captures are in $scratch"
    }
}
