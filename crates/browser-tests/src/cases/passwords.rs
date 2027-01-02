//! Saved passwords. Debug browsers get the answer of Windows Hello from the test. Release
//! browsers would really ask, so nothing here confirms anything in them. Copying is not
//! done either, because all desktops share the clipboard of whoever runs the tests.
use super::library::{files_with, files_with_any, has};
use crate::Test;
use crate::browser::{Browser, Mouse, PLAIN, wait};
use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const PASSWORD: &str = "synthetic-Pa55-keep";

/// Nobody can read the password from the field.
#[track_caller]
fn write_password(b: &Browser, text: &str) {
    let field = b.need("form.password");
    field.focus().unwrap();
    field.set_value(text).unwrap();
    let stars = "*".repeat(text.len());
    wait("the covered password", || b.value("form.password") == stars);
}

pub fn add(b: &Browser, site: &str, name: &str, password: &str) {
    b.click_named("Add…");
    b.write("form.address", site);
    b.write("form.name", name);
    write_password(b, password);
    b.click_named("Save");
}

/// Nothing that assistive technology can ask for has the text.
#[track_caller]
fn unread(b: &Browser, text: &str) {
    for e in b.elements() {
        let value = e.value().unwrap_or_default();
        assert!(!e.name.contains(text) && !value.contains(text));
    }
}

/// Whether an account can be added.
fn offers(b: &Browser) -> bool {
    b.elements().iter().any(|e| e.name == "Add…")
}

fn open(b: &Browser) {
    b.open("ferrum://passwords", "Passwords");
    b.need_named("Add…");
}

/// The way of an account through the browser, and that its password is never in a file.
pub fn keep(test: &Test) {
    let Some(b) = test.verified("allow") else {
        return;
    };
    b.key(VK_F10, PLAIN);
    b.click_named("Passwords");
    b.wait_page("Passwords");
    b.need_named("No passwords are saved yet. Add one, or import a file from another browser.");
    add(&b, "vault-site.test/sign-in", "synthetic-user", PASSWORD);
    b.need_named("Saved.");
    let row = b.need_named("vault-site.test, synthetic-user");
    unread(&b, PASSWORD);

    // The same account twice is refused, and what was typed stays.
    add(&b, "https://vault-site.test", "synthetic-user", "other");
    b.need_named("There already is a password for this user name at this site.");
    assert_eq!(b.value("form.password"), "*****");
    b.click_named("Cancel");

    b.press(&row, Mouse::Left);
    b.click_named("Show password");
    b.need("password.card");
    unread(&b, PASSWORD);
    test.picture(&b, "shown");
    b.key(VK_T, crate::browser::CTRL);
    b.wait_page("New tab");
    b.open("ferrum://passwords", "Passwords");
    b.need_named("vault-site.test, synthetic-user");
    assert!(b.find("password.card").is_none(), "it is still visible");

    // Another name keeps the password. Only the list of the vault knows both.
    b.need_named("vault-site.test, synthetic-user")
        .focus()
        .unwrap();
    b.key(VK_F2, PLAIN);
    b.write("form.name", "renamed-user");
    b.click_named("Save");
    b.need_named("vault-site.test, renamed-user");

    b.click_named("Add…");
    b.click_named("Generate");
    wait("a generated password", || {
        b.value("form.password") == "*".repeat(20)
    });
    b.write("form.address", "second-site.test");
    b.click_named("Save");
    b.need_named("second-site.test, No user name");
    b.stop();

    let secrets = [PASSWORD, "vault-site", "synthetic-user", "renamed-user"];
    assert_eq!(files_with_any(&test.root, &secrets), [""; 0]);
    let state = test.state("test").expect("no saved state").to_string();
    assert!(
        state.contains("ferrum://passwords"),
        "the page was not kept"
    );

    let b = test.verified("allow").unwrap();
    open(&b);
    b.need_named("second-site.test, No user name");
    b.need_named("vault-site.test, renamed-user")
        .focus()
        .unwrap();
    b.key(VK_DELETE, PLAIN);
    b.need_named("renamed-user at vault-site.test");
    b.click_named("Delete");
    b.need_named("Deleted.");
    assert!(
        !b.elements()
            .iter()
            .any(|e| e.name.starts_with("vault-site")),
        "the account is still there"
    );
    b.stop();
}

/// Without a confirmation by Windows nothing is written or shown, and the answer says why.
pub fn refused(test: &Test) {
    without_consent(
        test,
        "cancel",
        "Windows did not confirm that it is you. Nothing was done.",
    );
}

/// The same on a computer without Windows Hello.
pub fn missing(test: &Test) {
    without_consent(
        test,
        "missing",
        "This needs Windows Hello, which is not set up or not available. You find it in \
         the Windows settings under Accounts, Sign-in options.",
    );
}

fn without_consent(test: &Test, answer: &str, text: &str) {
    let Some(b) = test.verified("allow") else {
        return;
    };
    open(&b);
    add(&b, "vault-site.test", "synthetic-user", PASSWORD);
    b.need_named("vault-site.test, synthetic-user");
    b.stop();
    let file = test.root.join("Ferrum/Profiles/test/vault.bin");
    let before = fs::read(&file).unwrap();
    let b = test.verified(answer).unwrap();
    open(&b);
    for action in ["Show password", "Copy password"] {
        b.need_named("vault-site.test, synthetic-user")
            .focus()
            .unwrap();
        b.key(VK_RETURN, PLAIN);
        b.click_named(action);
        b.need_named(text);
        assert!(b.find("password.card").is_none());
    }
    b.need_named("vault-site.test, synthetic-user")
        .focus()
        .unwrap();
    b.key(VK_DELETE, PLAIN);
    b.click_named("Delete");
    b.need_named(text);
    b.need_named("vault-site.test, synthetic-user");
    add(&b, "other-site.test", "a", PASSWORD);
    b.need_named(text);
    assert_eq!(b.value("form.password"), "*".repeat(PASSWORD.len()));
    b.click_named("Cancel");
    b.stop();
    assert!(fs::read(&file).unwrap() == before, "the vault changed");
}

/// An export of another browser: only after consent, and the file stays as it is.
pub fn import(test: &Test) {
    let export = test.root.join("synthetic export.csv");
    let text = format!(
        "name,url,username,password,note\r\n\
         one,https://one.test/login,a,{PASSWORD}-1,\r\n\
         two,https://two.test/,\"b, c\",{PASSWORD}-2,\r\n\
         same,https://one.test/other,a,{PASSWORD}-1,\r\n\
         newer,https://one.test/,a,{PASSWORD}-3,\r\n\
         plain,http://plain.test/,d,{PASSWORD}-4,\r\n"
    );
    fs::write(&export, &text).unwrap();
    let Some(b) = test.verified("allow") else {
        return;
    };
    // From the form for bookmarks and history.
    b.open("ferrum://bookmarks", "Bookmarks");
    b.click_named("Import…");
    b.click_named("Passwords…");
    b.wait_page("Passwords");
    b.click_named("Choose file…");
    b.need_named("Confirm first that you will delete the file.");
    test.picture(&b, "consent");
    b.click_switch("I will delete the file myself");
    b.click_named("Choose file…");
    b.choose_file("");
    b.need_named("No file was chosen.");

    let choose = || {
        b.click_named("Import…");
        b.click_switch("I will delete the file myself");
        b.click_named("Choose file…");
        b.choose_file(&export);
    };
    choose();
    b.need_named(
        "Imported 2 passwords. 1 already here. 1 skipped, for example without https. \
         1 password not imported, because another password is saved for the same account. \
         Compare them before you delete the file, which still holds all of them in clear text.",
    );
    b.need_named("two.test, b, c");
    unread(&b, PASSWORD);
    test.picture(&b, "imported");
    choose();
    b.need_named(
        "No new passwords were imported. 3 already here. 1 skipped, for example without \
         https. 1 password not imported, because another password is saved for the same account. \
         Compare them before you delete the file, which still holds all of them in clear text.",
    );
    fs::write(&export, "name,secret\r\na,b\r\n").unwrap();
    choose();
    b.need_named(
        "This file is not a password export that Ferrum understands. Nothing was imported.",
    );
    fs::write(&export, &text).unwrap();
    b.stop();
    assert_eq!(fs::read_to_string(&export).unwrap(), text);
    assert_eq!(files_with(&test.root.join("Ferrum"), PASSWORD), [""; 0]);
}

/// Web pages and private windows have no way to the vault, and a broken one is left alone.
/// Nothing here asks Windows, so it also runs with release browsers.
pub fn closed(test: &Test) {
    let folder = test.root.join("Ferrum/Profiles/test");
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/to-passwords"), "Read nothing");
    std::thread::sleep(std::time::Duration::from_millis(300));
    b.wait_address("/to-passwords");
    assert_eq!(b.tabs().len(), 1, "a page opened another tab");
    assert!(!folder.join("vault.lock").exists(), "the vault was opened");
    // It opens with its page and closes with it.
    open(&b);
    let lock = folder.join("vault.lock");
    let held = || {
        OpenOptions::new()
            .read(true)
            .open(&lock)
            .is_ok_and(|f| f.try_lock().is_err())
    };
    assert!(held());
    b.open(&test.site.url("/one"), "First rendered");
    wait("the vault to close", || !held());

    // The form refuses what the vault would refuse, before Windows asks.
    open(&b);
    b.click_named("Add…");
    b.write("form.address", "http://plain.test");
    write_password(&b, PASSWORD);
    b.click_named("Save");
    b.need_named("Passwords are only kept for sites with https.");
    unread(&b, PASSWORD);
    b.click_named("Cancel");
    b.stop();
    assert_eq!(files_with(&test.root, PASSWORD), [""; 0]);

    // Another process has it.
    let other = OpenOptions::new()
        .write(true)
        .share_mode(7)
        .open(&lock)
        .unwrap();
    other.lock().unwrap();
    let b = test.browser(&["--profile", "test"]);
    b.open("ferrum://passwords", "Passwords");
    b.need_named("Another window of Ferrum uses the saved passwords. Close it first.");
    drop(other);
    b.click_named("Try again");
    b.need_named("No passwords are saved yet. Add one, or import a file from another browser.");
    b.open("ferrum://settings", "Settings");
    fs::write(folder.join("vault.bin"), b"damaged").unwrap();
    b.open("ferrum://passwords", "Passwords");
    wait("the reason", || {
        b.elements().iter().any(|e| {
            e.name
                .starts_with("Windows cannot decrypt the saved passwords.")
        })
    });
    assert!(!offers(&b));
    b.stop();
    assert_eq!(fs::read(folder.join("vault.bin")).unwrap(), b"damaged");

    let b = test.browser(&["--private"]);
    b.open("ferrum://passwords", "Passwords");
    b.need_named("Saved passwords are not available in a private window.");
    assert!(!offers(&b) && b.find("search").is_none());
    b.stop();
}

/// The answers of these tests cannot be given to a browser that people use.
pub fn release(test: &Test) {
    let library = test.exe.with_file_name("ferrum.dll");
    let bytes = fs::read(&library).expect("no library beside the browser");
    let has = |text: &str| has(&bytes, text);
    // The search finds what has to be there, so finding nothing means something.
    assert!(has("Show one saved password in Ferrum"), "no vault");
    assert_eq!(has("FERRUM_TEST_"), test.is_debug());
    assert_eq!(has("FERRUM_TEST_VERIFIER"), test.is_debug());
}
