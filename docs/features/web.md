# What pages can do

Downloads, the menu of a page, full screen, developer tools, permissions, messages and sound.

## What the user sees

**Downloads** go to the Downloads folder of Windows and never replace a file. The list (Ctrl+J) shows progress and can pause, resume, cancel, retry, open a file, show it in its folder and remove the entry. A button in the toolbar appears while something runs. Programs, scripts, shortcuts and similar files are only kept after a confirmation. Ferrum never opens a file by itself. Closing the window with running downloads asks first. "Ask where to save" in the settings shows the file dialog of Windows for each download.

**The menu of a page** (right click, or the menu key) lists only what applies to the place: links, pictures, selected text, fields, back, forward, reload, find, print and "Inspect".

**Full screen.** A video fills the monitor and the bars disappear. A short hint names the site. Esc always leaves, and the page cannot catch that key. F11 does the same for the whole window with any page. Another tab never appears without its bars because a page filled the screen.

**Developer tools** (F12, Ctrl+Shift+I or "Inspect") have a window of their own. Ferrum opens no debugging port.

**Permissions.** Ferrum asks in a panel below the address. It names the site and what it wants: camera, microphone, location, notifications, clipboard, several downloads, devices in the network, programs on this computer, MIDI devices, fonts, all screens, or knowing when the user is away.

- *Allow this time* ends when no tab shows the site any more.
- *Always allow* and *Block* are kept for this site in this profile.
- Closing the panel allows nothing and remembers nothing.
- The choices only count after half a second, so a click meant for the page cannot hit them.
- Private windows do not offer "Always allow" and forget everything.
- Seeing the screen is asked every time. Agreeing shares the whole screen.

**About this site.** The sign before the address shows the connection, a camera, microphone or screen in use, and every decision for this site. A click on a decision makes the site ask again. Clearing the data of a site, or cookies and site data of all sites, also clears the decisions and the sign-ins that a server asked for.

**Messages** of a page name their site and wait in the tab. Everything else in the browser still works: other tabs, the address, closing. From the second message on, "No more messages" ends them until the page is loaded again. The question about unsaved changes looks the same, and staying is its default. It comes to the front if its tab is hidden. If a script never stops with its messages, the next address opens in a new browser for the same tab.

**Sign-in** to a server names it and warns if the connection is not encrypted. The password is never shown, copied, logged or stored by Ferrum.

**Sound.** A tab that plays something has a speaker. A click on it mutes the tab. The menu of a tab mutes too and copies the address.

## How it works

| | |
| --- | --- |
| Downloads | `crates/host/src/downloads.rs`, names and kinds of files in `crates/core/src/files.rs` |
| Menu of a page | `crates/host/src/context.rs`. The page only says what is at the place, the host decides what happens |
| Developer tools | `crates/host/src/tools.rs` |
| Questions of a page | `crates/host/src/asks.rs`, rules in `crates/core/src/asks.rs` |
| Decisions for sites | `crates/host/src/permissions.rs` |
| Sound | `crates/host/src/sound.rs` and `crates/resources/src/audio.rs` |
| Panel and sign | `crates/ferrum-shell/src/question.rs` and `siteinfo.rs` |

**Mark of the web.** Chromium writes `Zone.Identifier` to each file, so Windows knows that it came from the internet. Ferrum checks this, adds a missing mark and removes the address from the marks of private windows.

**Who may ask.** Only the page in the address field, and only if the connection is encrypted or the site is on this computer. Everything else is refused without a question, also kinds of requests that Ferrum does not know. A page of another site inside the visible one gets no camera, microphone or screen, even if the visible page permits it.

**One list.** The decisions are Chromium's own content settings in the profile, so Chromium and Ferrum cannot disagree. Chromium has no "this time" here. Ferrum takes such a permission back itself and notes it in `once.txt` beside the Chromium profile before it takes effect. If the browser ends badly, the next start takes it back.

**Sign-in** is handed to Ferrum by the fixed switch `disable-chrome-login-prompt`. Without it Chromium handles the sign-in itself and the page only fails. It is only possible for the site of the tab or a proxy. A way to another site that ends without a page, such as a download, changes nothing about that. A picture or frame from another server cannot ask for a password. Chromium keeps the names and passwords in memory. Clearing cookies and site data, also of one site, forgets them for all sites, because CEF cannot pick one.

**Unsaved changes.** Chromium closes a page at once if it is told to while it asks about leaving because of a reload or another address. So Ferrum holds the closing back until that question is answered: Stay cancels both, Leave closes the page without a second question. If the tab is not in front, Ferrum selects it. Case `asks-leave`.

**Sound.** Chromium offers Ferrum the sound of a page when it starts. Ferrum declines, so playback stays with Chromium, and only learns that there is sound. Chromium does not say when it ends. So while a tab has the sign, a thread asks Windows every two seconds if Ferrum still plays anything.

**Rest.** `Tabs::reasons` is the one place that keeps a page awake. It counts `question`, `capturing`, `audible` and `transfers` of the tab, so a page that films, plays, asks or loads a file neither freezes nor goes away on its own. Windows cannot hear a muted tab, so a muted page that played something counts as playing until it is unmuted or left. `asks-awake` proves this with a camera and microphone that Chromium makes up. Only debug builds contain that switch.

## Limits

- Clearing does not cut open connections, as that would break running downloads. A server that ties a sign-in to the connection itself (NTLM) may know the user until that connection ends. This is not tested.
- If several tabs played something, each keeps its speaker until all of them are silent. Windows only knows the sound of the whole browser.
- The list of downloads is kept in memory and ends with the window. A download that answered a form cannot be retried.
- A permission that is taken back does not stop a camera that is already running. Reloading the page does.
- Chromium keeps notifications by the asking site alone. A site that may show them can also do so while it is inside a page of another site. It cannot ask from there, and the page around it gains nothing. Ferrum refuses camera, microphone and screen there itself. That a decision does not count there was tested for all screens, not for each of the others.
- "Location" and similar permissions follow Chromium: if the visible page hands its location permission to a page inside it, the question names the visible page.
- Chromium stops asking for a while after the same question was closed several times.
- A script that holds its page without any message, or that holds it while a form is sent, is not interrupted. Closing the tab works.
- Chrome's choice of one window or tab to share does not exist, only the whole screen.
- Not tested: a real camera and microphone (only made-up ones), sharing the screen, a notification that appears, several monitors, an HTTP proxy with a password, and opening a downloaded file or its folder. Automatic tests must not do these things on the computer of the user.
