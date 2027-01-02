# History, bookmarks, search and tab groups

## What the user sees

**History** (Ctrl+H) lists visits by day with their time. The search finds all words in titles and addresses. One entry or a whole day can be removed.

**Bookmarks** (Ctrl+Shift+O) have a title, an address and an optional folder. Folders are one level deep. "Export…" writes the HTML bookmark file that other browsers read.

**Import** (the button on the bookmarks page) lists the profiles of Brave, Chrome, Edge, Vivaldi, Opera, Opera GX, Arc, Chromium, Firefox and Zen on this computer. The user picks one and chooses bookmarks, history or both. Nothing is chosen at first, and no list or history is read before "Import" is pressed. "From a file…" takes an HTML bookmark file. Passwords come from a file that the user exports, see [passwords.md](passwords.md). Cookies and extensions are not imported.

**Address field.** `!w iron` or `iron !w` searches one site directly. The small list of these words is in `crates/core/src/bangs.rs`. They are resolved on this computer, so no search engine learns which one was used. A word that is not in the list stays part of an ordinary search. "Your own search engine" in the settings takes any address with `%s` in the place of the words.

**Tab search** (Ctrl+Shift+A) finds open tabs and up to 25 tabs that were closed in this window. Switching the tab layout moved to Ctrl+Shift+comma.

**New tabs** open next to the tab they come from. Links opened in the background keep their order.

**A new tab page** shows the user's own shortcuts, then the sites with the most visits, then bookmarks while there is room. A visit counts half as much after 14 days. The context menu of a site keeps, edits or removes a shortcut.

**Tab groups** have a name, a colour and can hide their tabs. The menu of a tab creates a group, adds the tab to one or removes it. A click on the name hides or shows the tabs. Its menu renames, recolours, moves, ungroups and closes the group. Groups look and work the same in the strip, the sidebar and the narrow sidebar.

- A tab dropped between two members joins the group. A member dropped beyond the edge leaves it.
- A tab opened from a member belongs to the group. Pinned tabs never do.
- The selected tab is never hidden. Hiding a group selects the nearest tab outside. Ctrl+Tab and Ctrl+1 to 9 skip hidden tabs.

## How it works

`history.log` in the profile has one line per visit. A visit appends a line and never rewrites the file. Removing something writes it anew, so removed pages do not stay on the disk. Visits of the same page on the same day share an entry with a counter. The history is read on a thread while Chromium starts.

Older profiles kept the history in `state.json`. Its entries are taken over and shown as visits without a date. Lines that cannot be read are skipped. Before Ferrum rewrites a file with such lines, it keeps a copy named `history.damaged-1.log`. Clearing the history deletes these copies too.

Import (`crates/migration`) opens the files of the other browser for reading only and never changes them. It reads a database into memory and lets SQLite work on that copy. While the other browser runs it may still be writing, so its history is refused with the request to close it. From Chromium browsers and Firefox come the last visit of each page and its number of visits, not every single visit. Entries that are already here stay as they are, and importing twice adds nothing. If the user clears the history meanwhile, the import of history is dropped. Case `library-migrate`.

The bookmark file is untrusted. The parser takes only `http` and `https` addresses and reads at most 64 MiB, 5,000 bookmarks and 32 nested folders. It renders and requests nothing.

Bookmarks, shortcuts, groups, tabs and settings are in `state.json`, which is replaced as a whole. Private windows save none of this.

### Measured

Release build on the development machine with 20,000 entries (`cargo test --release -p ferrum-core -- --ignored --nocapture`):

| | |
| --- | ---: |
| Reading the history | 25.8 ms on its own thread |
| Recording a visit | 0.26 ms |
| Appending it to the file, flushed to the disk | 3.0 ms |
| Writing the whole file | 36.0 ms |
| Size of the file | 2.7 MB |
| Memory | 3.8 MB |
| A letter typed into the address field | 2.4 to 4.8 ms |

## Limits

- The history keeps 20,000 entries. The oldest ones go first. There are at most 5,000 bookmarks, 12 shortcuts and 100 groups.
- Deeper folders of an imported file become one folder.
- Closed tabs are forgotten when the window closes.
- Chromium's own history is off, because removed pages would survive there. So visited links have no colour of their own on any website.
- A group is moved with its menu. Its name cannot be dragged, and there is no keyboard shortcut for groups. Arrow keys reach the name between the tabs, Return hides or shows them and the menu key opens the menu. If a group is the last thing in the strip, a tab leaves it with the menu of the tab.
- A name in the narrow sidebar shows only the number of its tabs, the name itself is in the hint and for screen readers.
- The search words `!…` are a small list written by hand, not the thousands that DuckDuckGo knows.
