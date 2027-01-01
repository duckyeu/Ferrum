//! What pages can ask for and what a person can do with a place on a page.
use crate::Test;
use crate::browser::{Browser, CTRL, Mouse, PLAIN, wait};
use windows::Win32::UI::Accessibility::UIA_MenuItemControlTypeId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Opens the menu for a place on the page and returns what it offers.
#[track_caller]
fn menu(b: &Browser, x: i32, y: i32) -> Vec<String> {
    // The menu before this one fades out, and its entries are not those of the new one.
    wait("the end of the menu before", || {
        b.names(UIA_MenuItemControlTypeId).is_empty()
    });
    b.click_page(x, y, Mouse::Right);
    let mut entries = Vec::new();
    wait("the menu of the page", || {
        entries = b.names(UIA_MenuItemControlTypeId);
        !entries.is_empty()
    });
    entries
}

/// The menu of a page has exactly what applies to the place, and it works.
pub fn menus(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/places"), "Places");
    // The top half is a link with a picture, then a text, a field and nothing.
    let entries = menu(&b, 100, 50);
    test.picture(&b, "menu-link");
    assert_eq!(
        entries,
        [
            "Open link in new tab",
            "Open link in background tab",
            "Save link",
            "Copy link",
            "Open image in new tab",
            "Save image",
            "Copy image address",
            "Inspect",
        ]
    );
    b.click_named("Open link in background tab");
    b.wait_tabs(2);
    assert!(b.title().starts_with("Places  "));
    if test.can_download() {
        menu(&b, 100, 50);
        b.click_named("Save image");
        let file = test.downloads().join("picture.png");
        wait("the saved image", || file.is_file());
    }
    menu(&b, 100, 50);
    b.click_named("Open link in new tab");
    b.wait_page("Second rendered");
    b.wait_tabs(3);
    b.key(VK_W, CTRL);
    b.wait_tabs(2);
    b.key(VK_1, CTRL);
    b.wait_page("Places");

    let entries = menu(&b, 700, 500);
    assert!(
        entries.starts_with(&["Reload".into()]) && !entries.iter().any(|e| e.contains("Copy")),
        "{entries:?}"
    );
    b.key(VK_ESCAPE, PLAIN);
    wait("the end of the menu", || {
        b.names(UIA_MenuItemControlTypeId).is_empty()
    });

    // Typing goes to the field, and the menu acts on it.
    b.click_page(100, 350, Mouse::Left);
    b.key(VK_A, PLAIN);
    b.wait_page("Field a");
    let entries = menu(&b, 100, 350);
    assert!(entries.contains(&"Undo".into()), "{entries:?}");
    assert!(!entries.contains(&"Cut".into()), "{entries:?}");
    b.click_named("Select all");
    b.wait_page("Selected a");
    let entries = menu(&b, 100, 350);
    test.picture(&b, "menu-field");
    let all = ["Undo", "Cut", "Copy", "Select all"];
    assert!(
        all.iter().all(|e| entries.contains(&(*e).into())),
        "{entries:?}"
    );
    assert!(
        entries.contains(&"Search DuckDuckGo for “a”".into()),
        "{entries:?}"
    );
    b.click_named("Undo");
    b.wait_page("Field");

    // With a key, and back in the history of the tab.
    b.open(&test.site.url("/two"), "Second rendered");
    wait("the keyboard in the page", || b.focused() != b.window);
    b.key(VK_APPS, PLAIN);
    b.need_named("Back");
    b.key(VK_RETURN, PLAIN);
    b.wait_page("Places");
    b.stop();
}

/// A page fills the monitor, names itself, and everything is as before afterwards.
pub fn fullscreen(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    b.click("new-tab");
    b.wait_page("New tab");
    b.open(&test.site.url("/video"), "Page with a video");
    for maximized in [false, true] {
        if maximized {
            b.maximize();
            let wide = f64::from(b.monitor()[2] - b.monitor()[0]) / b.scale();
            wait("a page in the larger window", || {
                b.page_area().is_some_and(|p| p[2] > wide - 4.0)
            });
        }
        let (window, page) = (b.area(), b.page_area());
        b.click_page(200, 200, Mouse::Left);
        b.wait_page("Full");
        wait("a window as large as the monitor", || {
            b.area() == b.monitor()
        });
        let whole = b.monitor().map(|v| f64::from(v) / b.scale());
        wait("a page as large as the monitor", || {
            b.page_area()
                .is_some_and(|p| p == [0.0, 0.0, whole[2] - whole[0], whole[3] - whole[1]])
        });
        wait("the end of the bars", || {
            b.find("address").is_none() && b.find("menu").is_none()
        });
        let site = test.site.origin.trim_start_matches("http://");
        b.need_named(&format!("{site} fills the screen. Press Esc to leave."));
        test.picture(&b, "full");
        b.key(VK_ESCAPE, PLAIN);
        b.wait_page("Small");
        wait("the old place of the window", || b.area() == window);
        wait("the old place of the page", || b.page_area() == page);
        assert_eq!(b.is_maximized(), maximized);
        b.need("address");
    }

    // Another tab never appears without its bars, and the page has to ask again.
    b.click_page(200, 200, Mouse::Left);
    b.wait_page("Full");
    b.key(VK_1, CTRL);
    b.wait_page("First rendered");
    b.need("address");
    b.key(VK_2, CTRL);
    b.wait_page("Small");
    b.need("address");

    // The user can do it with every page.
    b.key(VK_F11, PLAIN);
    b.need_named("Press F11 to leave the full screen.");
    wait("the end of the bars", || b.find("address").is_none());
    assert_eq!(b.area(), b.monitor());
    b.key(VK_1, CTRL);
    b.wait_page("First rendered");
    assert!(b.find("address").is_none());
    b.key(VK_F11, PLAIN);
    b.need("address");
    assert!(b.is_maximized());
    b.stop();
}

/// Developer tools have a window of their own and open no door to the outside.
pub fn tools(test: &Test) {
    let mut b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    let open = |b: &Browser| wait("the developer tools", || b.tools().is_some());
    let gone = |b: &Browser| wait("no developer tools", || b.tools().is_none());
    wait("the keyboard in the page", || b.focused() != b.window);
    b.key(VK_F12, PLAIN);
    open(&b);
    crate::cases::engine::check_sandbox(test, b.id());
    let ports = crate::process::listening(b.id());
    let own = crate::process::listening(std::process::id());
    assert!(
        !own.is_empty(),
        "the check does not see the server of this test"
    );
    assert!(ports.is_empty(), "the browser listens on {ports:?}");
    wait("a picture of the tools", || {
        b.tools()
            .is_some_and(|w| b.saves_picture_of(w, &test.root, "tools"))
    });
    // Chromium knows shortcuts for windows that Ferrum would not know about.
    wait("the keyboard in the tools", || {
        b.is_in(b.focused(), b.tools())
    });
    let windows = b.windows();
    b.key(VK_N, CTRL);
    b.key(VK_T, CTRL);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert_eq!(b.windows(), windows, "the tools opened a window");
    b.wait_tabs(1);
    b.key(VK_F12, PLAIN);
    gone(&b);

    menu(&b, 200, 200);
    b.click_named("Inspect");
    open(&b);
    // They end with their page, and also with the browser.
    b.click("new-tab");
    b.wait_page("New tab");
    b.click_tab("First rendered", Mouse::Middle);
    gone(&b);
    b.open(&test.site.url("/two"), "Second rendered");
    b.click("menu");
    b.click_named("Developer tools");
    open(&b);
    b.close();
    b.wait_end();
}
