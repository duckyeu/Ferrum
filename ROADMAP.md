# Ferrum roadmap

1. **Architecture and validation.** Verify native rendering, input, sandbox tokens and process separation. Lock the SDK, write the trust model and land the shared interface. Gate on a local executable, tests and independent review.
2. **Functional foundation.** Integrate the native address bar, browser commands, live tab layouts, profiles, preferences and lazy session recovery. Gate on navigable Chromium content, clean close and relaunch.
3. **Usability.** Expand the design system, accessibility, tab groups, workspaces, split views, bookmarks, downloads, history, shortcuts and native new tab. Test DPI changes, multiple monitors, keyboard and screen readers.
4. **Resource management.** Validate protected-tab signals, freezing, discard and restoration. Verify savings with equivalent workloads against other browsers. Add GPU diagnostics, supported acceleration controls, battery-aware profiles and process-level attribution.
5. **Privacy and migration.** Audit request blocking and filter updates, HTTPS and DNS policy, site permissions, private windows, Hello-gated DPAPI storage, authorized imports and first launch. Do not bypass another application's protections.
6. **Production readiness.** Require Windows 10 and 11 compatibility, recovery and backup tests, security reviews, dependency and license audits, a signed installer, reproducible releases and a maintained Chromium security patch process. Signed automatic updates with a way back exist and wait for a review, a key and the first release ([docs/releasing.md](docs/releasing.md)). No public release until all critical gates pass.

Later stages depend on demonstrated engine capabilities. When evidence is incomplete, report the gap and keep the affected automation disabled.
