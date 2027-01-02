# Ferrum

A Chromium browser for Windows, written in Rust. Pages are rendered by the Chromium Embedded Framework in its sandbox. Everything around them, from the tab strip to the settings, is drawn by a small native toolkit in this repository, without a web page or Electron in between.

**This is a development build. There are no releases yet and so no updates, so do not use it as your daily browser.**

## Build

Windows 10 or 11 x64, Rust with the MSVC toolchain, Visual Studio C++ tools with CMake and Ninja.

```
powershell -File tools/build.ps1            debug build in target/debug/Ferrum.exe
powershell -File tools/build.ps1 -Release   optimized build
powershell -File tools/build.ps1 -Check -Smoke   lints, unit tests and the real browser
```

The first build downloads the pinned CEF archive and checks it against the SHA-256 in `tools/cef.json`.

## Where things are

| Path | Contents |
| --- | --- |
| `crates/contract` | Plain types between the browser and its interface |
| `crates/core` | Tabs, navigation rules, profiles |
| `crates/host` | Chromium: web views, handlers, start and shutdown |
| `crates/migration` | Reading bookmarks and history of other browsers |
| `crates/vault` | Encrypted passwords, not connected yet |
| `crates/resources` | Process measurements and memory policy |
| `crates/ferrum-ui` | The toolkit: layout, painting, motion, accessibility |
| `crates/ferrum-shell` | The browser's interface |
| `crates/update` | Signed updates and installed versions |
| `crates/launcher` | Starts the installed version, installs and removes Ferrum |
| `crates/release` | Makes and signs the files of a release |
| `crates/browser-tests` | Tests that drive the real browser |

[Using Ferrum](docs/guide.md) is the guide for users, [TASKS.md](TASKS.md) lists what works and what is missing. [ARCHITECTURE.md](ARCHITECTURE.md) explains the boundaries, [docs/testing.md](docs/testing.md) the tests, [ROADMAP.md](ROADMAP.md) what is planned.
