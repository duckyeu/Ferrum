# Architecture decisions

## 001 • Windows x64, CEF and Rust

Use the [CEF binary distribution](https://cef-builds.spotifycdn.com/index.html) with the matching [cef-rs bindings](https://github.com/tauri-apps/cef-rs), the [Windows sandbox bootstrap](https://github.com/chromiumembedded/cef/blob/master/docs/sandbox_setup.md) and a Rust DLL. The first pin is CEF 158.0.7 with Chromium 158.0.8127.108. This is a development pin. Recheck upstream patches before distribution. The release executable, chrome_elf and client DLL need coordinated [signing](https://github.com/chromiumembedded/cef/blob/master/docs/code_signing.md).

| Option | What it offers | Constraint for Ferrum |
| --- | --- | --- |
| CEF | Independent Chromium runtime, windowed web content, request handlers and C API | Requires maintained binary updates. Limited Chrome UI extension support and lifecycle hooks |
| Direct Chromium //content integration | Detailed WebContents and process control | Substantial [native build](https://chromium.googlesource.com/chromium/src/+/main/docs/windows_build_instructions.md) and continual C++ API maintenance. Essential Chrome services require additional integration |
| Chromium fork | Broadest reach into tab lifecycle, extensions and browser services | Ongoing security rebases, toolchain, signing, storage and distribution costs are too large for the first validation |
| WebView2 | Installed Evergreen runtime and native Windows hosting | Tied to the Microsoft runtime and [its browser feature constraints](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/browser-features). Does not meet the independent cross-platform engine goal |

Use [windowed Alloy style](https://github.com/chromiumembedded/cef/blob/master/docs/architecture.md) with Chromium's current runtime. Chrome Web Store installation is unverified and unsupported. [Chrome toolbar-dependent extension functionality](https://github.com/chromiumembedded/cef/issues/3859) is a known gap. Test a future extension strategy separately before exposing any controls. Reconsider a maintained upstream CEF contribution or Chromium integration if documented APIs cannot meet the lifecycle and extension requirements.

## 002 • Native interface and execution

Use Rust Windows bindings and windowed HWNDs for direct Chromium input, composition, DPI and IME. Native drawing and edit controls let the shell share the CEF message pump. Slint would add a second toolkit event model and require additional embedding validation. A custom off-screen compositor adds texture synchronization, accessibility and input complexity. Use an event queue and bounded worker responsibilities. No Tokio runtime is required to drive a Win32 loop. Use Serde for bounded structured data. Consider SQLite for transactional and indexed history. Do not enable tracing of private page data.

## 003 • Lifecycle truthfulness

[CEF's browser host](https://github.com/chromiumembedded/cef/blob/master/include/cef_browser.h) distinguishes windowed and off-screen visibility. The pinned headers have no direct tab freeze or discard API. Validate supported actions individually. A hidden window stays Background. Lazy restoration can avoid creating a renderer. A real discard must close the individual browser, receive completion and keep a recoverable record. Never kill a process based on a tab ID. Unknown audio, capture, upload, document safety or other critical work must inhibit automatic reclamation. Keep destructive automation off until evidence is reliable.

## 004 • Local builds and distribution

The archive name, ABI identity and SHA-256 are pinned in tools/cef.json. Cargo.lock pins Rust dependencies. Release and debug clients both use the same release CEF bootstrap. Cache the verified SDK outside version control. Reproducible dependency selection does not imply byte-identical signed binaries. No externally distributed build is approved.
