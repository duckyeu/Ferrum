//! History, bookmarks and what is kept in files.
use crate::Test;
use crate::browser::{Browser, CTRL, CTRL_SHIFT, Mouse, PLAIN, wait};
use crate::uia::Element;
use std::io::BufRead;
use std::path::Path;
use windows::Win32::UI::Accessibility::UIA_HyperlinkControlTypeId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Bookmarks come from and go to the file every browser knows.
pub fn files(test: &Test) {
    let import = test.root.join("from elsewhere.html");
    let (one, two) = (test.site.url("/one"), test.site.url("/two"));
    let text = format!(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p><DT><A HREF=\"{one}\">First</A>\
         <DT><H3>Work &amp; more</H3><DL><p><DT><A HREF=\"{two}\">Second</A></DL><p>\
         <DT><A HREF=\"javascript:alert(1)\">Script</A></DL><p>"
    );
    std::fs::write(&import, text).unwrap();
    let b = test.browser(&["--profile", "test"]);
    b.open("ferrum://bookmarks", "Bookmarks");
    b.click_named("Import…");
    b.click_named("From a file…");
    b.choose_file(&import);
    b.need_named("Imported 2 bookmarks. Skipped 1 without a web address.");
    b.need_named("Work & more");
    test.picture(&b, "bookmarks");

    let export = test.root.join("to elsewhere.html");
    b.click_named("Export…");
    b.choose_file(&export);
    b.need_named("Exported 2 bookmarks.");
    let text = std::fs::read_to_string(&export).unwrap();
    assert!(text.contains("<H3>Work &amp; more</H3>") && text.contains(&two));

    let row = b
        .elements()
        .into_iter()
        .find(|e| e.name.starts_with("Second, "));
    b.press(&row.expect("no imported row"), Mouse::Left);
    b.wait_page("Second rendered");
    b.stop();
    wait("the saved bookmarks", || {
        test.state("test")
            .is_some_and(|s| s["bookmarks"][1]["folder"] == "Work & more")
    });
}

/// Another browser's profile made for this test: nothing is read before the user
/// chooses, a browser that is still running is left alone, and its files never change.
pub fn migrate(test: &Test) {
    let folder = test
        .root
        .join("BraveSoftware/Brave-Browser/User Data/Default");
    std::fs::create_dir_all(&folder).unwrap();
    let bookmarks = format!(
        r#"{{"roots":{{"bookmark_bar":{{"children":[{{"type":"folder","name":"Work","children":[
            {{"type":"url","name":"From Brave","url":"{}"}}]}}]}}}}}}"#,
        test.site.url("/one")
    );
    std::fs::write(folder.join("Bookmarks"), &bookmarks).unwrap();
    let database = folder.join("History");
    let db = rusqlite::Connection::open(&database).unwrap();
    db.execute_batch(&format!(
        "CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER,
             last_visit_time INTEGER, hidden INTEGER);
         INSERT INTO urls VALUES (1,'{}','Visited in Brave',3,13344473600000000,0);",
        test.site.url("/two")
    ))
    .unwrap();
    let before = std::fs::read(&database).unwrap();

    let b = test.browser(&["--profile", "test"]);
    b.open("ferrum://bookmarks", "Bookmarks");
    let import = |choices: &[&str]| {
        b.click_named("Import…");
        b.need_named("Brave");
        for choice in choices {
            b.click_switch(choice);
        }
        b.click_named("Import");
    };
    import(&[]);
    b.need_named("Choose what to import.");
    test.picture(&b, "import");
    b.click_named("Cancel");

    // A running browser keeps its database open for writing.
    let writer = std::fs::OpenOptions::new().append(true).open(&database);
    import(&["Bookmarks", "History"]);
    b.need_named("Imported 1 bookmark. Close Brave completely to import its visited pages.");
    b.need_named("Work");
    drop((writer.unwrap(), db));
    import(&["Bookmarks", "History"]);
    b.need_named("All bookmarks are already here. Imported 1 visited page.");
    b.open("ferrum://history", "History");
    wait("the visited page", || {
        b.elements()
            .iter()
            .any(|e| e.name.contains("Visited in Brave"))
    });
    b.stop();
    assert!(
        test.visited("test")
            .iter()
            .any(|line| line.contains("/two")),
        "the imported history was not saved"
    );
    assert_eq!(std::fs::read(&database).unwrap(), before);
    assert_eq!(
        std::fs::read_to_string(folder.join("Bookmarks")).unwrap(),
        bookmarks
    );
}

const CLEARED: &str = "Cleared the history, 1 cookie, the data of 1 site and cached files. \
                       Other site data goes when Ferrum closes.";

fn clear_now(b: &Browser) {
    // The search field has a button with this name too, and an identifier.
    let is = |e: &Element| e.name == "Clear" && e.id.is_empty();
    wait("the window for clearing", || b.elements().iter().any(is));
    let button = b.elements().into_iter().find(is);
    b.press(&button.expect("the window closed"), Mouse::Left);
    b.need_named(CLEARED);
}

/// Every way to store data is empty after clearing, on open and on closed pages.
pub fn clear(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/store"), "Stored");
    b.stop();

    // Without a page there is nothing to borrow, so the browser needs one of its own.
    let b = test.browser(&["--profile", "test", "ferrum://settings"]);
    b.wait_page("Settings");
    b.write("search", "browsing data");
    b.click_named("Clear…");
    clear_now(&b);
    wait("the end of the helper page", || !b.has_page(false));
    b.open(&test.site.url("/look"), "Found nothing");

    b.open(&test.site.url("/store"), "Stored");
    b.go(&test.site.url("/look"));
    wait("the stored data", || {
        b.title().starts_with("Found cookie local database")
    });
    b.key(VK_DELETE, CTRL_SHIFT);
    b.need_named("Clear browsing data");
    test.picture(&b, "clear");
    clear_now(&b);
    b.key(VK_F5, PLAIN);
    b.wait_page("Found nothing");
    b.stop();
    let folder = test.root.join("Ferrum/Profiles/test");
    assert_eq!(files_with(&folder, "ferrumcrumb"), [""; 0]);
}

/// Whether bytes contain a text, as it is or as UTF-16.
pub fn has(bytes: &[u8], text: &str) -> bool {
    let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    // The library finds single bytes much faster than unoptimized tests can.
    let found = |part: &[u8]| {
        let mut rest = bytes;
        while rest.skip_until(part[0]).is_ok_and(|n| n > 0) {
            if rest.starts_with(&part[1..]) {
                return true;
            }
        }
        false
    };
    found(text.as_bytes()) || found(&wide)
}

/// Files below a folder that contain a text.
pub fn files_with(folder: &Path, text: &str) -> Vec<String> {
    files_with_any(folder, &[text])
}

pub fn files_with_any(folder: &Path, texts: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let mut open = vec![folder.to_owned()];
    while let Some(folder) = open.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else if std::fs::read(&path).is_ok_and(|bytes| texts.iter().any(|t| has(&bytes, t))) {
                found.push(path.to_string_lossy().into_owned());
            }
        }
    }
    found
}

/// What goes on exit is gone from the disk, and Chromium keeps no history of its own.
pub fn exit(test: &Test) {
    let folder = test.root.join("Ferrum/Profiles/test");
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/store"), "Stored");
    b.open(&test.site.url("/one"), "First rendered");
    b.stop();
    let address = test.site.origin.trim_start_matches("http://").to_owned();
    let default = folder.join("Chromium/Default");
    for name in ["History", "Top Sites", "Favicons"] {
        let list = files_with(&default, &address);
        assert!(!list.iter().any(|f| f.ends_with(name)), "{list:?}");
    }
    assert!(!files_with(&folder, "ferrumcrumb").is_empty());

    let b = test.browser(&["--profile", "test"]);
    b.open("ferrum://settings", "Settings");
    b.write("search", "restore");
    b.flip("Restore tabs");
    b.write("search", "on exit");
    for name in ["history", "cookies", "cached files"] {
        b.flip(&format!("Clear {name} on exit"));
    }
    b.stop();
    assert_eq!(files_with(&folder, "ferrumcrumb"), [""; 0]);
    assert_eq!(files_with(&folder, &address), [""; 0]);
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/look"), "Found nothing");
    b.stop();
    assert_eq!(files_with(&folder, &address), [""; 0]);
}

/// A search engine of the user, the search for tabs, and the sites of a new tab.
pub fn search(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open("ferrum://settings", "Settings");
    b.write("search", "own search engine");
    b.click_named("Edit…");
    b.write("form.address", &test.site.url("/searched?for=%s"));
    b.click_named("Save");
    b.key(VK_T, CTRL);
    b.wait_page("New tab");
    b.open("iron & rust", "Searched iron & rust");
    b.open(&test.site.url("/one"), "First rendered");
    b.key(VK_W, CTRL);
    b.wait_page("Settings");

    b.key(VK_A, CTRL_SHIFT);
    b.write("tabs.search", "first rend");
    test.picture(&b, "tabs");
    b.key(VK_RETURN, PLAIN);
    b.wait_page("First rendered");
    b.key(VK_A, CTRL_SHIFT);
    b.write("tabs.search", "settings");
    b.key(VK_RETURN, PLAIN);
    b.wait_page("Settings");

    b.key(VK_T, CTRL);
    b.wait_page("New tab");
    let tile = |b: &Browser| {
        let list = b.elements();
        list.into_iter().find(|e| {
            e.name == "First rendered" && e.id.is_empty() && e.kind == UIA_HyperlinkControlTypeId
        })
    };
    wait("the site on the new tab", || tile(&b).is_some());
    b.press(&tile(&b).unwrap(), Mouse::Right);
    b.click_named("Keep here");
    test.picture(&b, "sites");
    wait("the saved shortcut", || {
        test.state("test")
            .is_some_and(|s| s["pins"][0]["title"] == "First rendered")
    });
    b.stop();
}
