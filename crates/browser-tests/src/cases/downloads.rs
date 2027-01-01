//! Files from the web: where they go, what they are called and who decides.
use crate::Test;
use crate::browser::{Browser, CTRL, Mouse, wait};
use crate::site::FILE_SIZE;
use std::path::Path;
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{IDNO, IDYES};

fn files(test: &Test) -> Vec<String> {
    let list = std::fs::read_dir(test.downloads());
    let mut names: Vec<String> = list
        .map(|l| {
            l.flatten()
                .map(|e| e.file_name().to_string_lossy().into())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[track_caller]
fn wait_names(test: &Test, expected: &[&str]) {
    let mut seen = Vec::new();
    let mut tries = 0;
    wait(&format!("only the files {expected:?}"), || {
        seen = files(test);
        tries += 1;
        if tries % 100 == 0 {
            test.note(&format!("there are {seen:?}"));
        }
        seen == expected
    });
}

fn mark(file: &Path) -> String {
    let mut stream = file.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    std::fs::read_to_string(stream).unwrap_or_default()
}

/// A file has its name a moment before the browser knows that it is there.
#[track_caller]
fn wait_idle(b: &Browser) {
    wait("the end of all downloads", || {
        let button = b.find("downloads");
        button.is_none_or(|e| !e.name.contains("running"))
    });
}

/// The entry of a file on the downloads page, with everything a screen reader hears.
fn entry(b: &Browser, name: &str) -> Option<String> {
    let start = format!("{name}, ");
    let mut all = b.elements().into_iter().map(|e| e.name);
    all.rfind(|n| n.starts_with(&start))
}

#[track_caller]
fn wait_entry(b: &Browser, name: &str, part: &str) {
    wait(&format!("'{part}' at {name}"), || {
        entry(b, name).is_some_and(|e| e.contains(part))
    });
}

/// Every file gets a safe name of its own and the mark of the web.
pub fn names(test: &Test) {
    if !test.can_download() {
        return;
    }
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    std::fs::create_dir_all(test.downloads()).unwrap();
    std::fs::write(test.downloads().join("report.txt"), "mine").unwrap();
    b.go(&test.site.url("/file/report.txt"));
    wait_names(test, &["report (1).txt", "report.txt"]);
    b.wait_page("First rendered");
    let own = std::fs::read_to_string(test.downloads().join("report.txt")).unwrap();
    assert_eq!(own, "mine", "a download replaced a file");
    let file = test.downloads().join("report (1).txt");
    let data = std::fs::read(&file).unwrap();
    assert!(
        data.len() == FILE_SIZE && data[252] == 1,
        "the file is damaged"
    );
    let zone = mark(&file);
    assert!(zone.contains("ZoneId=3"), "no mark of the web: {zone:?}");

    // Path parts, device names, invisible characters and a reversed extension.
    b.go(&test.site.url("/file/..%2F..%2Fcon.txt"));
    b.go(&test.site.url("/file/a%E2%80%AEtxt.b%20%20%20%20.txt"));
    wait("three downloads", || {
        let all = files(test);
        all.len() == 4 && all.iter().all(|n| n.ends_with(".txt"))
    });
    for name in files(test) {
        assert!(
            !name.contains('\u{202e}') && !name.to_lowercase().starts_with("con."),
            "unsafe name {name:?}"
        );
    }
    test.note(&format!("names: {:?}", files(test)));

    // A file that the page made, and a link that opens a tab only for a file.
    b.open(&test.site.url("/export"), "Page with an export");
    b.click_page(60, 60, Mouse::Left);
    b.wait_page("Exported");
    let export = test.downloads().join("export.txt");
    wait("the exported file", || export.is_file());
    assert_eq!(
        std::fs::read_to_string(&export).unwrap(),
        "made by the page"
    );
    assert!(mark(&export).contains("ZoneId=3"));
    b.open(&test.site.url("/files"), "Page with a file");
    b.click_page(60, 60, Mouse::Left);
    wait("the linked file", || {
        test.downloads().join("linked.txt").is_file()
    });
    b.wait_tabs(1);
    b.wait_page("Page with a file");

    b.click("downloads");
    b.wait_page("Downloads");
    wait_entry(&b, "report (1).txt", "98 KB from 127.0.0.1");
    test.picture(&b, "downloads");
    b.click_named("Remove from list report (1).txt");
    wait("one entry less", || entry(&b, "report (1).txt").is_none());
    assert!(file.is_file(), "removing an entry deleted the file");
    b.click_named("Clear list");
    wait("an empty list", || entry(&b, "export.txt").is_none());
    assert!(b.find("downloads").is_none());
    b.stop();

    // Private windows save files too, but no trace of their origin.
    let b = test.browser(&["--private"]);
    b.open(&test.site.url("/one"), "First rendered");
    b.go(&test.site.url("/file/private.txt"));
    let file = test.downloads().join("private.txt");
    wait("the private file", || file.is_file());
    let zone = mark(&file);
    assert!(zone.contains("ZoneId=3"));
    assert!(
        !zone.contains("127.0.0.1"),
        "a private download kept its address"
    );
    wait_idle(&b);
    b.stop();
    let state = test.state("test").unwrap_or_default().to_string();
    assert!(
        !state.contains("/file/"),
        "a download was saved in the profile"
    );
}

/// Progress, pause, resume, cancel and another try.
pub fn control(test: &Test) {
    if !test.can_download() {
        return;
    }
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    b.go(&test.site.url("/file/slow.bin"));
    b.click("downloads");
    b.wait_page("Downloads");
    wait_entry(&b, "slow.bin", "MB, about");
    test.picture(&b, "running");
    let found = files(test);
    assert!(
        found.len() == 1 && found[0].ends_with(".part"),
        "an incomplete file has its final name: {found:?}"
    );
    b.click_named("Pause slow.bin");
    wait_entry(&b, "slow.bin", "Paused");
    let before = entry(&b, "slow.bin");
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(entry(&b, "slow.bin"), before, "a paused download goes on");
    b.click_named("Resume slow.bin");
    wait_entry(&b, "slow.bin", "MB, about");
    b.click_named("Cancel slow.bin");
    wait_entry(&b, "slow.bin", "Cancelled");
    wait_names(test, &[]);

    // Chromium itself goes on after a lost connection.
    b.key(VK_1, CTRL);
    b.go(&test.site.url("/file/cut.bin"));
    b.click("downloads");
    b.wait_page("Downloads");
    wait_entry(&b, "cut.bin", "98 KB");
    // It gives up when that happens again and again. Then the user can try.
    b.key(VK_1, CTRL);
    b.go(&test.site.url("/file/broken.bin"));
    b.click("downloads");
    b.wait_page("Downloads");
    b.need_named("Retry broken.bin");
    test.note(&format!("{:?}", entry(&b, "broken.bin")));
    test.site.mend();
    b.click_named("Retry broken.bin");
    wait_entry(&b, "broken.bin", "98 KB");
    wait_names(test, &["broken.bin", "cut.bin"]);
    for name in files(test) {
        let data = std::fs::read(test.downloads().join(&name)).unwrap();
        let whole = data.iter().enumerate().all(|(i, &v)| v == (i % 251) as u8);
        assert!(data.len() == FILE_SIZE && whole, "{name} is damaged");
    }
    b.stop();
}

/// A program gets no usable name until the user keeps it.
pub fn danger(test: &Test) {
    if !test.can_download() {
        return;
    }
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    b.go(&test.site.url("/file/photo.jpg.exe"));
    b.click("downloads");
    b.wait_page("Downloads");
    wait_entry(&b, "photo.jpg.exe", "Can harm your computer");
    test.picture(&b, "danger");
    let found = files(test);
    assert!(
        found.len() == 1 && found[0].ends_with(".part"),
        "a program was saved without a decision: {found:?}"
    );
    b.click_named("Delete");
    wait_names(test, &[]);
    b.key(VK_1, CTRL);
    b.go(&test.site.url("/file/setup.exe"));
    b.click("downloads");
    b.wait_page("Downloads");
    b.click_named("Keep anyway");
    wait_names(test, &["setup.exe"]);
    assert!(mark(&test.downloads().join("setup.exe")).contains("ZoneId=3"));
    wait_idle(&b);
    b.stop();
}

/// The setting that asks for a place each time.
pub fn place(test: &Test) {
    if !test.can_download() {
        return;
    }
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    b.open("ferrum://settings", "Settings");
    b.write("search", "ask where");
    b.click_switch("Ask where to save");
    wait("the saved setting", || {
        test.state("test")
            .is_some_and(|s| s["settings"]["ask_download"] == true)
    });
    b.key(VK_1, CTRL);
    b.wait_page("First rendered");
    b.go(&test.site.url("/file/asked.txt"));
    b.choose_file("");
    wait_names(test, &[]);
    b.go(&test.site.url("/file/asked.txt"));
    let place = test.root.join("elsewhere.txt");
    b.choose_file(&place);
    wait("the file at the chosen place", || place.is_file());
    assert_eq!(std::fs::metadata(&place).unwrap().len(), FILE_SIZE as u64);
    assert!(mark(&place).contains("ZoneId=3"));
    wait_idle(&b);
    b.stop();
}

/// Downloads outlive their tab, and the browser does not end without asking.
pub fn leave(test: &Test) {
    if !test.can_download() {
        return;
    }
    let mut b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/ask"), "Now default");
    b.click_page(300, 400, Mouse::Left);
    super::asks::decide(&b, "Allow this time");
    b.wait_page("Answer granted");
    b.go(&test.site.url("/file/slow.bin"));
    b.need("downloads");
    b.click("new-tab");
    b.wait_page("New tab");
    b.click_tab("Answer granted", Mouse::Middle);
    b.wait_tabs(1);
    // The download goes on, but the visit of the site is over.
    b.open(&test.site.url("/ask"), "Now default");
    b.key(VK_J, CTRL);
    b.wait_page("Downloads");
    let first = entry(&b, "slow.bin").expect("the download is not in the list");
    wait("progress after the tab was closed", || {
        entry(&b, "slow.bin").is_some_and(|e| e != first && e.contains("about"))
    });
    b.close();
    b.answer(IDNO);
    assert!(!b.has_ended());
    wait_entry(&b, "slow.bin", "MB, about");
    b.close();
    b.answer(IDYES);
    b.wait_end();
    wait_names(test, &[]);
}
