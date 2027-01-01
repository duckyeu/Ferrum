# Dependency notices

The Windows package includes CEF's LICENSE.txt and CREDITS.html plus the notices shipped with each Windows Cargo dependency, including build tools and test dependencies. Seven crate archives lack a root license file. Each offers MIT as an option. These files are the upstream LICENSE-MIT texts at the revisions recorded in their published .cargo_vcs_info.json files.

| Local file | Source revisions verified |
| --- | --- |
| asn1-rs-MIT.txt | [asn1-rs-impl](https://github.com/rusticata/asn1-rs/blob/a20e5f7319c896737ad0f2557037817b91ad854f/LICENSE-MIT) |
| accesskit-MIT.txt | [accesskit](https://github.com/AccessKit/accesskit/blob/f3026222559c7f5f46d8f25cb7404de68eb149f0/LICENSE-MIT), [consumer and Windows adapter](https://github.com/AccessKit/accesskit/blob/6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8/LICENSE-MIT) |
| cef-rs-MIT.txt | [cef and cef-dll-sys](https://github.com/tauri-apps/cef-rs/blob/6c4b3df07387a600a2dc77e0a8cf2f4c87cdcb46/LICENSE-MIT), [download-cef](https://github.com/tauri-apps/cef-rs/blob/bacdb41c17f30f4eca4a6f747586fbf7f280ab90/LICENSE-MIT) |

Before updating notices.json, compare the crate license expression and upstream license file at the new source revision. Verify its SHA-256 and preserve the original bytes. Unknown missing licenses stop packaging. Nested, bundled and generated components still require a distribution review.
