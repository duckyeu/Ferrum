# Vault and browser import boundary

Both libraries are connected now: [library.md](features/library.md) and [passwords.md](features/passwords.md) describe the result. Since then `vault.update` takes an optional secret and keeps the saved password without one. `vault.copy` is `vault.reveal` with a question of its own.

The integration base is develop/interface at 9b7ccdf. Codex implements the two Rust libraries in develop/core. The shell and host integration are separate. No password, secret-bearing command, CSV path, profile path, browser database, native handle or authorization token belongs in ferrum-contract. Neither library registers a URL, script bridge, service or network endpoint.

## Saved passwords

The browser process obtains `ferrum_vault::Home::from_profile(&profile)` before passing the persistent Profile to its writer. Keep Home inside the host and move it to a dedicated worker when the user requests the manager. No Home for a private window, a renderer or a probe. `home.open()` gives a single-writer Vault. Drop it before releasing the profile. Disk, cryptography and verification calls can block. Do not run these on Chromium's UI thread.

- `vault.entries()` yields account metadata by reference. An account has `id: u64`, canonical HTTPS `origin` and `username`. The native list can filter those fields. Preserve exact origins and usernames. Never log metadata.
- `Secret::new(String)` takes ownership of a password. `Secret::generate(length)` uses the Windows system RNG. Use `secret.expose()` only in the trusted native dialog and clear the control on blur or close. Never copy into a general model, clipboard, log, URL or JavaScript.
- `vault.add(owner, url, username, secret)`, `vault.update(owner, id, url, username, secret)`, `vault.remove(owner, id)`, `vault.import_csv(owner, path)` and `vault.reveal(owner, id, show)` require fresh Windows user verification. The owner is the host's live top-level HWND as isize. A canceled or unsupported verifier blocks the operation. The reveal callback receives a borrowed password for immediate local display, never a renderer reply.
- CSV import follows a native file picker and explicit consent. Show counts from ImportReport. Warn that the export remains on the user's disk and may contain clear text. No foreign browser password store, decryption, plaintext export or automatic page injection.
- Error variants carry no file paths, personal data or raw operating system messages. Never fall back to saving a secret in the normal profile. This is a local DPAPI store. Windows verification is an application gate. It cannot protect against code already running as the same Windows account.

## Bookmarks and history

Call `ferrum_migration::detect()` on a worker when opening the import screen. Keep the opaque Source objects on the worker, using per-dialog indices, display names and available categories for the UI. Do not copy or open browser databases during discovery. Require the user to select a source and categories, close the source browser and press Import. Start with both categories unchecked. Never initiate import from page content or a URL.

`source.read(Selection { bookmarks, history }, progress)` reads selected files only, returning per-category outcomes. Progress is a Category at the start of each operation. Private windows do not import. `import.merge(existing_bookmarks, existing_history)` produces new lists and per-category reports. Merge against current state immediately before commit. Use the existing profile writer and require its completion before reporting durable success. Do not write a second profile while the live writer owns it. Skip duplicates and preserve existing entries and limits. Defer concurrent clear operations or discard a stale result. Never restore an entry that the user cleared while a worker ran.

Supported data roles are Chromium-family bookmark JSON, Chromium History and Firefox places.sqlite bookmarks and history. Chromium history stores the latest visit and count per URL. These are aggregate imports. Passwords are a separate operation using only an explicit user export. Other categories are unavailable until they have independent consent and validation.

## Integration checklist

The host owns the association with an active profile, the current user action, worker cancellation and the native dialog lifetime. Avoid retaining clear text in UI Automation, crash reports, screenshots, settings, the browser test tree or clipboard history. No user-derived tests. Use throwaway accounts and synthetic exports. Real Windows Hello approval, Windows 10 fallback behavior and end-to-end UI flows need separate testing before exposure.
