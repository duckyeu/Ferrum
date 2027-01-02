# State of the work

What is done is merged and covered by tests ([docs/testing.md](docs/testing.md)). Everything else is open.

| Area | Done | Open |
| --- | --- | --- |
| Engine | Sandboxed CEF, verified SDK, crash and failure pages, developer tools | Extensions are not supported |
| Interface | Top and side tabs, groups, themes, accents, density, motion, accessibility tree | Workspaces, split view, Mica, first launch |
| Library | History, bookmarks with folders, import from other browsers, HTML files, tab search, new tab sites | |
| Web | Downloads, page menu, full screen, find, zoom, print | Permission requests, site information, dialogs of pages, audio state |
| Privacy | Trackers, third-party cookies, Global Privacy Control, HTTPS first, secure DNS, clearing data | Filter lists with updates |
| Memory | Background tabs rest on their own, memory of each tab, lazy session restore | Uploads in service workers and WebSockets are not seen |
| Passwords | The encrypted store exists as a library (`crates/vault`) and is not connected | Its interface, a test of a real Windows Hello prompt |
| Release | Local package with licence check, installation for one user, signed automatic updates, tools for a release | Chromium 160 (this is 158), a release key, Windows signatures, Windows 10 tests, security review, the first release |

Who works on what is agreed between the threads and not recorded here. [AGENTS.md](AGENTS.md) has the rules.
