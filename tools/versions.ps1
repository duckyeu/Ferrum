# Windows CEF builds are not sorted by Chromium version in the public index.
function Compare-FerrumRuntime($Pin, $Cef, $Chrome) {
    $pinned = $null
    $latest = $null
    foreach ($entry in $Cef.windows64.versions) {
        if ($entry.channel -cne 'stable') { continue }
        $version = [version]$entry.chromium_version
        if ($entry.cef_version -cnotmatch '^(\d+\.\d+\.\d+)\+g[0-9a-f]+\+chromium-(\d+\.\d+\.\d+\.\d+)$') {
            # Historical CEF 3 binaries predate the modern version scheme.
            if ($entry.cef_version.StartsWith('3.')) { continue }
            throw 'Unexpected stable CEF version format. Review the build catalog.'
        }
        $cefVersion = [version]$Matches[1]
        if ($version -ne [version]$Matches[2]) { throw 'Inconsistent CEF version metadata.' }
        foreach ($file in $entry.files) {
            if ($file.type -cne 'minimal') { continue }
            $candidate = [pscustomobject]@{ Engine = $version; Cef = $cefVersion }
            if ($file.name -ceq $Pin.name) {
                # SHA-1 is only an index identifier. SDK verification uses SHA-256.
                if ($pinned -or $file.sha1 -cne $Pin.sha1 -or $file.type -cne $Pin.type) {
                    throw 'Ambiguous or mismatched CEF catalog entry.'
                }
                $pinned = $candidate
            }
            if (!$latest -or $version -gt $latest.Engine -or
                ($version -eq $latest.Engine -and $cefVersion -gt $latest.Cef)) {
                $latest = $candidate
            }
        }
    }
    if (!$pinned) { throw 'The SDK pin is missing from the stable Windows x64 minimal CEF catalog.' }
    $stable = $null
    foreach ($release in $Chrome.versions) {
        if ($release.version -cnotmatch '^\d+\.\d+\.\d+\.\d+$') { throw 'Unexpected Chrome version format.' }
        $version = [version]$release.version
        if (!$stable -or $version -gt $stable) { $stable = $version }
    }
    if (!$stable) { throw 'No Windows x64 stable Chrome versions found.' }
    [pscustomobject]@{
        Pinned = $pinned
        Latest = $latest
        Chrome = $stable
        UpdateCef = $pinned.Engine -lt $latest.Engine -or $pinned.Cef -lt $latest.Cef
        BehindChrome = $pinned.Engine -lt $stable
    }
}
