# Updates

An installed Ferrum keeps itself up to date from the releases on GitHub. **Nothing is published yet, and the repository has no key yet.** Until both exist, every build says in the settings that it does not look for updates.

## What the user sees

**Installing.** `Install-Ferrum.exe` in the unpacked folder asks once and copies Ferrum to `%LOCALAPPDATA%\Programs\Ferrum`, for this Windows account and without an administrator. It adds one entry to the Start menu and one to the list of installed apps. Nothing else stays behind: no service, no scheduled task, no program that runs in the background.

**Settings, "Updates".** The state in a sentence, the versions of Ferrum and Chromium, "Check now" and "Update automatically", which is on for an installed copy. A copy that runs from a folder shows "Not installed" and never changes itself.

**A new version** is fetched while Ferrum runs and starts with the next start. A small button in the toolbar and an entry in the menu offer "Restart to update". The same tabs come back, also if "Restore tabs" is off, and also in the old version if the new one fails in its first seconds. Ferrum asks first if a page or the form for a password has typed text or a download still runs, and a page with unsaved changes can refuse as usual. While Windows asks about your passwords, Ferrum does not restart. The saved passwords are closed before the new version starts.

**When it asks.** One to three minutes after the start, then every 6 to 10 hours, and never more than once in 5 hours over all windows. On a metered connection it waits. "Check now" asks at once, also there. Turning "Update automatically" off ends a download that Ferrum started by itself. A connection that becomes metered during a download does not. Private windows neither ask nor download.

**What GitHub learns.** The IP address, the time and the name `Ferrum-Updater`, as with any visit. There are no cookies, no number of this installation and nothing about the user or the computer. The request for a package shows which version is fetched.

**If a new version does not start** twice, the next one that starts is the old one. The settings say so, and that version is not installed again.

**Uninstalling** from the list of apps removes the program and asks separately about the profiles. They stay unless the user says otherwise. The question names what would be lost, saved passwords first, because they have no other copy. Nothing is removed while any Ferrum has one of these profiles open. A removal that failed halfway can be repeated.

## Who is trusted

Only the holder of the key. GitHub, its download servers and the encrypted connection are treated as if somebody else controlled them.

- A release has a small manifest and a signature of it (ECDSA P-256 with SHA-256, checked by Windows). The public keys are compiled in from `crates/update/release-keys.txt`, two at most. The signature covers the exact bytes and is checked before anything reads them.
- The manifest names product, channel, platform, version, build number, date, end date, and for both packages name, size, SHA-256, unpacked size and the SHA-256 of the list of files inside. Anything unknown or extra is refused.
- The build number follows from the version (`major * 1000000 + minor * 1000 + patch`), so the two cannot contradict each other. Ferrum remembers the highest number that it ever saw signed and accepts nothing older, also if it did not install that one.
- After its end date a manifest is refused with a message. So nobody can hide newer releases for ever by repeating an old answer. Whoever controls the answers can still give none, and then the settings show an error instead of "up to date" once Ferrum has asked.
- Downloads come from `https://github.com/duckyeu/Ferrum/releases`. Redirects may only go there or to GitHub's two servers for release files. Answers have a limit for size. Manifest and signature must arrive within about a minute each, and a package must bring at least 64 KB a minute. A slower download is ended and continues the next time.
- Manifest and signature are two files. If they do not belong together, Ferrum fetches both once more after three seconds, because a release may have been published in between.
- The installer and the launcher take their libraries only from the folder of Windows, so a file that lies beside them in a download folder is not loaded. The archive has a folder of its own.

## Packages

| Package | Contents | Changes |
| --- | --- | --- |
| app | `Ferrum.exe`, `ferrum.dll`, the launcher, notices | with every version |
| engine | `libcef.dll` and everything else of CEF | only with a new Chromium |

An update downloads the engine only if no installed version has the same one. Otherwise its files are checked against their hashes and linked into the new folder (NTFS hard links), which takes no space. If the disk has no links they are copied. A broken download continues where it stopped.

Measured with a release build of 0.1.0 on 2 January 2027:

| | Download | Unpacked |
| --- | --- | --- |
| app, which is an ordinary update | 3.6 MB | 12.5 MB |
| engine | 135.3 MB | 440.7 MB |
| manifest and signature, which is a check | 875 bytes | |
| archive for the first installation | 199.2 MB | 453.2 MB |

The format is simple: a list of files with size and SHA-256, then their contents in blocks of 32 MiB, packed with LZMS by the Windows Compression API. Paths with `..`, drives, streams, device names, links or a second spelling of the same name are refused, as are wrong sizes, wrong hashes and anything after the end.

## On the disk

```
%LOCALAPPDATA%\Programs\Ferrum
  Ferrum.exe            the launcher; shortcuts and the taskbar point here
  state.json            which version starts, which one before, what failed
  versions\0.1.0-ab12cd34\Ferrum.exe, ferrum.dll, libcef.dll ...
  versions\0.1.1-98fe76dc\...
  downloads             unfinished packages
```

A new version is unpacked into a folder with another name, written to the disk, checked and then renamed. Only then the small `state.json` is replaced in one step. Whatever happens before leaves the old version as it was. A running version is never changed. Ferrum keeps the version before the current one. Older folders go as soon as no process uses them.

The launcher starts the current version and ends. Only after an update it waits until the browser reports that it works, for up to a minute. The browser reports after 5 seconds of normal work or at a clean end. Ending without a report counts as a failure, and so does a version that hangs until the user ends it. The next start then counts again, and after two failures the old version starts. Wrong arguments, and a profile that is already open, do not count, but they excuse only their own process: a second click does not hide that the first start hangs. Several quick clicks are one start.

If the new version cannot read a profile, the launcher starts the old one for it. That one says so if it cannot either. The new version is not blocked by this, because other profiles may work.

If `state.json` cannot be written, for example on a full disk, Ferrum starts anyway and only does not count.

**Profiles** are never touched by an update. An older version that starts after a failed update keeps fields and settings that it does not know, so they are still there when the newer one comes back. See `VERSION` in `crates/core/src/profile.rs` for the rule that changes must follow.

## Where it is

| | |
| --- | --- |
| `crates/update` | Keys, manifest, packages, download, versions on the disk, entries in Windows |
| `crates/launcher` | `Ferrum.exe` of the installation, and `Install-Ferrum.exe` |
| `crates/release`, `tools/release.ps1` | Making and signing a release, see [releasing](../releasing.md) |
| `crates/update/src/source.rs` | The only addresses that are asked |
| `crates/host/src/updates.rs` | When the browser looks, and the restart |
| `crates/ferrum-shell/src/pages/updates.rs` | The settings, the button and the entry in the menu |

## What the tests prove

Unit tests use hostile input: changed, cut, doubled and foreign signatures, wrong fields, versions in odd spellings, paths that leave the folder, packages with wrong sizes and hashes, servers that lie about the length, never end, send a byte now and then or redirect elsewhere. Whole updates run against a server on this computer, with a new engine, a damaged one, an interrupted download, a rollback and an expired manifest. Each of them checks that the old version still starts.

The cases `updates-*` use the real launcher and the real browser: installing from a folder, a check without a release, an update that fetches only the app, the question about typed text, the restart with the same tabs and with the password that the old version saved, removal that keeps the profile, a version that does not start and the way back, a profile that no version can read, a private window and a metered connection. `updates-release` starts the release build through the launcher and proves that the switches for tests are not in it and that the launcher loads libraries only from Windows.

Folders, Start menu and registry of these tests lie in the folder of the test. The address and the key of a test only exist in debug builds.

## Limits

- The files have no Windows signature (Authenticode). SmartScreen warns at the first installation, and that first download is only as safe as GitHub's page. Later updates are checked with the key.
- A program that runs as the same Windows user can change the installation, as it can with every program installed for one user.
- Going back only helps against a version that does not start. A version that hangs needs the user to end it, twice. One that starts and misbehaves later stays until the next release.
- Chromium changes its own files in the profile when it gets newer. Ferrum cannot undo that. After going back over a change of Chromium, an older one may drop cookies or site data that it cannot read.
- If `state.json` is deleted or unreadable, the launcher takes the newest complete version. The memory of failed versions and the choice against automatic updates are then gone as well. A program that only holds the file for a moment does not cause this.
- A window that stays open for weeks keeps its old version until it is restarted. The button in the toolbar is the only reminder.
- Tested on Windows 11 x64 only. Windows 10, drives without hard links and a real download from GitHub are untested.
