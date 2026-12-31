# Ferrum interface work

Read AGENTS.md first. Claude owns the native shell and UI toolkit in a separate worktree. Use the plain Rust types in ferrum-contract. The host supplies the message loop and owns all Chromium objects, browser state, file I/O and network policy. Window and renderer layout contracts are in ARCHITECTURE.md.

Prioritize a keyboard-usable window, live horizontal and vertical tabs, omnibox, navigation, native new tab, settings and lifecycle indicators. Keep controls accessible and avoid decorative controls. Record actual behavior and limitations in DESIGN.md and hand off tested commits to develop/core.
