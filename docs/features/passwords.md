# Saved passwords

## What the user sees

**Passwords** (in the main menu and in the privacy settings) lists the sites and user names whose passwords are saved. The search finds all words in both. Return or a click on an account opens its menu: show, copy, edit, delete. Ctrl+C copies, F2 edits and Delete deletes the account with the focus. Private windows have no saved passwords, and the page says so.

**Windows asks who is there** before anything is saved, changed, deleted, shown, copied or imported, each time anew. This is Windows Hello, usually with a PIN, a finger or a face. If the user cancels or Windows Hello is not set up, nothing happens and the page says why. There is no other way around it. The list of sites and names is visible without this question.

**Add** takes a site with https, a user name that can be empty, and a password. The field only shows marks. "Generate" fills it with 20 random letters, digits, `-` and `_`. The form stays open until the password is saved, so a cancelled question or a click beside it loses nothing. When an account is edited, an empty password field keeps the saved password.

**Show** draws the password above the list for 20 seconds. It goes away earlier with Escape, with "Hide", and when the window loses the keyboard, another tab or page comes to the front or the window closes. If another program has the keyboard when Windows says yes, the password waits until Ferrum is used again, at most for these 20 seconds. A screen reader hears that the password is visible, but not the password.

**Copy** keeps the password out of the clipboard history, the cloud clipboard and programs that respect the mark for monitors. Ferrum empties the clipboard after 30 seconds and when the window closes, unless something else was copied in the meantime.

**Import…** takes the CSV file that Brave, Chrome, Edge or Firefox write when the user exports passwords there. The user has to confirm that they will delete the file, then picks it. The page reports how many passwords are new, how many accounts were already here and how many lines were skipped. Accounts that are already here never change. If the file has another password for one of them, or two for the same account, the page says so and does not ask to delete the file before they were compared. The form that imports bookmarks and history has a button that leads here.

## How it works

`crates/vault` has the storage: one file, `vault.bin`, in the profile. Windows encrypts the list as a whole and every password on its own for this Windows account (DPAPI). Site, user name and folder of the profile are part of the encryption, so a password cannot be moved to another site by changing the file.

One thread in the browser process owns the vault (`crates/host/src/application/passwords.rs`). Encryption, disk and Windows Hello run there, never on the thread of the pages. The vault is open only while the page is in front. The file dialog has another thread.

The ways of a password:

| From | To | How |
| --- | --- | --- |
| The form | The vault | The command says only "save". The host then borrows the text from the open form and moves it to the thread. |
| The vault | The screen or the clipboard | A value that cannot be copied or printed in code, wiped after use. |
| The random generator | The form | The same. |

So no command, snapshot, settings file, log, error text or address ever has one, and the types in `ferrum-contract` cannot hold one. Site and user name are left out of debug output too. Nothing of this goes to a renderer process. The page is drawn by the shell. Websites can neither open `ferrum://passwords` nor send its commands.

The fields for passwords in the toolkit have no undo history, do not let an input method compose, give nothing to the clipboard and tell UI Automation only marks.

### Tests

| Where | What it shows |
| --- | --- |
| `crates/vault` | Encryption, damage, other profiles, atomic import, and that every operation is refused without a window to ask above. |
| `crates/ferrum-ui/tests/clipboard.rs` | The three marks, and that only the own secret is removed. It runs in a window station of its own, so it never touches the clipboard of the user. |
| `crates/ferrum-ui`, editor, text and runtime | Hidden fields and shown secrets: no undo, no copy, no debug output, no cache, no accessibility text. |
| `crates/ferrum-shell/src/tests/passwords.rs` | Keys, menus, the form, all ways in which a shown password goes away, consent. |
| Case `passwords-keep` | An account from the menu to the disk and back after a restart. No file below the test folder has the password, the site or the name as plain text or UTF-16. |
| Cases `passwords-refused`, `passwords-missing` | A cancelled and a missing Windows Hello show, copy, save and delete nothing, and `vault.bin` stays the same byte for byte. |
| Case `passwords-import` | Consent, a cancelled dialog, the counts, a wrong file, and that the exported file is not changed. |
| Case `passwords-closed` | A website cannot open or read the page, the vault closes with its page, a vault in use, a damaged vault, a private window. Also in release builds. |
| Case `passwords-release` | The release library does not contain the test answers. |

Debug builds take the answer of Windows Hello from `FERRUM_TEST_VERIFIER` (`allow`, `cancel`, anything else means missing), after the same checks of the window. The code is left out of release builds. The browser tests always set it, so they never open Windows Hello.

## Limits

- **Not tested:** a real approval with Windows Hello, Windows 10, and copying inside the running browser. Automatic tests must not ask the user or change the clipboard of the user.
- Passwords are not filled into websites, and Ferrum does not offer to save them.
- Only sites with https. Passwords for the local network without encryption cannot be saved.
- A program that runs as the same Windows user can read the vault or the memory of Ferrum. Windows Hello is a gate inside Ferrum, not a second key.
- A new Windows installation, another account or a moved profile folder cannot decrypt the vault. There is no export and no backup yet.
- Some copies cannot be wiped: the text that DirectWrite and the graphics driver keep while a password is visible, the blocks that Windows holds for the clipboard, the messages and window buffers of typed characters, the value that UI Automation passes when a program writes into the field, and the buffers of the file cache for the CSV file. Ferrum frees them as soon as it can.
- While a password is visible, screenshots, screen sharing and remote control see it.
- If Ferrum crashes within 30 seconds after copying, the password stays on the clipboard.
- A program that watches the clipboard and ignores the marks still sees a copied password.
- Line breaks and tabs in a typed or pasted password are changed or dropped, as in every text field of Ferrum. An import keeps them.
- Files in a folder that is a link or is managed by a cloud drive can be refused. Move the export to an ordinary folder.
- The window waits up to 2 seconds for the vault when it closes while Windows is still asking.

## Proposal: filling and saving without a bridge to pages

Not built. This is how it could work without giving websites a way to talk to the vault.

**Filling** only happens after an action of the user in the interface of Ferrum: an entry "Fill password…" in the menu of a text field, or a key. Never on its own when a page loads, because a hidden form could collect passwords then.

1. The menu of Chromium already tells Ferrum the kind of the field, the address of the frame and the address of the page. The browser process, not the page, decides the origin. Ferrum offers only accounts whose saved origin is exactly the origin of the frame, and only if the frame has the same origin as the page, the connection is secure and the certificate has no error.
2. The native window lists the matching user names. The user picks one, and Windows Hello asks.
3. Before the text is sent, Ferrum checks again that tab, document, frame and focused field are the ones of step 1. If anything has moved, nothing is filled.
4. The text goes in as keyboard input from the browser process (`CefBrowserHost::ImeCommitText`), first the name or the password, whichever field has the focus. That is the same way as typing. No script runs in the page, no object is added to it, and no message exists that a page could send or imitate.

What this gives up: one action fills one field, and a page can read what was typed into it, as always. Both are the price of having no code in the page. The password would be in a renderer process from that moment, but only in the one of its own site.

**Offering to save** has to know that a form with a password was sent. Chromium tells CEF nothing about this. Reading the field would need a script in every page or the debugging protocol, and both would hand the passwords of all sites to new code. So the proposal is smaller: "Save a password for this site…" in the menu of a password field and in the information about the site opens the native form with the site filled in by the browser process. The user types the password or lets Ferrum generate one, saves it, and then fills it with the steps above. That way no password ever travels from a page to Ferrum.

To decide first: whether accounts of `www.` and the bare domain may be offered for each other (the vault says no today), and how long one approval of Windows Hello may count for the same tab.

Tests it needs: a frame of another site, a document that changes between menu and input, a field that moves the focus, a page with a certificate error, http, and a page that listens for every event before the user acts.
