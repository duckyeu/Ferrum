# Privacy

Everything here is in the settings under "Privacy". Ferrum sends no history, searches or statistics anywhere.

## What the user sees

**The shield** in the address field shows how many requests to trackers the page was refused. Its menu turns the protection off for this site and clears the cookies and data of this site. The choice is kept until it is turned on again.

**Block trackers** refuses requests to 104 hosts that exist to follow people across sites. **It is not an ad blocker.** The list in `crates/core/src/trackers.rs` was written by hand for Ferrum from public knowledge and is not taken from any filter list. Most advertising and every unknown tracker passes.

**Block third-party cookies** keeps embedded parts of other sites from using cookies. A site without protection is an exception.

**Encrypted connections first** tries HTTPS for typed addresses without a scheme and for typed `http://`. If that fails, the error page offers "Open without encryption". The consent counts for this host until Ferrum closes. This computer, private networks, names without a dot and unusual ports are never changed.

**Ask sites not to sell data** sends the Global Privacy Control header and sets `navigator.globalPrivacyControl`. Sites decide if they respect it. Changing it needs a restart.

**Secure DNS** is off, automatic (Chromium encrypts lookups if the DNS server of the network can), Cloudflare, Quad9 or an own server. With a chosen server no site opens if the server cannot be reached. There is no silent fallback.

**Clear browsing data** (Ctrl+Shift+Del) removes the history, cookies and site data, and cached files. The message appears when Chromium has confirmed the end and names what was removed. The same three parts can be cleared on every exit.

## How it works

| | |
| --- | --- |
| Third-party cookies | Chromium's `profile.cookie_controls_mode`, exceptions in `profile.content_settings.exceptions.cookies` |
| Secure DNS | Chromium's `dns_over_https.mode` and `dns_over_https.templates` |
| Global Privacy Control | Feature flags of Chromium, since the pinned version has no preference that works for it |
| Trackers | `crates/host/src/shield.rs`, asked by Chromium on its IO thread for every request of a page |
| HTTPS first | `crates/core/src/privacy.rs`, before the address reaches Chromium |
| Clearing | `crates/host/src/erase.rs` |

A lookup in the tracker list divides the sorted list in halves for every suffix of the host. It took 203 ns per request on average for four different hosts, measured in the release build on the development machine with `cargo test --release -p ferrum-core --lib trackers -- --ignored --nocapture`. Passing the request from Chromium to Ferrum costs extra and was not measured.

Chromium can clear site data only for a named site. Ferrum names the open tabs and the sites of the history, up to 1,000. What unknown sites stored, for example embedded ones, is deleted from the disk when Ferrum closes, and the message says so. If Ferrum is ended by force, this happens at the next start.

The cases `privacy-*`, `library-clear` and `library-exit` of the browser tests prove the header and the property, cookies of a framed site with and without the exception, refused requests and their number, the offer without encryption, an encrypted connection to an own DNS server, and that no cleared value is left in any file of the profile.

## Limits

- Links and redirects to `http://` are not upgraded, only what the user types.
- The tracker list does not see connections of service workers that have no page, WebSockets, or trackers that hide behind a name of the visited site.
- An open page can write new data right after clearing.
- Clearing the history does not clear the list of sites without protection or the shortcuts of the new tab page.
- Blocking third-party cookies can break embedded logins. The shield turns it off for such a site.
- "Automatic" secure DNS falls back to unencrypted lookups without a notice. Only a chosen server prevents that.
- Exceptions count for the site with and without `www.`, not for its other subdomains.
