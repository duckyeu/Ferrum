//! Closing pages for good or for a while, without losing what cannot be repeated.
use crate::browser::{Browser, Mouse, PLAIN, wait};
use crate::{Test, process};
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_F5};
use windows::Win32::UI::WindowsAndMessaging::{IDNO, IDYES};

/// Median of three samples of the private memory of all browser processes.
fn memory(b: &Browser) -> u64 {
    let mut samples = [0; 3];
    for sample in &mut samples {
        std::thread::sleep(Duration::from_millis(180));
        *sample = process::private_bytes(&process::tree(b.id()));
    }
    samples.sort_unstable();
    samples[1]
}

pub fn sleep(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/memory"), "Allocated 1");
    b.click("new-tab");
    b.wait_page("New tab");
    std::thread::sleep(Duration::from_millis(500));
    let before = memory(&b);
    let ask = || {
        b.click_tab("Allocated 1", Mouse::Right);
        b.click_named("Put tab to sleep…");
    };
    ask();
    b.answer(IDNO);
    assert!(b.has_page(false), "a refused question closed the page");
    ask();
    b.answer(IDYES);
    wait("the end of the page", || !b.has_page(false));
    std::thread::sleep(Duration::from_millis(900));
    let asleep = memory(&b);
    test.picture(&b, "asleep");
    let start = Instant::now();
    b.click_tab("Allocated 1", Mouse::Left);
    b.wait_page("Allocated 2");
    let woken = start.elapsed().as_millis();
    assert_eq!(test.site.count("/memory"), 2, "waking up loads a page once");
    let mib = |bytes: u64| bytes as f64 / 1024.0 / 1024.0;
    let freed = mib(before) - mib(asleep);
    test.note(&format!(
        "a background page with a buffer of 64 MiB: {:.1} MiB private memory in all processes, \
         {:.1} MiB asleep, {freed:.1} MiB freed, awake after {woken} ms",
        mib(before),
        mib(asleep)
    ));
    assert!(freed > 48.0, "sleeping freed only {freed:.1} MiB");
    b.stop();
}

/// A form that was sent is never sent again without the user.
pub fn forms(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.go(&test.site.url("/post"));
    b.wait_page("Posted");
    b.stop();
    let state = test.state("test").expect("no saved state").to_string();
    assert!(
        !state.contains("/receipt"),
        "the answer to a form was saved"
    );
    let b = test.browser(&["--profile", "test"]);
    b.wait_page("New tab");
    assert_eq!(test.site.count("/receipt"), 1, "a form was sent again");

    // Chromium may retry a lost connection by itself. Reloading must not.
    b.go(&test.site.url("/unsent"));
    b.wait_page("Page unavailable");
    let sent = test.site.count("/lost");
    b.key(VK_F5, PLAIN);
    std::thread::sleep(Duration::from_millis(400));
    assert!(sent > 0);
    assert_eq!(test.site.count("/lost"), sent, "reload repeated a form");
    assert_eq!(test.site.count("POST /lost"), sent);
    assert_eq!(b.value("address"), "", "a failed form offers an address");
    b.stop();
}

/// A page with unsaved changes can keep the window open.
pub fn unload(test: &Test) {
    let mut b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/dirty"), "Edit page");
    b.click_page(80, 80, Mouse::Left);
    b.wait_page("Edited");
    b.close();
    b.need_named("Changes you made may not be saved.");
    test.picture(&b, "leave");
    b.click_named("Stay");
    b.wait_page("Edited");
    assert!(!b.has_ended());
    assert_eq!(test.site.count("/dirty"), 1, "the page was loaded again");
    // The question comes to the front, wherever its tab is.
    b.click("new-tab");
    b.wait_page("New tab");
    b.click_tab("Edited", Mouse::Middle);
    b.click_named("Stay");
    b.wait_page("Edited");
    b.key(VK_F5, PLAIN);
    b.click_named("Stay");
    b.wait_page("Edited");
    b.close();
    b.click_named("Leave");
    b.wait_end();
}

/// Chromium must know that a tab is in the background: it stops drawing and slows timers.
pub fn hidden(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/busy"), "Busy page");
    b.click("new-tab");
    b.wait_page("New tab");
    wait("the page to notice that it is hidden", || {
        test.site.count("/hidden") == 1
    });
    std::thread::sleep(Duration::from_secs(3));
    b.click_tab("Busy page", Mouse::Left);
    let mut ran = None;
    wait("the page to notice that it is back", || {
        let title = b.title();
        let mut words = title.strip_prefix("Ran ").unwrap_or("").split(' ');
        let mut number = || words.next()?.parse::<u32>().ok();
        ran = number().zip(number()).zip(number());
        ran.is_some()
    });
    let ((frames, timers), sizes) = ran.unwrap_or_default();
    test.note(&format!(
        "three seconds in the background: {frames} frames, {timers} of 300 timers, \
         {sizes} new sizes"
    ));
    assert!(frames <= 2, "a hidden page drew {frames} frames");
    assert!(timers <= 10, "a hidden page ran {timers} timers");
    assert_eq!(sizes, 0, "a hidden page had to arrange itself again");
    assert_eq!(test.site.count("/busy"), 1);
    b.stop();
}

fn next_tab(b: &Browser) {
    b.click("new-tab");
    b.wait_page("New tab");
}

/// Waits until the performance page says this about a tab.
#[track_caller]
pub fn wait_state(b: &Browser, title: &str, state: &str) -> String {
    let mut line = String::new();
    wait(&format!("'{state}' for the tab '{title}'"), || {
        let list = b.elements().into_iter().map(|e| e.name);
        line = list
            .filter(|name| name.starts_with(&format!("{title}: ")))
            .find(|name| name.contains(state))
            .unwrap_or_default();
        !line.is_empty()
    });
    line
}

/// A page that nobody looks at stops, and continues as it was.
pub fn freeze(test: &Test) {
    let Some(b) = test.resting("300,3600000") else {
        return;
    };
    b.open(&test.site.url("/tall"), "Tall 1");
    b.click_page(80, 80, Mouse::Left);
    b.wait_page("Tall 1 at 1600");
    next_tab(&b);
    wait("the end of all scripts", || test.site.count("/frozen") == 1);
    b.go("ferrum://performance");
    b.wait_page("Performance");
    test.note(&wait_state(&b, "Tall 1 at 1600", "Frozen"));
    test.picture(&b, "frozen");
    assert_eq!(test.site.count("/resumed"), 0);
    b.click_tab("Tall 1 at 1600", Mouse::Left);
    wait("the page to continue", || test.site.count("/resumed") == 1);
    b.wait_page("Tall 1 at 1600");
    assert_eq!(test.site.count("/tall"), 1, "the page was loaded again");
    b.stop();
}

/// Later the page goes away, and comes back at the same place.
pub fn rest(test: &Test) {
    let Some(b) = test.resting("200,700") else {
        return;
    };
    b.open(&test.site.url("/tall"), "Tall 1");
    b.click_page(80, 80, Mouse::Left);
    b.wait_page("Tall 1 at 1600");
    next_tab(&b);
    wait("the end of the page", || !b.has_page(false));
    assert!(b.dialog().is_none(), "automatic rest asked a question");
    b.click_tab("Tall 1 at 1600", Mouse::Left);
    b.wait_page("Tall 2 at 1600");
    assert_eq!(test.site.count("/tall"), 2);

    b.click_tab("Tall 2 at 1600", Mouse::Right);
    b.click_named("Never put this site to sleep");
    next_tab(&b);
    b.go("ferrum://performance");
    b.wait_page("Performance");
    wait_state(&b, "Tall 2 at 1600", "on your list");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(b.has_page(false), "a site on the list was put to sleep");
    b.click_tab("Tall 2 at 1600", Mouse::Right);
    b.click_named("Let this site sleep");
    wait("the end of the page", || !b.has_page(false));
    b.stop();
}

/// Whatever closing would lose keeps a page open.
pub fn protect(test: &Test) {
    let Some(b) = test.resting("250,900") else {
        return;
    };
    b.open(&test.site.url("/typed"), "Empty field");
    b.click_page(80, 80, Mouse::Left);
    b.key(VK_A, PLAIN);
    b.wait_page("Typed");
    for (path, before, after) in [
        ("/sound", "Silent page", "Playing"),
        ("/dirty", "Edit page", "Edited"),
        ("/sender", "Page with an upload", "Sending"),
        ("/tall", "Tall 1", "Tall 1 at 1600"),
    ] {
        next_tab(&b);
        b.open(&test.site.url(path), before);
        b.click_page(80, 80, Mouse::Left);
        b.wait_page(after);
    }
    wait("the upload", || test.site.count("POST /upload") == 1);
    next_tab(&b);
    b.go("ferrum://performance");
    b.wait_page("Performance");
    wait_state(&b, "Tall 1 at 1600", "Asleep");
    wait_state(&b, "Edited", "the page asked for it");
    std::thread::sleep(Duration::from_millis(1500));
    wait_state(&b, "Typed", "something was typed");
    wait_state(&b, "Playing", "sound");
    wait_state(&b, "Sending", "a transfer");
    test.picture(&b, "protected");
    assert!(b.dialog().is_none(), "automatic rest asked a question");

    test.site.accept();
    wait_state(&b, "Sending", "Asleep");
    for title in ["Typed", "Playing", "Edited"] {
        b.click_tab(title, Mouse::Left);
        b.wait_page(title);
    }
    for path in ["/typed", "/sound", "/dirty", "/sender"] {
        assert_eq!(test.site.count(path), 1, "{path} was loaded again");
    }
}

/// The command closes what may rest, keeps the other pages and says what it did.
pub fn free(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/memory"), "Allocated 1");
    next_tab(&b);
    b.open(&test.site.url("/typed"), "Empty field");
    b.click_page(80, 80, Mouse::Left);
    b.key(VK_A, PLAIN);
    b.wait_page("Typed");
    next_tab(&b);
    b.go("ferrum://performance");
    b.wait_page("Performance");
    let line = wait_state(&b, "Allocated 1", "Measured");
    test.note(&line);
    let before = memory(&b);
    b.click_named("Free memory");
    let mut said = String::new();
    wait("the result", || {
        let found = b.elements().into_iter().map(|e| e.name);
        said = found
            .into_iter()
            .find(|name| name.starts_with("Last time: "))
            .unwrap_or_default();
        !said.is_empty()
    });
    let after = memory(&b);
    test.note(&said);
    test.picture(&b, "freed");
    wait_state(&b, "Allocated 1", "Asleep");
    let freed = before.saturating_sub(after) >> 20;
    test.note(&format!("the driver measured {freed} MiB less"));
    assert!(freed > 48, "only {freed} MiB were freed");
    b.click_tab("Typed", Mouse::Left);
    b.wait_page("Typed");
    assert_eq!(test.site.count("/typed"), 1, "typed text was lost");
    b.stop();
}
