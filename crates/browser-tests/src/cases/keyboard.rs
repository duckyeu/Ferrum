//! The browser without a mouse, from inside a page and from its own controls.
use crate::Test;
use crate::browser::{ALT, Browser, CTRL, CTRL_SHIFT, Mouse, PLAIN, SHIFT, wait};
use windows::Win32::UI::Accessibility::{UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[track_caller]
fn wait_keyboard_in_page(b: &Browser) {
    wait("the keyboard in the page", || {
        let focused = b.focused();
        !focused.is_invalid() && focused != b.window
    });
}

pub fn page(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/keys"), "Waiting for keys");
    wait_keyboard_in_page(&b);
    b.key(VK_A, PLAIN);
    b.wait_page("Key a");
    b.key(VK_ESCAPE, PLAIN);
    b.wait_page("Key Escape");

    // Shortcuts work while the page has the keyboard.
    b.key(VK_T, CTRL);
    b.wait_page("New tab");
    b.open(&test.site.url("/two"), "Second rendered");
    wait_keyboard_in_page(&b);
    b.key(VK_TAB, CTRL);
    b.wait_page("Key Escape");
    b.key(VK_2, CTRL);
    b.wait_page("Second rendered");
    b.key(VK_W, CTRL);
    b.wait_page("Key Escape");
    wait_keyboard_in_page(&b);
    b.key(VK_T, CTRL_SHIFT);
    b.wait_page("Second rendered");
    b.key(VK_LEFT, ALT);
    b.key(VK_1, CTRL);
    b.wait_page("Key Escape");

    // The address field takes the keyboard and gives it back.
    b.key(VK_L, CTRL);
    wait("the keyboard in the address field", || {
        b.focused() == b.window
    });
    b.need("address").set_value("half an idea").unwrap();
    b.key(VK_ESCAPE, PLAIN);
    b.wait_address("/keys");
    b.key(VK_ESCAPE, PLAIN);
    wait_keyboard_in_page(&b);
    b.key(VK_B, PLAIN);
    b.wait_page("Key b");
    b.stop();
}

pub fn menus(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/keys"), "Waiting for keys");
    wait_keyboard_in_page(&b);
    b.key(VK_F10, PLAIN);
    wait("the menu", || {
        !b.names(UIA_MenuItemControlTypeId).is_empty()
    });
    test.picture(&b, "menu");
    b.key(VK_ESCAPE, PLAIN);
    wait("the end of the menu", || {
        b.names(UIA_MenuItemControlTypeId).is_empty()
    });
    wait_keyboard_in_page(&b);
    b.key(VK_A, PLAIN);
    b.wait_page("Key a");

    b.click("menu");
    b.click_named("Zoom in");
    wait("a larger page", || {
        b.elements()
            .iter()
            .any(|e| e.name == "Reset zoom, now 110 percent")
    });
    b.key(VK_ESCAPE, PLAIN);
    b.key(VK_F10, PLAIN);
    wait("the menu", || {
        !b.names(UIA_MenuItemControlTypeId).is_empty()
    });
    // A letter goes to the next entry that starts with it. "Search tabs" is the first.
    b.key(VK_S, PLAIN);
    b.key(VK_S, PLAIN);
    b.key(VK_RETURN, PLAIN);
    b.wait_page("Settings");
    b.click_tab("Key a", Mouse::Right);
    b.click_named("Duplicate tab");
    b.wait_page("Waiting for keys");
    b.wait_tabs(3);
    b.stop();
}

pub fn find(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/words"), "Words");
    wait_keyboard_in_page(&b);
    b.key(VK_F, CTRL);
    b.need("find");
    wait("the keyboard in the find field", || b.focused() == b.window);
    b.write("find", "iron");
    let count = |expected: &str| {
        wait(&format!("'{expected}' next to the find field"), || {
            b.find("find.count").is_some_and(|e| e.name == expected)
        });
    };
    count("1 of 4");
    // The bar lies above the page, which keeps its place.
    let bar = b.need("find").area;
    let below = (120.0 * b.scale()) as i32;
    assert!(
        !b.shows_page(bar.right - 4, bar.top + 2),
        "the page covers the find bar"
    );
    assert!(
        b.shows_page(bar.right - 4, bar.top + below),
        "the page is not visible below the find bar"
    );
    test.picture(&b, "find");
    b.click("find.next");
    count("2 of 4");
    b.key(VK_RETURN, PLAIN);
    count("3 of 4");
    b.key(VK_RETURN, SHIFT);
    count("2 of 4");
    b.click_named("Match case");
    count("1 of 2");
    b.write("find", "copper");
    count("No matches");
    b.write("find", "rust");
    b.key(VK_ESCAPE, PLAIN);
    wait("the end of the find bar", || b.find("find").is_none());
    wait_keyboard_in_page(&b);

    // Escape also closes the bar when the page has the keyboard.
    b.key(VK_F, CTRL);
    b.need("find");
    b.click_page(300, 300, Mouse::Left);
    wait_keyboard_in_page(&b);
    b.key(VK_ESCAPE, PLAIN);
    wait("the end of the find bar", || b.find("find").is_none());
    b.stop();
}

pub fn address(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    b.open(&test.site.url("/two"), "Second rendered");
    b.key(VK_T, CTRL);
    b.wait_page("New tab");
    b.write("address", "First ren");
    wait("the page from the history", || {
        b.names(UIA_ListItemControlTypeId)
            .iter()
            .any(|n| n.starts_with("First rendered, "))
    });
    test.picture(&b, "suggestions");
    b.key(VK_DOWN, PLAIN);
    b.key(VK_RETURN, PLAIN);
    b.wait_page("First rendered");
    // Typing the name of an open page goes to its tab.
    b.write("address", "Second ren");
    wait("the open tab", || {
        b.names(UIA_ListItemControlTypeId)
            .iter()
            .any(|n| n.starts_with("Second rendered, "))
    });
    b.key(VK_DOWN, PLAIN);
    b.key(VK_RETURN, PLAIN);
    b.wait_page("Second rendered");
    b.wait_tabs(2);
    b.stop();
}
