//! History, bookmarks and what is kept in files.
use crate::Test;
use crate::browser::wait;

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
    b.press(&row.expect("no imported row"), crate::browser::Mouse::Left);
    b.wait_page("Second rendered");
    b.stop();
    wait("the saved bookmarks", || {
        test.state("test")
            .is_some_and(|s| s["bookmarks"][1]["folder"] == "Work & more")
    });
}
