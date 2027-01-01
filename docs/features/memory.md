# Memory and speed

Pages in the background rest on their own. Nothing here changes the sandbox, the isolation of sites or the number of processes that sites get.

## What the user sees

**Sleeping tabs** in the settings under "Performance":

| Setting | Freezes an unused page after | Closes it after | Closes it earlier, when memory or the limit of live pages runs out |
| --- | ---: | ---: | --- |
| Off | never | never | never |
| Careful | 10 min | never | after 15 min in the background |
| Balanced (default) | 5 min | 2 h | after 10 min |
| Strong | 1 min | 15 min | after 2 min |

A frozen page keeps its memory but runs nothing, and continues at once when it is selected. A closed page frees its memory. Its tab stays, and the page loads again and scrolls to where it was when it is selected. Nothing asks a question, and a page that objects to being closed stays.

The limit of live background pages depends on the installed memory: about one for every 1.5 GiB, between 3 and 32. Careful allows twice as many, Strong a third.

**The menu of a tab** puts it to sleep at once or keeps a site awake for good ("Never put this site to sleep").

**The performance page** shows every tab with its state or the reason why it stays awake, its private memory and a button for sleep. A tab without a process of its own gets an equal part of the shared one, marked as estimated. **Free memory** collects garbage in the background, asks Chromium to drop caches, closes the pages that may rest without waiting for their time, and then says what it measured before and after. The sidebar shows the total.

## What keeps a page awake

| Reason | How Ferrum knows |
| --- | --- |
| Pinned, or on the user's list | The tab itself |
| Loading, or the answer to a form that cannot be requested again | Chromium's navigation callbacks |
| Sound | Chromium reports the start. Only Windows is believed about the end: its audio sessions show that Ferrum plays nothing |
| Camera, microphone, screen | Chromium's media callback |
| Uploads and other requests that send something | Chromium's request handler, until an answer with a length arrives or the request ends |
| Downloads that the page started | The list of downloads |
| Developer tools | Chromium |
| Typed text | Keys in a field, editing in the page menu, and a question to the page that compares every form field with its original value |
| A new title in the background, as mail and chat use | The tab. It lasts until the tab is selected |
| The page's own objection | `beforeunload`, which is run before every close |

Typed text, the answer to a form and an objection prevent only closing, because freezing loses nothing. Every other reason prevents both. A page that gives no answer stays for ten minutes before it is asked again.

## How it works

`crates/resources/src/policy.rs` decides from plain values and is tested without a browser. `crates/host/src/application/rest.rs` collects the reasons, sets one timer for the next deadline and carries out the steps. Windows reports low memory through its notification object, so nothing polls. Questions to a page go through Chromium's DevTools agent inside the process (`crates/host/src/page.rs`). There is no debugging port.

Chromium only notices that a page is hidden when its own window is hidden while the windows around it are still visible. Ferrum hides them in this order. Before, background pages counted as visible and ran at full speed.

The window is created and painted before Chromium starts.

Chromium's built-in extensions for Google services are off (`disable-component-extensions-with-background-pages`). They kept a process that nothing in Ferrum uses.

These were measured and not adopted: no spare renderer (saves about 23 MiB, but a new page opens more slowly), a smaller young generation of the script heap (no gain), and optimizing scripts for size (about 15 MiB at ten pages, but scripts take 15 % longer).

## Measurements

Release builds on one Windows 11 computer, one after the other, both at idle priority. Idle priority can stretch times, so only the comparison counts, not the absolute values. "Before" is the browser before this work, and "after" also contains privacy, groups and downloads, which were added in between. Each value is the median, with the range in brackets.

| | Before | After |
| --- | ---: | ---: |
| Private memory, no page (n=3) | 141.3 MiB (139.8–143.2) | 117.9 MiB (117.8–118.9) |
| One page | 241.6 MiB (240.6–245.1) | 218.5 MiB (217.6–224.5) |
| Five pages of five sites | 477.4 MiB (473.6–484.2) | 447.0 MiB (446.2–457.1) |
| Ten pages of ten sites | 762.3 MiB (757.4–773.4) | 725.7 MiB (721.2–726.9) |
| Processes at none, one, five and ten pages | 5, 7, 11, 16 | 4, 6, 10, 15 |
| Start until the window is visible, used profile (n=7) | 189.5 ms (174.9–216.5) | 64.9 ms (57.5–84.6) |
| Start until the window answers, used profile | 271.9 ms (259.2–313.5) | 279.5 ms (249.1–295.9) |
| Start until the first page is loaded, used profile | 308.5 ms (297.7–346.1) | 312.6 ms (276.7–327.6) |
| Start until the first page is loaded, new profile | 435.7 ms (404.1–550.8) | 471.4 ms (400.6–809.9) |
| Opening a page in a new tab (n=11) | 24.8 ms (20.8–42.4) | 25.2 ms (21.5–39.9) |
| Changing the tab until the page is visible (n=24) | 1.7 ms (1.4–2.9) | 4.4 ms (1.5–6.0) |
| Changing the tab until the page drew two frames | never stopped drawing | 9.0 ms (6.0–14.4) |
| Script with much calculation (n=9) | 777 ms (756–866) | 776 ms (733–864) |
| Timers of 10 ms that ran in 3 s in the background | not limited | 5 of 300 |

No page rests during the rows about memory. A sleeping page saves its renderer: about 47 MiB for a page of the test, and 83 MiB for one that holds a buffer of 64 MiB (`lifecycle-sleep`). "Free memory" with that page and one protected page went from 298 to 182 MB (`lifecycle-free`).

Memory is the sum of the private bytes of all processes of the browser, read from Windows 1.5 s after the last page became quiet, as the median of three samples. The pages come from loopback servers and build 60,000 objects and 1,500 rows of text, so real pages need more. Starts follow a first one that is not counted, which means that the files are in the cache of Windows.

With a trace that is not part of the code, the first frame was handed to Windows 29 ms after the program began (23.6–47.3, n=15), and Chromium was ready after 154 ms. The window had to wait for that before.

Repeat them with `cargo run -p browser-tests -- --measure --release`.

## Evidence

`lifecycle-hidden` (no frames, timers once per second), `lifecycle-freeze`, `lifecycle-rest` (closed without a question, loaded again at the same scroll position, the list of sites), `lifecycle-protect` (typed text, sound, an objection, an upload, and that the page rests once the upload ended), `asks-awake` (a camera in use, an open question, a message, muted sound), `lifecycle-free` (also in release) and `lifecycle-sleep`. Three of them use short deadlines from the environment variable `FERRUM_TEST_REST`, which only debug builds contain.

## Limits

- No case covers camera and microphone, because Ferrum blocks them for now, or the low memory signal of Windows.
- Uploads through a service worker, WebSocket or WebRTC connection are not seen. Calls usually have sound, which is.
- A page that downloads something with a script, without a download in the list, looks unused.
- Text in an editor that a page draws itself counts only if Chromium reports the keyboard in an editable field. Text dropped with the mouse into such an editor is not noticed.
- Closing a page loses what its scripts kept in memory, such as an opened panel. Only the address and the scroll position come back.
- A minimized window still counts as visible for its selected page.
- While Chromium starts, the window is painted but does not react for about a tenth of a second.
- The list of sites that stay awake is part of the settings. Clearing the history does not clear it.
