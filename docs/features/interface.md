# Interface

## What the user sees

The page sits as a rounded card in a darker frame. Tabs are at the top or beside the page on the left or right, and the choice applies at once. Beside the page they can be shown with titles or as icons only.

- **Tabs** share the width, can be pinned, dragged, muted and put to sleep. A sleeping tab is dimmed and has a moon. When there are too many, the list scrolls and the selected tab stays visible.
- **Address field** shows the host clearly and the complete address once it is used. It searches, opens addresses and switches to open tabs. Return opens, Alt+Return opens in a new tab.
- **Sidebar** ends with the number of tabs, the private memory of all Ferrum processes when it was measured, and buttons for History, Bookmarks, Downloads, Performance and Settings. Drag its edge to resize it, double-click the edge to reset it, drag it narrow for icons only.
- **New tab** shows the date, one address field and sites from the history. A private window shows what private means instead.
- **Tab groups** have a coloured name and a line along their tabs, above the page and beside it. A click hides or shows the tabs.
- **Tab search, forms and menus** open above the page with the same surface, shadow and motion. Escape closes them and the keyboard returns to where it was.
- **Settings** are grouped. Wide windows list the sections at the side, and the search field finds settings by name or related words.

## Settings

| Setting | Values |
| --- | --- |
| Theme | System, Light, Dark |
| Accent | Five colours, or any hue with the slider (drag, click or arrow keys) |
| Density | Comfortable, Compact |
| Motion | Follow Windows, Reduced |
| Tab position | Top, Left, Right. Ctrl+Shift+comma switches between top and side |
| Icons only | On or off, for tabs beside the page |

## How it works

`ferrum-shell` describes the whole interface for each frame, `ferrum-ui` compares it with the last one and paints only the rectangle that changed. Direct2D paints on the CPU, DirectComposition puts layers together, and menus fade there without being painted again. The shell receives a snapshot of the browser and answers with commands; it never touches Chromium.

`theme.rs` has colours, sizes and type, `app.rs` the frame, `tabs.rs` both tab lists, `sidebar.rs` the foot of the sidebar, `overlay.rs` everything above a page. DESIGN.md explains the choices and lists measured costs.

To review the look without opening a window, set `FERRUM_GALLERY` to a folder and run `cargo test -p ferrum-shell gallery`. Without the variable the test does nothing. `FERRUM_GALLERY_ONLY` limits it to names that contain a word.

## Limits

- Private windows are always dark.
- A Windows contrast theme overrides theme and accent.
- The memory in the sidebar is missing until the first measurement and in the icons-only sidebar.
- The smallest window is 640 by 430. The sidebar becomes narrower in small windows than its saved width, and shows icons only in windows below about 710 pixels. Beside the sidebar of such a window the address field leaves out the star, the number of blocked requests and the words “Not secure”, so the host stays readable. Ctrl+D, the menu of the shield and the warning sign remain.
- Web pages are not animated when tabs change.
