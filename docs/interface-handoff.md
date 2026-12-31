# Native shell integration

The common baseline is 6296177. Merge 24212c4 before integrating the next interface contract from develop/core. That commit preserves tab titles for errors and suppresses retry and reload on a closed, unrepeatable form response. Ferrum must never issue a GET for a closed POST result.

## Interface additions

- Keep Window::create, hwnd, content_bounds, update, focus_address, focus_content, show and destroy. A browser-owned CEF view is a child HWND. A painted overlay on the parent cannot cover it. Reserve space for Find when shown, and use a separate browser-owned popup or toolbar space for transient hovered links. Never move web content under the pointer for a hover preview.
- Settings now includes accent (Blue, Straw, Bronze, Plum, Graphite, Custom with 0xRRGGBB) and motion (System or Reduced). The profile reader supplies defaults for old files and normalizes custom colors to 24 bits. Keep system high contrast above custom color choices.
- Tab.favicon is an optional shared Icon with tightly packed premultiplied BGRA, at most 64 by 64 pixels. No remote lookup from the shell. A missing icon is normal. Tab.muted is the user's requested state. Do not infer audibility from it. CEF audio interception would take over ordinary playback.
- Ctrl+F emits ShowFind. Tab.find contains matches and current (one-based or zero). Find takes text, forward and match_case. An empty string clears highlights and keeps the field open. Repeating the same query advances the search. FindNext takes forward and handles F3 or Shift+F3. StopFind clears selection, hides the field and returns focus to Chromium. Escape in a page with Find open is handled by the host. A different page or discarded tab closes its search. Keep query text transient, scoped to the live tab and out of diagnostic messages.
- Snapshot.hovered_url is a validated web address for the active tab only. It is separate from application status. Treat it as untrusted display text.

## Acceptance

Use test-only profiles and the existing assertions from tools/smoke.ps1. The root SDK cache can be shared read-only by setting FERRUM_SDK_CACHE to the absolute path of the original checkout's target/sdk. Do not change another worktree's target directory or profile. Keep UI Automation harness changes distinct from product edits. Preserve real keyboard selection, clipboard, undo, IME composition, accessibility names and values, clear focus and high-DPI behavior. Native EDIT controls already provide many of these behaviors. Replacing them requires equivalent test coverage. Verify WebView clipping, blank new tabs, both sidebars and Escape in a live page.

The integrator owns the shared contract, host, verification scripts and canonical Cargo.lock. Coordinate changes in a branch handoff. No new browser process, event loop or privileged JavaScript binding belongs in the shell.
