# Releasing

How a version reaches the people who use it. The tools prepare everything and never publish: the last command is always typed by a person who decided to do it.

**No release has been made and no key exists yet.** Before the first one read the section "Before the first release".

## The key

Whoever has the private key can make every installed Ferrum run any program. It belongs to one person, on one computer, outside of every repository and every synchronized folder.

Create it once, in PowerShell from the top of the repository:

```
New-Item -ItemType Directory -Force "$env:LOCALAPPDATA\FerrumRelease"
cargo run -p ferrum-release -- keygen --out "$env:LOCALAPPDATA\FerrumRelease\signing.key"
```

It asks twice for a new passphrase of at least 16 characters. Use five or more random words. The passphrase is only ever typed in the console: no command takes it as an argument, from a variable or from a file. Ferrum's tools cannot recover it.

It prints only the public half, 128 characters. Put them on a line of their own into `crates/update/release-keys.txt` and commit that. The file with the private half is encrypted with the passphrase, and then once more by Windows (DPAPI) for this Windows account. Copied to another computer it is useless, and after a new installation of Windows too. So make a backup at once:

```
cargo run -p ferrum-release -- backup --key "$env:LOCALAPPDATA\FerrumRelease\signing.key" --out E:\ferrum-key.backup
```

It asks for the passphrase of the key and then for a new one for the copy, which may be the same. Keep the file on two USB sticks in different places, and the passphrase somewhere else, for example in a password manager. Try the backup once with `restore --from E:\ferrum-key.backup --out <new file>`, compare the printed public half, and delete that new file.

**What the passphrase does not prevent.** The script signs as its last step, after all builds and tests, and only then is the key open for a moment. Before, every program and every build script of a dependency that runs under this Windows account could have used the key without a word. Now it has to do more, but it still can:

- read the passphrase while it is typed, or the memory of the tool while it signs,
- replace `ferrum-release.exe` or the script, which are built and lie under the same account,
- put something into `ferrum.dll` before it is signed. The signature then says that it is genuine.

So look at changes of `Cargo.lock` before a release, and do not install anything else in this account that you would not trust with every Ferrum out there. A Windows account or a computer that is only used to release is better. A key that never leaves a hardware token would be the real solution and is not built.

**The key is lost, without a backup.** Installed copies accept nothing any more, and nobody can change that. Make a new key, publish a new version and ask everybody on the release page to install it by hand. Installing over the old version keeps the profiles.

**The key may be stolen.**

1. Delete or hide nothing yet. Look at the releases on GitHub: is there one that you did not make? If so, remove it at once and change the password, sessions and tokens of the GitHub account. A thief needs the key *and* a way to answer in place of GitHub.
2. Make a new key. In `release-keys.txt`, replace the old public half with the new one.
3. Publish a version signed with both keys (`-Key` new, `-SecondKey` old). Installed copies accept it because of the old signature. From then on they trust only the new key.
4. Say openly what happened and since when. Copies that were not updated still trust the stolen key, so recommend to install the new version by hand over the old one. This also forgets a false highest version number, with which a thief could stop all later updates. If a false version was really installed, the installer refuses with "newer". Then Ferrum has to be uninstalled first. The profiles stay if the question about them is answered with No.

**A planned change** works the same way. Go on signing with both keys for some months, so that copies which were not used for a while can follow. Whoever comes back later has to install by hand. **Every** release and renewal in this time needs `-SecondKey`. The tool refuses a renewal with fewer signatures than before, but it cannot know whether a new release should have two. It prints the public half of every key that signed: compare them.

## A release

1. Raise `version` in `Cargo.toml` (three numbers below 1000). Every release needs a higher one. Nobody can go down again, so a bad release is repaired by a higher number with the old contents.
2. Run `cargo check` once for the lockfile, and commit.
3. Run `tools/build.ps1 -Release -Check -Smoke` and the steps for clean computers from [SECURITY.md](../SECURITY.md).
4. Make the files:

```
powershell -File tools/release.ps1 -Key "$env:LOCALAPPDATA\FerrumRelease\signing.key"
```

The script refuses changes that are not committed, a version that is not higher than every published one, a test key, and a first key that the browser does not know. It builds, runs all checks and the licence check, searches the programs for switches of tests and for paths of this computer, packs, then asks for the passphrase, signs, and checks the result with the code that the browser uses. Nothing is built after the passphrase was typed. Everything ends up in `target/release-assets/<version>-<commit>`:

| File | For |
| --- | --- |
| `Ferrum-<version>-win64.zip` | People who install Ferrum for the first time |
| `ferrum-app-<hash>.pkg`, `ferrum-engine-<hash>.pkg` | Installed copies |
| `ferrum-stable.json`, `ferrum-stable.json.sig` | Installed copies |

5. Unpack the zip on a computer without development tools, open the folder `Ferrum-<version>` in it and try it: install, browse, uninstall.
6. Publish the source with `tools/publish.sh`. Then run the `gh release create` command that the script printed, with your notes. It must carry all five files and the tag `v<version>`, and it must be marked as the latest release. Installed copies ask for the latest one.
7. Look at the release page, then press "Check now" in an installed older version.

Never replace a package of a published release. Ferrum compares hashes, so a changed file only breaks the update.

**The signature ends** after 90 days (`-Days`, 400 at most). If no new version comes until then, installed copies report that the information is too old. Renew it in time. This changes only the two small files:

```
powershell -File tools/release.ps1 -Key <file> [-SecondKey <old file>] -Renew target/release-assets/<version>-<commit>
```

For some seconds only one of the two new files is on GitHub. Installed copies that ask just then try once more.

**To try all steps without a real key**, make a test key, which has no passphrase, somewhere outside of the repository and use `-Rehearsal`. The result goes to `target/release-rehearsal` and no release build accepts it:

```
cargo run -p ferrum-release -- keygen --test --out "$env:TEMP\ferrum-test.key"
powershell -File tools/release.ps1 -Key "$env:TEMP\ferrum-test.key" -Rehearsal
```

## A security release of Chromium

Chrome publishes fixes about every week, and some of them close holes that are already used. Ferrum gets them only through CEF, usually some days later.

1. Look at [Chrome Releases](https://chromereleases.googleblog.com/) for the stable desktop version and the words "exists in the wild". Then look at the [CEF builds](https://cef-builds.spotifycdn.com/index.html) for a stable Windows 64-bit build with that version or a newer one. `tools/audit.ps1` compares the pinned version.
2. If there is one, change the version as described in [SECURITY.md](../SECURITY.md), section "Chromium and dependency updates". All steps belong together: `tools/cef.json`, `tools/sdk.sha256`, the `cef` crate, and the numbers in `crates/host/src/bootstrap.rs`.
3. Run everything, raise the last number of the version, release. Everybody downloads the engine this time.
4. If CEF has no build yet and the hole is being used, say so in the notes of the latest release and recommend another browser until then.

Automatic updates are a promise. If nobody can keep it for more than a week or two, write that at the top of the README and the release page.

## Before the first release

- Decide that Ferrum should be distributed at all, and who watches Chromium's releases.
- Choose a licence for the repository. Without one nobody may use the source.
- The open gates in [SECURITY.md](../SECURITY.md): the security review, a current Chromium, Windows 10, clean computers.
- Think about a certificate for Windows signatures. Without one SmartScreen warns everybody at the first start.
- Create the key and try the backup.
