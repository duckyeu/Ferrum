# Ferrum architecture

## Process and trust boundaries

Ferrum.exe is the release CEF Windows bootstrap renamed to load the adjacent Rust cdylib ferrum.dll. A matched libcef.dll supplies Chromium. The same executable starts all subprocesses. RunWinMain passes the bootstrap sandbox pointer to both CefExecuteProcess and CefInitialize. The browser process alone owns profiles, session state, commands, menus and trusted native pages. A renderer never receives a privileged binding. No loopback server, Electron, WebView2 dependency or separate always-running service is needed.

Windows x64 is the first target. The Win32 and CEF layers are deliberately separate from portable Rust policy. The bootstrap includes a Win10-compatible manifest and common controls v6. Set PerMonitorV2 before creating HWNDs. Chromium manages graphics compositing and sandboxed subprocesses. Keep the GPU blocklist and software fallbacks intact. See DECISIONS.md for constraints and primary sources.

## Single UI thread

Use CEF's native RunMessageLoop on the browser main thread for Win32 dispatch and CEF UI callbacks. Queue shell commands and engine notifications asynchronously. Avoid calling model code from a window callback while it is already processing a command. CEF objects stay on the documented thread. IO-thread callbacks inspect only immutable policy or owned thread-safe data. Disk writes and process sampling belong off the UI path.

- **ferrum-contract** in crates/contract contains plain values. Snapshot is the only shell input and CommandSink the only channel back. No CEF, HWND, renderer-supplied commands, JSON IPC or OS-specific dependencies. The shortcut function accepts Windows virtual keys and modifiers. AltGr passes through.
- **ferrum-shell** owns Window and native content, including the native edit control. Implement Window::create(snapshot: &Snapshot, emit: CommandSink) -> std::io::Result<Window>, hwnd(&self) -> isize, content_bounds(&self) -> Bounds, update(&mut self, snapshot: &Snapshot), focus_address(&mut self), show(&self), destroy(&mut self). The HWND is a borrowed live parent. Bounds are physical client pixels. Emit LayoutChanged on size or content bounds changes. Intercept WM_CLOSE and emit CloseWindow. Only the host initiates final destruction once all CEF children finish closing.
- **ferrum** in crates/host owns initialization, the CEF client, focus transfer and a windowed Alloy-style child for each live web tab. Use child HWND positioning, visibility and native input. Hide inactive children to prevent overdraw. Hiding never constitutes proof of resource reclamation. Retain the CEF lifetime until OnBeforeClose and reject stale callbacks after recreation.
- **ferrum-core** will own address resolution, stable tab IDs, tab order, navigation records, typed preferences and session persistence. History must not include userinfo or browser-internal failures. Do not recover POST requests by silently replaying them.
- **ferrum-update** in crates/update owns signed manifests, packages, downloads and installed versions. No CEF, interface or profile dependencies. Blocking work runs on threads of the caller. The host decides when to look. **ferrum-launcher** starts the current version of an installation and goes back if it does not start. **ferrum-release** makes the files of a release and is never shipped.
- **ferrum-resources** owns the Windows process sampler and resource policy. No CEF dependencies or process termination. See TASKS.md. Measured values require observation, estimates require explicit labeling and missing data remains unavailable.

## Origins and user intent

The trusted omnibox may dispatch a fixed set of ferrum:// routes as native views. Untrusted web navigation must never activate these routes. Accept ordinary HTTP and HTTPS web navigation. Do not turn malformed explicit URLs, local files or unsupported schemes into search requests. Send a query only when the user explicitly submits it. Keep certificate failures closed and unhandled permissions denied. No external protocol dispatch until an explicit approval flow exists. Saved passwords stay in the browser process, on a thread of their own. Commands and snapshots cannot hold one. See docs/features/passwords.md.

## Scope of the first boundary

One active tab per window, stable IDs per controller, one explicit profile root per browser process. A native page has no Chromium browser. Private sessions must not persist Ferrum history, preferences or session URLs. Workspace grouping will remain independent of profile isolation. The first contract exposes only settings and metrics intended for this milestone. Add typed request/reply tokens for future interactive permissions and downloads after their policies exist.
