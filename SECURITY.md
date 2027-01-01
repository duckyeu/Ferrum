# Security and release policy

**Local engineering builds only.** There is no signed update channel, security service commitment or authorization to distribute a binary. Use an isolated test profile and synthetic data. Report security issues privately to the maintainers. Exclude browsing data, passwords, crash dumps, cookies, raw traces, exports and real profile files.

## Trust boundaries

| Boundary | What is at risk | Required behavior |
| --- | --- | --- |
| Web content → browser | Native commands, permissions, profile data | Treat renderers, URLs, titles, file names and any renderer messages as untrusted. Resolve the current tab and generation on the UI thread. Only trusted application actions enter native pages. No privileged JS bindings. |
| Chromium → OS | Isolation, files, processes | Use the matched CEF bootstrap, sandbox metadata and C API. Require an effective renderer sandbox. Enforce site isolation. No user-defined Chromium switches, remote debugging server, certificate exception, disabled web security or shared-renderer termination. |
| Browser → network | Queries, DNS, authentication, cookies | Submit search terms only on an explicit search. No Ferrum telemetry or unsolicited upload of profiles. Page requests, explicit searches, selected DNS services and Chromium's own network behavior still need consideration. No claim of zero network traffic. |
| Downloads → disk | Execution, path confusion, overwrite | Use a browser-owned temporary name, normalized names, collision handling, zone marking, warnings and explicit user actions. No automatic execution. A name check alone cannot certify a file as safe. |
| Local profile → application | Session replay, data loss, credentials | Validate on load, use bounded data structures and single-writer atomic replacement. Preserve unreadable data for recovery. Never convert a form submission to a GET during automatic restoration. No raw application credentials in state.json or history.log. |
| Migration → current profile | Disclosure or corruption of another browser | Require a local user action and selected categories. Read named files without opening the source through SQLite. Reject active writers and pending journals. No import from other applications' secret stores. |
| Build inputs → executable | Replaced components or outdated dependencies | Lock packages, verify archive and extracted SDK, check ABI at startup, include notices, audit the dependency graph and validate the staged files. Local SHA-256 files do not establish publisher identity. |

The browser process and native shell are trusted. A compromised Windows account, local administrator, compromised OS, compromised build toolchain, arbitrary code inside the browser process or malicious accessibility software are outside this model. Data deletion does not promise forensic erasure. A workspace is an organizational unit, never an isolation boundary. The [Chromium sandbox design](https://chromium.googlesource.com/chromium/src/+/main/docs/design/sandbox.md) and [CEF Windows bootstrap requirements](https://github.com/chromiumembedded/cef/blob/master/docs/sandbox_setup.md) inform the integration.

## Local data and recovery

A named profile lives under `%LOCALAPPDATA%\Ferrum\Profiles\<name>`. Bookmarks, preferences, session URLs, history and related titles are ordinary local data. Web addresses can contain sensitive tokens. The browser does not guarantee their secrecy from the Windows account. Chromium uses a separate storage directory per profile. Private sessions use an off-the-record Chromium context and a fresh temporary installation directory. A crash, user-saved download, network service, OS log, clipboard or page file can leave traces. Never test on someone else's personal profile.

Only a verified, repeatable navigation can be materialized from a saved tab. Renderer heaps, full forms, script state and scroll offsets are not guaranteed recoverable. Preserve the original files after a failed read. A backup strategy must account for both Chromium and Ferrum files, vault key recovery and schema compatibility. Never copy a live profile for testing.

## Windows vault

The [vault and import boundary](docs/vault-import-handoff.md) describes the trusted host API. The new library is a separate component pending shell integration. No website can invoke it. A native worker must obtain a profile capability and a live owner window. The application stores each password under current-user [DPAPI](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata) with separate context for the profile, record, HTTPS origin and username. The account index containing protected blobs is separately sealed before atomic replacement. The bound path is public context, not a second key.

Every public mutation, CSV import and reveal requires a fresh [Windows consent verification for the owner window](https://learn.microsoft.com/en-us/windows/win32/api/userconsentverifierinterop/nf-userconsentverifierinterop-iuserconsentverifierinterop-requestverificationforwindowasync). The OS can use a PIN or another configured verifier. The documented desktop interop minimum is Windows build 22000. Unsupported systems, failures and cancellations must leave secrets protected. This is an application gate. DPAPI alone does not stop another program running as that same Windows user. No plaintext fallback, master-password recovery, automatic page fill or plaintext export is enabled.

A lost Windows identity, lost DPAPI keys, relocation to another directory or damaged data may prevent recovery. Preserve the original sealed file and Windows profile. Do not initialize a new empty database over unreadable data. The owner must manage the original plaintext export. Ferrum's importer does not delete it. Application buffers are zeroed where controlled. Copies made by the OS, UI framework, paging, diagnostics or another program remain possible. Avoid passing secrets to any reusable text or accessibility model.

## Chromium and dependency updates

Before a release, assign a maintainer and backup who check [Chrome security releases](https://chromereleases.googleblog.com/), the [CEF build index](https://cef-builds.spotifycdn.com/index.html), [cef-rs](https://github.com/tauri-apps/cef-rs) and [RustSec](https://rustsec.org/) daily. No such service is currently operating.

1. Triage a new security release immediately. Record affected targets and affected Chromium range. Suspend distribution of vulnerable builds. Escalate critical or exploited issues on discovery, including when a compatible CEF build is pending.
2. Review upstream sources and provenance. Update the SDK, bindings, ABI constants, sandbox compatibility, extracted tree hash, locked dependencies and licenses together. Recreate the verified cache in an empty directory. Do not inherit exceptions from a previous audit.
3. On clean Windows 10 and 11 x64 machines run formatting, lint, locked unit and integration checks, debug and optimized native suites, malicious-input fixtures, release-package verification and regression workloads. Check signed-component loading, restricted tokens, site separation, certificate failure and profile preservation. Perform a separate review of privileged changes.
4. Before distribution implement and test a signed update manifest with authenticated channel, platform, version, expiry, package integrity and rollback prevention. Follow [CEF signing requirements](https://github.com/chromiumembedded/cef/blob/master/docs/code_signing.md). Keep signing keys outside the repository. Validate interrupted installation, a safe recovery path and explicit downgrade protections. Avoid a privileged resident service.
5. Publish only after independent verification and explicit authorization. Retire affected packages, document the fixed versions and keep a tested incident response path. If security maintenance lapses, stop distributing binaries.

The test harness validates concrete properties of a build. It is not a security certification or proof of coverage across drivers, operating systems, external certificate stores or future Chromium releases.
