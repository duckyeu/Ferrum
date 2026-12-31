# Integration notes

The repository started empty on Windows 11 Pro x64. Rust 1.99.1 MSVC, Visual Studio 2026 Community, Windows SDK 10.0.26100.0, CMake 4.4.2 and Visual Studio's bundled Ninja are available. Git main is the shared starting point. System engineering continues on develop/core. No remote or release channel was configured.

Use the committed contract and ownership in AGENTS.md. Keep generated output in target/. From a worktree the native shell and policy crates can be built independently of CEF. Do not copy personal browser profiles. Record test evidence, failures and unsupported behavior in each handoff. The current security and distribution gates are tracked in ROADMAP.md.

The initial debug binary is a bootstrap probe only. It returned 0 through the matching CEF executable after Initialize and Shutdown. This proves DLL loading and CEF initialization. Rendering, input and live renderer sandbox verification remain separate gates. The shortcut test and focused Clippy check passed. A shared absolute FERRUM_SDK_CACHE can point at the first checkout's target/sdk to avoid redownloading the SDK.
