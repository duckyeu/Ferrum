# Integration notes

- `develop/interface` is the integration branch. It contains all of `develop/core`. Feature branches start from it, merge it before they hand over, and are merged after `tools/build.ps1 -Check` and the whole browser suite pass in debug and release.
- A worktree needs no second download of the SDK: set `FERRUM_SDK_CACHE` to the `target/sdk` folder of another checkout.
- The release suite skips the contents of the download cases, because only debug builds can save to a folder of the test. Run `downloads` in debug too.
- Code that inserts, moves or removes tabs calls `groups::repair`.
- `prefs::start` runs before the first page, so that Chromium keeps no history of its own. Exit code 7 means that it refused.
- `erase.txt` in a profile lists site data that the next start deletes.
- The user may be working on the same computer. Run one heavy job at a time at low priority. The test driver keeps keys that are physically held out of the cases (`with_modifiers`).
- `tools/package.ps1` stops while a dependency has no licence notice. Add the verified upstream text to `third-party`, do not skip the check.
- Open security and release gates are in [ROADMAP.md](ROADMAP.md).
