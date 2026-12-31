# Integration notes

The repository started empty on Windows 11 Pro x64. Rust 1.99.1 MSVC, Visual Studio 2026 Community, Windows SDK 10.0.26100.0, CMake 4.4.2 and Visual Studio's bundled Ninja are available. Git main is the shared starting point. System engineering continues on develop/core. No remote or release channel was configured.

Use the committed contract and ownership in AGENTS.md. Keep generated output in target/. From a worktree the native shell and policy crates can be built independently of CEF. Do not copy personal browser profiles. Record test evidence, failures and unsupported behavior in each handoff. The current security and distribution gates are tracked in ROADMAP.md.

The initial debug binary is a bootstrap probe only. It returned 0 through the matching CEF executable after Initialize and Shutdown. This proves DLL loading and CEF initialization. Rendering, input and live renderer sandbox verification remain separate gates. The shortcut test and focused Clippy check passed. A shared absolute FERRUM_SDK_CACHE can point at the first checkout's target/sdk to avoid redownloading the SDK.

On develop/core, the native child probe executed JavaScript in a local page. Three renderer tokens were restricted at untrusted integrity (S-1-16-0). A GPU process and two utility processes were also present. The renderer count is an observation for this run, not an expected count. Closing the probe initially hit Windows sharing violation 32 because Chromium held an empty debug log open. Directing disabled logging to the Windows null device allowed the temporary root to close successfully. This probe does not establish full site isolation, UI behavior or absence of all network traffic.

Claude contributed to the windowing contract before its provider reported a usage limit. The interface handoff is pending. The resource sampler from Codex 2 was integrated at 47d21a8. See docs/resources-handoff.md. Automatic discard remains disabled. The URL resolver and single-writer profile store have focused tests.
