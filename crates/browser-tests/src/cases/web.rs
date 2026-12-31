//! What pages can ask for and what a person can do with a place on a page.
use crate::Test;
use crate::browser::{Browser, CTRL, Mouse, PLAIN, wait};
use windows::Win32::UI::Accessibility::UIA_MenuItemControlTypeId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Opens the menu for a place on the page and returns what it offers.
#[track_caller]
fn menu(b: &Browser, x: i32, y: i32) -> Vec<String> {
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
