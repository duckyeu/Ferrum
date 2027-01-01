//! Closing pages for good or for a while, without losing what cannot be repeated.
use crate::browser::{Browser, Mouse, PLAIN, wait};
use crate::{Test, process};
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_F5;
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
    b.answer(IDNO);
    b.wait_page("Edited");
    assert!(!b.has_ended());
    assert_eq!(test.site.count("/dirty"), 1, "the page was loaded again");
    b.close();
    b.answer(IDYES);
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
