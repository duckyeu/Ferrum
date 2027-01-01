# Windows CEF cache. Verification covers every file and directory loaded by
# cmake, cef-dll-sys, the linker and Chromium (including the cache manifest).
function Get-FerrumTreeDigest([string]$Directory) {
    $base = (Resolve-Path -LiteralPath $Directory).Path
    if ([IO.File]::GetAttributes($base) -band [IO.FileAttributes]::ReparsePoint) {
        throw 'Unexpected link at the root of the verified directory.'
    }
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($base)
    $names = [Collections.Generic.List[string]]::new()
    while ($pending.Count) {
        $folder = $pending.Pop()
        foreach ($entry in [IO.Directory]::EnumerateFileSystemEntries($folder)) {
            $attrib = [IO.File]::GetAttributes($entry)
            if ($attrib -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link in the verified directory.' }
            $name = $entry.Substring($base.Length + 1).Replace('\','/')
            if ($attrib -band [IO.FileAttributes]::Directory) {
                $pending.Push($entry)
                $name += '/'
            }
            $names.Add($name)
        }
    }
    $names.Sort([StringComparer]::Ordinal)
    $hash = if ($PSVersionTable.PSEdition -eq 'Desktop') {
        [Security.Cryptography.SHA256Cng]::new()
    } else {
        [Security.Cryptography.SHA256]::Create()
    }
    $lines = [Text.StringBuilder]::new()
    try {
        foreach ($name in $names) {
            $digest = '-'
            if (!$name.EndsWith('/')) {
                $file = [IO.File]::OpenRead([IO.Path]::Combine($base,$name))
                try { $digest = [BitConverter]::ToString($hash.ComputeHash($file)).Replace('-','').ToLowerInvariant() }
                finally { $file.Dispose() }
            }
            $null = $lines.Append($digest).Append('  ').Append($name).Append([char]10)
        }
        $tree = $hash.ComputeHash([Text.Encoding]::UTF8.GetBytes($lines.ToString()))
        return [BitConverter]::ToString($tree).Replace('-','').ToLowerInvariant()
    } finally { $hash.Dispose() }
}

function Assert-FerrumSdk([string]$Directory) {
    $expected = (Get-Content -Raw -LiteralPath "$PSScriptRoot\sdk.sha256").Trim()
    if ($expected -notmatch '^[a-f0-9]{64}$' -or (Get-FerrumTreeDigest $Directory) -ne $expected) {
        throw 'CEF cache failed verification. Use an empty FERRUM_SDK_CACHE to rebuild from the pinned archive.'
    }
}

function Initialize-FerrumSdk([string]$Cache, [switch]$Offline) {
    $pinPath = "$PSScriptRoot\cef.json"
    $pin = Get-Content -Raw -LiteralPath $pinPath | ConvertFrom-Json
    if ($pin.sha256 -notmatch '^[a-f0-9]{64}$' -or $pin.name -notmatch '^cef_binary_[a-zA-Z0-9.+_-]+_windows64_minimal\.tar\.bz2$') {
        throw 'Invalid CEF pin.'
    }
    $null = New-Item -ItemType Directory -Force -Path $Cache
    $cachePath = (Resolve-Path -LiteralPath $Cache).Path
    $sdk = Join-Path $cachePath $pin.sha256.Substring(0,16)
    if (Test-Path -LiteralPath $sdk) {
        Assert-FerrumSdk $sdk
        return $sdk
    }
    $archive = Join-Path $cachePath $pin.name
    $token = 'prep-' + [Guid]::NewGuid().ToString('N').Substring(0,16)
    $staging = Join-Path $cachePath $token
    $null = New-Item -ItemType Directory -Path $staging
    try {
        if (!(Test-Path -LiteralPath $archive)) {
            if ($Offline) { throw "The pinned CEF archive is missing from $cachePath." }
            $uri = 'https://cef-builds.spotifycdn.com/' + $pin.name.Replace('+', '%2B')
            $part = Join-Path $staging 'download.part'
            & curl.exe --proto '=https' --proto-redir '=https' --fail --location --retry 2 -o $part $uri
            if ($LASTEXITCODE) { throw 'CEF download failed.' }
            if ((Get-FileHash -LiteralPath $part -Algorithm SHA256).Hash -ne $pin.sha256) { throw 'Untrusted CEF archive.' }
            # If another worktree populated this cache, validate its copy below.
            try { [IO.File]::Move($part, $archive) }
            catch [IO.IOException] { if (!(Test-Path -LiteralPath $archive)) { throw } }
        }
        if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $pin.sha256) { throw 'CEF SHA-256 mismatch.' }
        # Drop the distribution's long version prefix before extraction. It
        # otherwise pushes generated wrapper filenames past legacy MAX_PATH.
        $directory = Join-Path $staging 'src'
        $null = New-Item -ItemType Directory -Path $directory
        & tar.exe -xf $archive --strip-components 1 -C $directory
        if ($LASTEXITCODE) { throw 'CEF extraction failed.' }
        $flat = Join-Path $staging 'flat'
        $null = New-Item -ItemType Directory -Path $flat
        foreach ($subdir in 'Release','Resources') {
            Get-ChildItem -LiteralPath "$directory\$subdir" | Copy-Item -Destination $flat -Recurse
        }
        foreach ($item in 'CMakeLists.txt','cmake','include','libcef_dll','CREDITS.html','LICENSE.txt') {
            Copy-Item -LiteralPath "$directory\$item" -Destination $flat -Recurse
        }
        Copy-Item -LiteralPath $pinPath -Destination "$flat\archive.json"
        Assert-FerrumSdk $flat
        # The verified tree becomes visible to other worktrees in one rename.
        $source = (Resolve-Path -LiteralPath $flat).Path
        if ((Split-Path -Parent $source) -ne $staging -or (Split-Path -Parent $sdk) -ne $cachePath) {
            throw 'Unexpected CEF staging path.'
        }
        try { [IO.Directory]::Move($source, $sdk) }
        catch [IO.IOException] {
            if (!(Test-Path -LiteralPath $sdk)) { throw }
            Assert-FerrumSdk $sdk
        }
        return $sdk
    } finally {
        $owned = (Resolve-Path -LiteralPath $staging).Path
        if ((Split-Path -Parent $owned) -ne $cachePath -or (Split-Path -Leaf $owned) -ne $token) {
            throw 'Unexpected CEF staging path. Cleanup skipped.'
        }
        Remove-Item -LiteralPath $owned -Recurse -Force
    }
}
