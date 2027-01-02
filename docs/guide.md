# Using Ferrum

Ferrum is a development build and has no published releases yet. Until there are some, no copy receives Chromium's security fixes on its own. Do not use it for banking or other sensitive accounts.

## Start

Run `Ferrum.exe` from its folder and keep all files of the folder together. Only one copy can use a profile at a time, so close the old version before you start a new one.

| Command | Opens |
| --- | --- |
| `Ferrum.exe` | The profile `default` |
| `Ferrum.exe --profile work` | A separate profile with its own tabs, cookies and settings |
| `Ferrum.exe --private` | A private window |
| `Ferrum.exe https://example.org` | One address |

## Install and update

Start `Install-Ferrum.exe` in the unpacked folder. Ferrum is then in the Start menu, for your Windows account only and without an administrator. You can delete the unpacked folder. To remove Ferrum, use the list of installed apps in Windows. It asks before it deletes your profiles.

An installed Ferrum looks for new versions a few times a day and downloads them in the background. When one is ready, a button appears in the toolbar. Press it to restart with the same tabs, or just go on: the new version starts the next time you open Ferrum. If a new version does not start, Ferrum goes back to the old one by itself.

The settings under **Updates** show the state and have **Check now** and a switch to turn automatic updates off. GitHub sees your IP address when Ferrum asks. On a metered connection Ferrum waits until you check yourself. A copy that runs from a folder without an installation never updates itself. [More about updates](features/updates.md)

## Bring your bookmarks and history

1. Close the other browser completely. Brave, Chrome and Edge can keep running in the background: look for their icon next to the clock.
2. In Ferrum, open **Menu → Bookmarks → Import…**.
3. Pick the browser, turn on **Bookmarks**, **History** or both, and press **Import**.

Ferrum finds Brave, Chrome, Edge, Vivaldi, Opera, Opera GX, Arc, Chromium, Firefox and Zen. It changes nothing in the other browser, and importing twice adds nothing twice. If your browser is missing, export its bookmarks as an HTML file and choose **From a file…**.

Cookies and extensions cannot be imported, so you have to sign in to websites again.

## Passwords

**Menu → Passwords** keeps sites, user names and passwords, encrypted for your Windows account. Ferrum does not fill them into websites yet: show or copy a password there and paste it yourself. A copied password leaves the clipboard after 30 seconds, a shown one leaves the screen after 20.

Windows Hello asks who you are before a password is saved, changed, deleted, shown, copied or imported. Set it up first in the Windows settings under **Accounts → Sign-in options**. A PIN is enough.

To bring your passwords along:

1. Export them in the other browser. Brave, Chrome, Edge and Firefox offer that in their password settings and write a CSV file. Save it in an ordinary folder, not in a cloud folder.
2. In Ferrum, open **Menu → Passwords → Import…**, confirm the notice and choose the file.
3. **Delete the file**, also from the recycle bin. Anyone who opens it can read all your passwords. Ferrum does not delete it for you.

Keep another copy of passwords you cannot replace, for example in the old browser. They cannot be recovered after a new Windows installation, and Ferrum has no export yet.

## Tabs

- **Position:** tabs are at the top, left or right. Change it in the settings or with Ctrl+Shift+comma, without a restart. A sidebar can be resized at its edge or reduced to icons.
- **Groups:** right-click a tab to start a group or to add the tab to one. Click the name to hide or show its tabs, right-click it to rename, recolour, move or close the group.
- **Search:** Ctrl+Shift+A finds open tabs and recently closed ones.
- **Sleep:** tabs you have not used for a while rest on their own. After 5 minutes a page stops working in the background, after 2 hours it is closed to free memory, sooner if memory runs out. The tab stays and the page loads again when you select it. Pages with typed text, sound or uploads and pinned tabs stay awake. Right-click a tab to put it to sleep now or to keep its site awake, or choose how eager Ferrum is in the settings under "Performance".
- **Also in the menu of a tab:** pin, duplicate, mute and close others.

## Address field

Type an address or a search. Your words go to the search engine only after you press Enter. Suggestions come from your own tabs, bookmarks and history.

Alt+Enter opens the result in a new tab. A word with `!` searches one site directly, before or after the other words: `!w iron`, `iron !yt`.

| | |
| --- | --- |
| Search | `!d` DuckDuckGo, `!g` Google, `!i` Google Images, `!b` Bing, `!brave`, `!sp` Startpage |
| Reference | `!w` Wikipedia, `!wpl` Polish, `!wde` German, `!translate`, `!maps`, `!osm` |
| Code | `!gh` GitHub, `!so` Stack Overflow, `!mdn`, `!rust`, `!crates`, `!npm`, `!pypi` |
| Other | `!yt` YouTube, `!r` Reddit, `!steam`, `!a` Amazon, `!e` eBay, `!imdb`, `!ia` Internet Archive |

The full list is in `crates/core/src/bangs.rs`.

## Downloads

Files go to your Downloads folder and never replace others. The settings can make Ferrum ask for a place each time. Programs, scripts and shortcuts can harm your computer, so Ferrum asks before it keeps one. Ctrl+J opens the list.

## Privacy

The shield in the address field shows how many tracker requests were refused on this page. If a site does not work, turn the protection off for it there. Ferrum is not an ad blocker: its list has about a hundred well-known trackers.

Ctrl+Shift+Del clears history, cookies and cached files. The settings can do the same on every exit. A private window keeps nothing after it is closed, but it does not hide you from websites or your network. [More about privacy](features/privacy.md)

## Keyboard

| Keys | Action |
| --- | --- |
| Ctrl+T, Ctrl+W, Ctrl+Shift+T | New tab, close tab, reopen closed tab |
| Ctrl+Tab, Ctrl+Shift+Tab | Next and previous tab |
| Ctrl+1 to Ctrl+8, Ctrl+9 | Go to a tab, go to the last tab |
| Ctrl+Shift+A | Search tabs |
| Ctrl+Shift+comma | Switch between tabs at the top and at the side |
| Ctrl+L, Alt+D or F6 | Address field |
| Alt+Left, Alt+Right | Back and forward |
| Ctrl+R or F5, Ctrl+Shift+R | Reload, reload without the cache |
| Ctrl+F, F3, Shift+F3 | Find, next match, previous match |
| Ctrl+plus, Ctrl+minus, Ctrl+0 | Zoom |
| Ctrl+D | Bookmark this page |
| Ctrl+H, Ctrl+Shift+O, Ctrl+J | History, bookmarks, downloads |
| Ctrl+Shift+N | Private window |
| Ctrl+Shift+Del | Clear browsing data |
| Ctrl+P | Print |
| F11, F12 | Full screen, developer tools |
| Ctrl+comma, F10 | Settings, menu |

## Your data

Everything is in `%LOCALAPPDATA%\Ferrum\Profiles\<name>`: `state.json` has settings, tabs and bookmarks, `history.log` the history, and `Chromium` the cookies and the cache. To remove a profile, close Ferrum and delete its folder. The program itself is in `%LOCALAPPDATA%\Programs\Ferrum` once it is installed.

## If something goes wrong

- **Ferrum does not start:** another copy may still use the profile. Close it, or try `--profile test`.
- **An update fails:** the settings under "Updates" say why. "Too old to be trusted" often means that the clock of the computer is wrong.
- **Pages flicker or stay black:** turn off hardware acceleration in the settings and restart Ferrum.
- **A login on a site fails:** turn the protection off for this site at the shield.
- **No site opens:** check the secure DNS setting. With a chosen server Ferrum does not fall back to unencrypted lookups.
