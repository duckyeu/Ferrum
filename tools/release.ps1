# Makes the files of a release and prints the command that would publish them. This script
# itself never publishes, tags or uploads. See docs/releasing.md.
#
#   release.ps1 -Key <file> [-SecondKey <file>]     a release from a clean tree
#   release.ps1 -Key <test key> -Rehearsal          the same with a test key, never to publish
#   release.ps1 -Key <file> [-SecondKey <file>] -Renew <folder>   a later end date for an old one
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Key,
    [string]$SecondKey,
    [ValidateRange(1,400)][int]$Days = 90,
    [switch]$Offline,
    [switch]$Rehearsal,
    [string]$Renew
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$project = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $project
$repository = 'duckyeu/Ferrum'

# One program for all steps, made before the key is needed. Cargo runs programs of other people
# while it builds, so nothing is built any more once a passphrase was typed.
cargo build -q -p ferrum-release --locked --offline
if ($LASTEXITCODE) { throw 'The release tool could not be built.' }
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$project\target" }
$built = Join-Path $target 'debug\ferrum-release.exe'

function Invoke-Release {
    $output = & $built @args
    if ($LASTEXITCODE) { throw "ferrum-release $($args[0]) failed." }
    $output
}

$keys = @($Key) + @($SecondKey | Where-Object { $_ }) | ForEach-Object { (Resolve-Path -LiteralPath $_).Path }
$trust = @()
foreach ($file in $keys) {
    if ($file.StartsWith($project + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw 'The key must not lie in the repository.'
    }
    $isTest = (Invoke-Release public --key $file) -match ' test$'
    if ($isTest -and !$Rehearsal) { throw 'A test key never signs a release. Use -Rehearsal to try the steps.' }
    if (!$isTest -and $Rehearsal) { throw 'A rehearsal must not use a real key.' }
    $trust += '--key', $file
}
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('ferrum-release-' + [Guid]::NewGuid().ToString('N'))

if ($Renew) {
    Invoke-Release renew --assets $Renew --days $Days @trust
    Invoke-Release verify --assets $Renew --scratch $scratch @trust
    $version = (Get-Content -Raw -LiteralPath "$Renew\ferrum-stable.json" | ConvertFrom-Json).version
    if ($Rehearsal) { Write-Host 'Rehearsal. Nothing here may be published.'; return }
    Write-Host "`nThis would replace the two files of the release. Nothing was published:"
    Write-Host "gh release upload v$version --repo $repository --clobber `"$Renew\ferrum-stable.json`" `"$Renew\ferrum-stable.json.sig`""
    return
}

if (@(git status --porcelain --untracked-files=normal).Count) { throw 'Commit or remove all changes first.' }
$revision = git rev-parse --verify HEAD
if ($LASTEXITCODE) { throw 'A source revision is required.' }
$metadata = cargo metadata --format-version 1 --offline --locked --no-deps | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Could not read the version.' }
$version = ($metadata.packages | Where-Object { $_.name -eq 'ferrum' }).version
if ($version -notmatch '^(0|[1-9]\d{0,2})\.(0|[1-9]\d{0,2})\.(0|[1-9]\d{0,2})$') {
    throw 'The version must be three numbers below 1000.'
}
# A browser refuses everything that is not newer, and a version means one set of files.
$tags = @(git tag --list 'v*')
if (!$Rehearsal) {
    $remote = @(git ls-remote --tags "https://github.com/$repository.git" 'v*')
    if ($LASTEXITCODE) { throw 'Could not compare with the published versions.' }
    $tags += $remote | ForEach-Object { ($_ -split 'refs/tags/')[-1] -replace '\^\{\}$','' }
}
foreach ($tag in $tags) {
    if ($tag -match '^v(\d+\.\d+\.\d+)$' -and [version]$Matches[1] -ge [version]$version) {
        throw "Version $version is not higher than $tag. Raise it in Cargo.toml."
    }
}

& "$PSScriptRoot\package.ps1" -Public -Offline:$Offline
$marker = Get-ChildItem -LiteralPath "$project\dist" -Filter "Ferrum-$version-win64-stable-*.sha256" |
    Sort-Object LastWriteTimeUtc | Select-Object -Last 1
$folder = $marker.FullName -replace '\.sha256$',''
& "$PSScriptRoot\verify-package.ps1" -Directory $folder
$build = Get-Content -Raw -LiteralPath "$folder\BUILD.json" | ConvertFrom-Json
if ($build.sourceRevision -ne $revision -or $build.sourceModified) { throw 'The package is from another source.' }

# The installer must take its libraries from Windows and never from the folder it lies in.
# See crates/launcher/build.rs. 78 is DependentLoadFlags in IMAGE_LOAD_CONFIG_DIRECTORY64.
$bytes = [IO.File]::ReadAllBytes("$folder\Install-Ferrum.exe")
$pe = [BitConverter]::ToInt32($bytes, 0x3c)
$sections = [BitConverter]::ToUInt16($bytes, $pe + 6)
$table = $pe + 24 + [BitConverter]::ToUInt16($bytes, $pe + 20)
$address = [BitConverter]::ToUInt32($bytes, $pe + 24 + 112 + 10 * 8)
$flags = 0
for ($i = 0; $i -lt $sections; $i++) {
    $start = [BitConverter]::ToUInt32($bytes, $table + 40 * $i + 12)
    $size = [BitConverter]::ToUInt32($bytes, $table + 40 * $i + 16)
    if ($address -ge $start -and $address -lt $start + $size) {
        $at = $address - $start + [BitConverter]::ToUInt32($bytes, $table + 40 * $i + 20)
        $flags = [BitConverter]::ToUInt16($bytes, $at + 78)
    }
}
if ($flags -ne 0x800) { throw 'Install-Ferrum.exe would load libraries from its own folder.' }

# What only tests may use, and what tells who built this.
$words = @('FERRUM_TEST_', $env:USERPROFILE, $project, "\Users\$env:USERNAME\") | Select-Object -Unique
foreach ($name in 'ferrum.dll','Install-Ferrum.exe') {
    $bytes = [IO.File]::ReadAllBytes("$folder\$name")
    foreach ($encoding in [Text.Encoding]::GetEncoding(28591), [Text.Encoding]::Unicode) {
        # Wide text can begin at an odd place.
        foreach ($start in 0,1) {
            $text = $encoding.GetString($bytes, $start, $bytes.Length - $start)
            foreach ($word in $words) {
                foreach ($form in $word, $word.Replace('\','/')) {
                    if ($text.IndexOf($form, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                        throw "$name contains something that must not be in a release."
                    }
                }
            }
        }
    }
}

$kind = if ($Rehearsal) { 'release-rehearsal' } else { 'release-assets' }
$assets = Join-Path $project "target\$kind\$version-$($revision.Substring(0,12))"
if (Test-Path -LiteralPath $assets) { throw "$assets is already there. Look at it and remove it first." }
$null = Invoke-Release make --folder $folder --out $assets --days $Days
# For the first installation. An installed Ferrum never downloads it.
# Everything lies in one folder, so unpacking never mixes it with other downloads.
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = Join-Path $assets "Ferrum-$version-win64.zip"
$archive = [IO.Compression.ZipFile]::Open($zip, 'Create')
try {
    Get-ChildItem -LiteralPath $folder -Recurse -File | ForEach-Object {
        $name = "Ferrum-$version/" + $_.FullName.Substring($folder.Length + 1).Replace('\','/')
        $null = [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $_.FullName, $name, 'Optimal')
    }
} finally { $archive.Dispose() }
# The last step. Everything above ran without the secret half of the key.
Invoke-Release sign --assets $assets @trust
Invoke-Release verify --assets $assets --scratch $scratch @trust
Get-ChildItem -LiteralPath $assets | ForEach-Object { Write-Host ('{0,12:N0}  {1}' -f $_.Length, $_.Name) }
Write-Host "SHA-256 of the archive: $((Get-FileHash -LiteralPath $zip).Hash.ToLowerInvariant())"
if ($Rehearsal) { Write-Host 'Rehearsal. Nothing here may be published.'; return }
$files = (Get-ChildItem -LiteralPath $assets | ForEach-Object { '"' + $_.FullName + '"' }) -join ' '
Write-Host "`nNothing was published. First publish the source with tools/publish.sh. Then this command makes the release:"
Write-Host "gh release create v$version --repo $repository --target main --title `"Ferrum $version`" --notes-file <file> --latest $files"
