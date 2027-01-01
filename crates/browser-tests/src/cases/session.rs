//! Tab layouts, what a profile keeps, and what must not be kept.
use crate::Test;
use crate::browser::{Browser, CTRL, CTRL_SHIFT, Mouse, wait};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[track_caller]
fn wait_page_area(b: &Browser, what: &str, is: impl Fn([f64; 4]) -> bool) {
    let mut last = None;
    wait(what, || {
        last = b.page_area();
        last.is_some_and(&is)
    });
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1.5
}

pub fn layouts(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    // The page is a card with a gap of 6 beside and below it.
    let [x, top, wide, _] = b.page_area().expect("no page is visible");
    assert!(near(x, 6.0) && top < 90.0, "the page starts at {x}, {top}");
    b.key(VK_OEM_COMMA, CTRL_SHIFT);
    wait_page_area(&b, "room for a sidebar", |a| {
        near(a[0], 232.0) && near(a[2], wide - 226.0) && a[1] < top
    });
    test.picture(&b, "left");
    b.click_named("Collapse sidebar");
    wait_page_area(&b, "room for icons only", |a| near(a[0], 48.0));
    test.picture(&b, "rail");
    b.click_named("Expand sidebar");
    wait_page_area(&b, "the wide sidebar", |a| near(a[0], 232.0));
    b.resize(850, 620);
    wait_page_area(&b, "a page that follows the window", |a| {
        a[2] < 850.0 - 232.0 && a[3] < 600.0
    });
    b.resize(1120, 760);
    b.click_named("New tab");
    b.wait_page("New tab");
    b.open("ferrum://settings", "Settings");
    b.click_named("Right");
    b.click_tab("First rendered", Mouse::Left);
    b.wait_page("First rendered");
    wait_page_area(&b, "a sidebar on the right", |a| {
        near(a[0], 6.0) && near(a[2], wide - 226.0)
    });
    test.picture(&b, "right");
    b.key(VK_OEM_COMMA, CTRL_SHIFT);
    wait_page_area(&b, "tabs at the top", |a| near(a[2], wide));
    b.key(VK_OEM_COMMA, CTRL_SHIFT);
    wait_page_area(&b, "tabs at the side", |a| near(a[0], 232.0));
    b.stop();
    let state = test.state("test").expect("no saved state");
    assert_eq!(state["settings"]["layout"], "Left");
}

pub fn restore(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    b.open(&test.site.url("/two"), "Second rendered");
    b.click("back");
    b.wait_page("First rendered");
    b.click("new-tab");
    b.wait_page("New tab");
    b.open("ferrum://performance", "Performance");
    b.stop();
    let state = test.state("test").expect("no saved state");
    assert_eq!(state["tabs"].as_array().map(Vec::len), Some(2));
    assert_eq!(state["active"], 1);
    let forward = state["tabs"][0]["forward"].as_array().cloned();
    assert!(
        forward.is_some_and(|f| f.last().is_some_and(|u| *u == test.site.url("/two"))),
        "the trail lost its forward page"
    );

    let visits = test.site.count("/one");
    let b = test.browser(&["--profile", "test"]);
    b.wait_page("Performance");
    assert!(!b.has_page(false), "a waiting tab started Chromium");
    assert_eq!(test.site.count("/one"), visits, "a waiting tab was loaded");
    b.click_tab("First rendered", Mouse::Left);
    wait("a request for the selected tab", || {
        test.site.count("/one") > visits
    });
    b.wait_page("First rendered");
    b.click("forward");
    b.wait_page("Second rendered");
    b.click_tab("Second rendered", Mouse::Middle);
    b.wait_page("Performance");
    wait("the end of the closed page", || !b.has_page(false));
    b.stop();
}

pub fn settings(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    b.open("ferrum://settings", "Settings");
    b.click_named("Light");
    wait("the saved theme", || {
        test.state("test")
            .is_some_and(|s| s["settings"]["theme"] == "Light")
    });
    test.picture(&b, "settings");
    b.write("search", "restore");
    wait("fewer settings", || {
        let list = b.elements();
        list.iter().any(|e| e.name == "Restore tabs") && !list.iter().any(|e| e.name == "Light")
    });
    assert!(
        b.elements()
            .iter()
            .any(|e| e.name == "Restore tabs" && e.is_on().unwrap_or(false)),
        "tabs are not restored by default"
    );
    b.open("ferrum://bookmarks", "Bookmarks");
    b.open("ferrum://history", "History");
    wait("the saved visit", || {
        test.visited("test") == [test.site.url("/one")]
    });
    wait("the visited page in the history", || {
        b.elements()
            .iter()
            .any(|e| e.name.starts_with("First rendered, "))
    });
    b.click_named("Clear history…");
    b.click_named("Clear");
    wait("an empty history", || test.visited("test").is_empty());
    b.stop();
}

/// Profiles never share what sites store, and private windows leave nothing behind.
pub fn storage(test: &Test) {
    let visit = |arguments: &[&str], expected: &str| {
        let url = test.site.url("/storage");
        let mut all = arguments.to_vec();
        all.push(&url);
        let b = test.browser(&all);
        b.wait_page(expected);
        assert_eq!(b.title().ends_with("Private"), arguments == ["--private"]);
        b.stop();
    };
    visit(&["--profile", "first"], "Isolated storage");
    visit(&["--profile", "first"], "Saved storage");
    visit(&["--profile", "second"], "Isolated storage");
    let entries = |path: &str| {
        std::fs::read_dir(test.root.join(path))
            .map(|list| list.flatten().map(|e| e.file_name()).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let profiles = entries("Ferrum/Profiles").len();
    visit(&["--private"], "Isolated storage");
    visit(&["--private"], "Isolated storage");
    assert_eq!(
        entries("Ferrum/Profiles").len(),
        profiles,
        "a private window kept a profile"
    );
    let left: Vec<_> = entries("temp")
        .into_iter()
        .filter(|name| name.to_string_lossy().starts_with("ferrum-private-"))
        .collect();
    assert!(left.is_empty(), "a private window left {left:?}");
}

/// Groups are made from the menu of a tab, hide their tabs and survive a restart.
pub fn groups(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    for (path, title) in [("/two", "Second rendered"), ("/words", "Words")] {
        b.key(VK_T, CTRL);
        b.wait_page("New tab");
        b.open(&test.site.url(path), title);
    }
    b.click_tab("First rendered", Mouse::Right);
    b.click_named("Add to new group…");
    b.write("form.name", "Work");
    b.click_named("Green");
    test.picture(&b, "form");
    b.click_named("Save");
    b.need_named("Group Work, 1 tab");
    b.click_tab("Second rendered", Mouse::Right);
    b.click_named("Add to “Work”");
    b.need_named("Group Work, 2 tabs");
    test.picture(&b, "open");
    b.click("tab-group");
    b.wait_tabs(1);
    test.picture(&b, "hidden");
    b.key(VK_TAB, CTRL);
    b.wait_page("Words");
    b.stop();

    let b = test.browser(&["--profile", "test"]);
    b.wait_page("Words");
    b.need_named("Group Work, 2 tabs");
    b.wait_tabs(1);
    b.key(VK_OEM_COMMA, CTRL_SHIFT);
    b.need_named("Collapse sidebar");
    test.picture(&b, "sidebar hidden");
    b.click("tab-group");
    b.wait_tabs(3);
    b.click_tab("Second rendered", Mouse::Left);
    b.wait_page("Second rendered");
    test.picture(&b, "sidebar");
    b.stop();
}
