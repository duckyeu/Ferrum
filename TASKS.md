# Milestone ledger

| Owner | Scope | Dependency | State |
| --- | --- | --- | --- |
| Codex | Inspect Windows, Rust, native SDK and Chromium options | Local toolchain | Inspected |
| Codex | Lock CEF and prove sandbox bootstrap, page load, input and orderly exit | SHA-256 verified SDK | In progress |
| Codex | Contract, controller, secure navigation, persistence and host | CEF probe, shared types | In progress |
| Claude | Native toolkit, shell, layouts, local pages, design system, keyboard support | Contract and window ownership | Assigned |
| Codex 2 | Rust resource policy, process tree sampler and focused tests | Contract types | Assigned |
| Codex + Claude | Review integrated shell and test native input and accessibility | Tested worktree commits | Pending |
| Codex | Locked release build, real multiprocess smoke and handoff | Integrated shell | Pending |

## Resource contract

Package ferrum-resources in crates/resources depends on ferrum-contract. Expose Sampler::new() and sample(&mut self) -> Metrics for the current process and its own descendants. Keep CPU utilization normalized to the whole machine, never expose unrelated processes or aggregate duplicate PIDs. Do not set timings or graph samples owned by the controller. Tests must cover unavailable data, process churn and first sample behavior.

Expose a pure policy with monotonic time, pressure, profile, protection evidence and LRU ordering. Disabled means no automatic actions. Treat unknown protection signals as protected. Return recommendations only. No process management or synthetic success. Document your concrete API for the host. A missing CEF capability blocks a transition regardless of the policy recommendation.
