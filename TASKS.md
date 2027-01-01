# State of the work

What is done is merged and covered by tests ([docs/testing.md](docs/testing.md)). Everything else is open.

| Area | Done | Open |
| --- | --- | --- |
| Engine | Sandboxed CEF, verified SDK, crash and failure pages, developer tools | Extensions are not supported |
| Interface | Top and side tabs, groups, themes, accents, density, motion, accessibility tree | Workspaces, split view, Mica, first launch |
| Library | History, bookmarks with folders, HTML import and export, tab search, new tab sites | Import from the profiles of other browsers, after the user agrees |
| Web | Downloads, page menu, full screen, find, zoom, print | Permission requests, site information, dialogs of pages, audio state |
| Privacy | Trackers, third-party cookies, Global Privacy Control, HTTPS first, secure DNS, clearing data | Filter lists with updates |
| Memory | Sleep on request with measured savings, lazy session restore | Automatic rest of background tabs, cost of each tab |
| Passwords | Nothing. Ferrum stores none | Encrypted store with Windows Hello, CSV import |
| Release | Local package with licence check | Notices for two crates, signing, installer, secure updates, Windows 10 tests, security review |

Who works on what is agreed between the threads and not recorded here. [AGENTS.md](AGENTS.md) has the rules.
