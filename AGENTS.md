# Working on Ferrum

Ferrum is a Windows-first Rust browser. The current milestone is a working native browsing loop with a verified sandbox and a narrow integration boundary. Read ARCHITECTURE.md, TASKS.md and HANDOFF.md before editing. Treat ROADMAP.md as planned work unless TASKS.md records evidence.

## Coordination

- Start concurrent work from a committed base in an isolated T3 Git worktree. No generated SDKs, copied browser profiles, credentials or build output in Git.
- Codex owns develop/core, workspace manifests and lockfile, crates/contract, crates/host, crates/core, the Windows build, tests and integration. Codex 2 owns crates/resources in its prepared worktree. Claude owns develop/interface, crates/ferrum-ui, crates/ferrum-shell, DESIGN.md and CLAUDE.md.
- Coordinate contract changes first. Keep native types and renderer handles out of ferrum-contract. Each component owns its implementation. Use a short worktree handoff under docs/ for cross-team changes. The integrator merges those notes into the shared logs.
- Commit small tested units. Send the commit hash, checks, behavior changes and remaining risks to the integrator. Only the integrator updates the canonical Cargo.lock during parallel work. No push or publication without authorization. The public repository gets commits only through tools/publish.sh, which removes private author addresses. Never push a branch to it directly.

## Engineering rules

- Block insecure fallbacks. Keep the matching CEF bootstrap, renderer sandbox, normal TLS validation and Chromium isolation. Never pass arbitrary arguments from the user to Chromium. Never terminate shared renderers.
- Keep web data untrusted. No native JS bridge, privileged URLs in a web renderer or diagnostics containing URLs, page text or credentials. Prefer no collection to speculative telemetry. Use separate temporary profiles in tests.
- Work on the event loop without sleeping or busy polling. Confine native handles to documented threads and keep unsafe blocks small with safety comments. Report confirmed lifecycle changes only.
- Each visible control must work. Use native keyboard and accessibility behavior. Do not substitute invented metrics for unavailable measurements.
- Run cargo fmt, focused cargo test -p <crate> and cargo clippy -p <crate> --all-targets -- -D warnings. For integration use tools/build.ps1 -Check -Smoke, which also runs the real browser (docs/testing.md). Record untested paths and release blockers.
