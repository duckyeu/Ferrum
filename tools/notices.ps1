# The license text for each locked Windows dependency must be available offline.
function Write-RustNotices($Metadata, [string]$Stage) {
    $project = Split-Path -Parent $PSScriptRoot
    $utf8 = [Text.UTF8Encoding]::new($false)
    $sources = Get-Content -Raw -LiteralPath "$project\third-party\notices.json" | ConvertFrom-Json
    $licenses = Join-Path $Stage 'licenses'
    $null = New-Item -ItemType Directory -Path $licenses
    $index = [Collections.Generic.List[string]]::new()
    $index.Add('Ferrum Rust dependencies for Windows x64, including build tools and test dependencies.')
    $index.Add('See CREDITS.html and LICENSE.txt for the CEF distribution and Chromium components.')
    $index.Add('')
    $missing = [Collections.Generic.List[string]]::new()
    foreach ($pkg in ($Metadata.packages | Where-Object { $_.source } | Sort-Object name,version)) {
        $label = $pkg.name + '-' + $pkg.version
        if ($label -notmatch '^[A-Za-z0-9_][A-Za-z0-9._+-]+$') { throw 'Invalid package name.' }
        $dir = Split-Path -Parent $pkg.manifest_path
        $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object {
            $_.Name -match '^(LICENSE|COPYING|NOTICE|COPYRIGHT|UNLICENSE)([_.-]|$)'
        })
        if (!$files.Count) {
            # Use an independently checked notice only for the exact published source.
            foreach ($source in $sources) {
                $revision = $source.revisions.PSObject.Properties[$label]
                if (!$revision) { continue }
                $vcs = Get-Content -Raw -LiteralPath "$dir\.cargo_vcs_info.json" | ConvertFrom-Json
                if ($revision.Value -cne $vcs.git.sha1 -or $pkg.repository -cne $source.repository -or
                    $pkg.license -notin 'MIT OR Apache-2.0','Apache-2.0 OR MIT','MIT/Apache-2.0' -or
                    $source.file -notmatch '^[A-Za-z0-9_-]+-MIT\.txt$') {
                    throw "Review license provenance for $label."
                }
                $notice = Get-Item -LiteralPath "$project\third-party\$($source.file)"
                if ((Get-FileHash -LiteralPath $notice.FullName).Hash -ne $source.sha256) {
                    throw "Notice checksum mismatch for $label."
                }
                $files = @($notice)
                break
            }
        }
        if (!$files.Count) { $missing.Add($label); continue }
        $to = Join-Path $licenses $label
        $null = New-Item -ItemType Directory -Path $to
        foreach ($notice in $files) {
            if ($notice.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link in license directory.' }
            Copy-Item -LiteralPath $notice.FullName -Destination $to
        }
        $index.Add("$label    $($pkg.license)    https://crates.io/crates/$($pkg.name)/$($pkg.version)")
    }
    if ($missing.Count) { throw "Review missing crate notices for $($missing -join ', ')." }
    [IO.File]::WriteAllLines("$Stage\RUST-DEPENDENCIES.txt",$index,$utf8)
}
