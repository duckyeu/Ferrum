# Testing the real browser

`tools/build.ps1 -Smoke` builds Ferrum and runs `crates/browser-tests` against it. The driver starts every case as a process of its own on a desktop of its own, so no window appears on the desktop of the person running it and up to three cases run at the same time. Each case has a fresh profile, a fresh temporary folder and a web server on a random loopback port (`site.rs`). Nothing leaves the machine and no profile of a user is touched. A job object ends every process of a case with it.

The driver uses the browser the way people and screen readers do. It finds controls through UI Automation, presses them with mouse messages, types into the window that has the keyboard and reads window titles, the saved profile and the requests that reached its server. It opens no debugging port. Windows Hello never appears: debug browsers get its answer from the test, and no case confirms anything in a release browser. No case copies, because all desktops share the clipboard of the user. A case that fails leaves a picture of the window, the list of its controls and its log under `target/browser-tests`.

```
cargo run -p browser-tests                       every case, debug browser
cargo run -p browser-tests -- --release          the release browser in target/release
cargo run -p browser-tests -- --exe <path>       any other copy, such as a package
cargo run -p browser-tests -- find sleep         cases whose name contains a word
cargo run -p browser-tests -- --keep             keeps pictures of every step
```

| Cases | What they prove |
| --- | --- |
| engine | The offline probe renders, finds text and exits. Every renderer has a restricted token at low or untrusted integrity, and no child process gets a switch that weakens Chromium |
| pages | Mouse input, back and forward, reload, bookmarks, redirects, links and popups as tabs, failed loads, websites that cannot open Ferrum's own pages |
| keyboard | Shortcuts from inside a page, the way back into the page, menus, find with counts and options, suggestions and switching to open tabs |
| library | Import and export of bookmarks through the dialogs of Windows, clearing data and on exit with a search through every file of the profile, an own search engine, tab search and sites of a new tab |
| privacy | Refused tracker requests and exceptions, cookies of a framed site, Global Privacy Control, HTTPS first with the way back, an own DNS server, clearing one site |
| session | Tab groups, every tab layout with a live page, window resizing, lazy session restore, settings, separate profiles, private windows that leave nothing behind |
| lifecycle | Hidden pages that stop, automatic freezing and closing, what protects a page from it, the command that frees memory, sleep and waking with measured memory, forms that are never sent twice, pages that keep the window open |
| updates | Installing from a folder, an update that fetches only the app, the restart with the same tabs, a version that does not start and the way back, private windows and metered connections, removal, and that release builds have no switches for tests |
| passwords | Adding, editing, deleting and showing accounts, import of an exported file, a search for the password in every file and every control, refusal without Windows Hello, no way in for websites and private windows, no test answers in release builds |

`cargo test --workspace` covers the parts without a browser. Each test of the shell also reads the whole interface through the accessibility consumer, which refuses broken references and controls without a name.

## Memory of a sleeping page

The first measurements ran on Windows 11 Pro x64 on 2026-12-31 with the debug host at 8358b38, CEF 158.0.7 and the first native shell. The case `lifecycle-sleep` repeats them on every run and prints its values. The workload is one page retaining a filled 64 MiB Uint8Array while a native new tab is selected. Hiding the viewport preserves its CEF browser. Declining discard preserves it too. Confirming discard closes the CEF browser and destroys its child HWND. Selecting the dormant record creates a new child, requests the test page exactly once and runs the script again.

| Consecutive run | Private bytes before | After discard | After reload | Observed decrease | Process counts |
| --- | ---: | ---: | ---: | ---: | --- |
| 1 | 318582784 | 231231488 | 322269184 | 83.3 MiB | 7 → 6 → 7 |
| 2 | 317771776 | 231657472 | 318914560 | 82.1 MiB | 7 → 6 → 7 |
| 3 | 328097792 | 235302912 | 322772992 | 88.5 MiB | 7 → 6 → 7 |

Each value is the median of three process-tree snapshots, 180 ms apart. The measurement sums Windows process private memory across this browser and its Ferrum descendants. It includes process overhead, other browser activity and allocator variation. The page has a deliberately large touched allocation. These are aggregate deltas for a controlled workload, with no attempt to assign memory to a shared renderer or infer typical savings. The harness also records the time from the test click until a new title is observed. That time includes variable UI polling delay and differs from the application's load-completion metric.

A deliberately broken connection may cause multiple transport attempts before the error. The fixture checks the original method and the request counts before and after the F5 command.

## Limits

Automatic rest and its limits are described in [features/memory.md](features/memory.md). The manual path warns about possible data loss, excludes pinned, active, loading and unrepeatable entries and respects Chromium's unload decision. Back and Forward history can retain verified addresses. Form and script state do not come back. A new dormant session record has no live renderer. A merely hidden live page stays Background.

Repeat on final UI integration, Windows 10, additional GPUs, shared-renderer scenarios and representative multi-tab workloads. No competitor benchmark or production battery claim follows from these runs.
