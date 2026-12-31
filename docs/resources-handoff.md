# Resource integration

Add ferrum-resources to the host and regenerate the canonical lockfile. Retain one
`ferrum_resources::Sampler::new()` on a worker. Send `sample(&mut self) -> Metrics`
to the controller, preserving controller timings and history. No CEF dependencies.

Toolhelp supplies PID edges only. Each reachable candidate gets limited query rights
for identity and counters, with no VM read or control rights. Creation time checks
reject older branches and post-snapshot replacements. No handles survive a call.
This is sampling, not an atomic census or security boundary. Orphans behind exited
ancestors and processes entirely between snapshots can be missed. Clock changes
can invalidate timestamp checks. Working sets include shared pages in each process.
PrivateUsage measures private commit. Neither indicates reclaimable RAM.

Failed enumeration or identity checks invalidate tree totals and reset CPU.
Memory failure alone leaves counts and CPU usable. CPU requires two comparable
PID/creation sets and uses kernel plus user deltas over monotonic elapsed time
and all active logical CPUs. System RAM and AC status are independent.

Use `policy::Pressure::from_metrics(&metrics)` and
`Policy::new(settings.memory).recommend(now, last_attempt, pressure, &tabs)`.
Use monotonic Durations and unique web Candidate IDs. Defaults are provisional.
High begins at 10% available RAM, critical at 5%. Conservative requires critical
and uses 30 minutes idle / 5 minutes cooldown, Balanced 15 / 2 minutes and
Aggressive 5 minutes / 30 seconds. Override min_idle and cooldown as needed.
Disabled never acts. Protections default to unknown. Require positive evidence
of safe recovery including forms and POST, transfers, capture and other work.
ConsiderDiscard identifies one oldest eligible tab with idle duration and pressure.
Keep automation off pending reliable evidence and CEF capability checks. Revalidate
before acting and await confirmed close before recording a discard.

## Windows x64 checks

Passed cargo fmt -p ferrum-resources, cargo clippy --offline -p ferrum-resources
--all-targets -- -D warnings and cargo test --offline -p ferrum-resources.
Reproduce with `cargo test --offline -p ferrum-resources --test tree -- --nocapture`.
Debug test process plus nested idle helpers went 1 → 3 → 1. Stable sample over
roughly 250 ms measured 0% CPU, 4,624,384 private bytes and 25,939,968 working
set bytes. This measures the test harness only. PID reuse and denied queries
were simulated. Live sandboxed CEF, battery transitions, multiple processor
groups and native UI integration remain unverified.
