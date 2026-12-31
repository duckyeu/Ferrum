//! Loading pages, moving between them and what happens when that fails.
use crate::Test;
use crate::browser::{Mouse, wait};
use std::time::Duration;

pub fn travel(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.wait_page("New tab");
    assert!(!b.has_page(false), "a new tab started Chromium");
    test.picture(&b, "newtab");
    b.open(&test.site.url("/input"), "Ready for input");
    b.click_page(42, 46, Mouse::Left);
    b.wait_page("Page received click");
    b.open(&test.site.url("/one"), "First rendered");
    b.open(&test.site.url("/two"), "Second rendered");
    b.wait_address("/two");
    b.click("back");
    b.wait_page("First rendered");
    b.wait_address("/one");
    b.click("forward");
    b.wait_page("Second rendered");
    b.click("back");
    b.wait_page("First rendered");
    test.picture(&b, "web");
    let before = test.site.count("/one");
    b.click("reload");
    wait("a request after reload", || {
        test.site.count("/one") > before
    });

    b.click("bookmark");
    wait("the saved bookmark", || {
        test.state("test")
            .is_some_and(|s| s["bookmarks"].as_array().is_some_and(|b| b.len() == 1))
    });

    b.click("new-tab");
    b.wait_page("New tab");
    b.open("ferrum://performance", "Performance");
    assert!(!b.has_page(true), "a page in the background is visible");
    assert!(b.has_page(false), "hiding a tab closed its page");
    test.picture(&b, "performance");
    b.stop();
}

pub fn failure(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open("http://127.0.0.1:1/", "Page unavailable");
    test.picture(&b, "error");
    assert!(!b.has_page(true), "Chromium's own error page is visible");
    b.open(&test.site.url("/one"), "First rendered");
    b.open(&test.site.url("/redirect"), "First rendered");
    b.wait_address("/one");
    b.open(&test.site.url("/internal"), "Restricted origin");
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        b.value("address").ends_with("/internal"),
        "a website opened a page of the browser"
    );
    b.wait_page("Restricted origin");
    b.stop();
    let state = test.state("test").expect("no saved state");
    let back = state["tabs"][0]["back"].to_string();
    assert!(back.contains("/one"), "the trail lost a page");
    assert!(!back.contains("127.0.0.1:1/"), "the trail kept a failure");
}

pub fn links(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/link"), "Page with a link");
    b.click_page(60, 60, Mouse::Middle);
    b.wait_tabs(2);
    assert!(b.title().starts_with("Page with a link"));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(test.site.count("/two"), 0, "a waiting tab used the network");
    b.click_page(60, 60, Mouse::Left);
    b.wait_page("Second rendered");
    b.wait_tabs(2);

    b.open(&test.site.url("/popup"), "Opener");
    b.click_page(60, 60, Mouse::Left);
    // A tab, not a window of its own.
    b.wait_page("Second rendered");
    b.wait_tabs(3);
    b.stop();
}
