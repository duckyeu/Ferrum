# Windows lifecycle validation

Run `tools/lifecycle.ps1` after a checked build. The harness creates a non-interactive desktop in the current window station, launches its worker there and never switches the user's desktop. A test-only HTTP listener on a random loopback port supplies content from `tools/fixture.cs`. All profiles and images are disposable. The worker drives only windows belonging to its browser PID, including the native tab menu, discard warning and page-unload prompt. No debug port, process termination or profile belonging to a user is needed.

## Observations

The initial tests ran on Windows 11 Pro x64 on 2026-12-31 with the debug host at 8358b38, CEF 158.0.7 and the original integrated native shell. The workload is one page retaining a filled 64 MiB Uint8Array while a native new tab is selected. Hiding the viewport preserves its CEF browser. Declining discard preserves it too. Confirming discard closes the CEF browser and destroys its child HWND. Selecting the dormant record creates a new child, requests the test page exactly once and runs the script again.

| Consecutive run | Private bytes before | After discard | After reload | Observed decrease | Process counts |
| --- | ---: | ---: | ---: | ---: | --- |
| 1 | 318582784 | 231231488 | 322269184 | 83.3 MiB | 7 → 6 → 7 |
| 2 | 317771776 | 231657472 | 318914560 | 82.1 MiB | 7 → 6 → 7 |
| 3 | 328097792 | 235302912 | 322772992 | 88.5 MiB | 7 → 6 → 7 |

Each value is the median of three process-tree snapshots, 180 ms apart. The measurement sums Windows process private memory across this browser and its Ferrum descendants. It includes process overhead, other browser activity and allocator variation. The page has a deliberately large touched allocation. These are aggregate deltas for a controlled workload, with no attempt to assign memory to a shared renderer or infer typical savings. The harness also records the time from the test click until a new title is observed. That time includes variable UI polling delay and differs from the application's load-completion metric.

The same runs verified that F5 on a failed form response caused no further request, that a page with a user-activated beforeunload handler could veto exit and that a confirmed second close terminated normally. A deliberately broken connection may cause multiple transport attempts before the error. The fixture checks the original method and the request counts before and after the F5 command.

## Limits

Automatic reclamation remains disabled. The host cannot yet prove absence of all unsaved work, audio, capture, active transfers and other protected operations. The manual path warns about possible data loss, excludes pinned, active, loading and unrepeatable entries and respects Chromium's unload decision. Back and Forward history can retain verified addresses. Full form state, script state and scroll restoration are unverified. A new dormant session record has no live renderer. A merely hidden live page stays Background.

Repeat on final UI integration, Windows 10, additional GPUs, shared-renderer scenarios and representative multi-tab workloads. No competitor benchmark or production battery claim follows from these runs.
