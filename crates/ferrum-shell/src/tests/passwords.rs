//! Saved passwords: what the page offers, and where a password never appears.
use super::*;
use crate::app::DIALOG;
use crate::form::{F2, FORM};
use crate::menu::Dialog;
use crate::pages::library::row;
use crate::pages::passwords::HIDE;
use ferrum_contract::{Login, Logins, Note, PasswordAction, Passwords};

const PASSWORD: &str = "synthetic-Pa55";

fn field(i: u64) -> Id {
    FORM.with(i + 10)
}

fn logins() -> Arc<[Login]> {
    [
        ("https://www.zinc.test", "ore"),
        ("https://iron.test", "smith"),
        ("https://iron.test:8443", ""),
        ("https://iron.test", "anvil"),
    ]
    .into_iter()
    .zip(1..)
    .map(|((site, name), id)| Login {
        id,
        site: site.into(),
        name: name.into(),
    })
    .collect()
}

pub fn vault() -> Snapshot {
    let mut view = four();
    view.tabs[1] = own(2, Page::Passwords, "Passwords");
    view.passwords = Passwords {
        list: Logins::Open(logins()),
        ..Passwords::default()
    };
    view
}

fn bench() -> Bench {
    let mut b = Bench::new(vault());
    b.activate();
    b.rt.with(|app, cx| app.focus_content(cx));
    b.settle();
    b
}

fn spoken(b: &Bench) -> String {
    format!("{:?}", b.rt.access_tree("Ferrum"))
}

fn send(action: PasswordAction) -> [Command; 1] {
    [Command::Passwords(action)]
}

fn reveal(b: &mut Bench) {
    b.rt.with(|app, cx| app.show_password(2, PASSWORD, cx));
    b.settle();
    assert!(b.has(HIDE) && b.focused() == HIDE);
}

/// Whether the main menu leads to the page.
fn offered(b: &mut Bench) -> bool {
    b.key(Key::plain(vk::F10));
    let menu = b.rt.app.menu.as_ref().expect("no menu");
    menu.items
        .iter()
        .any(|i| matches!(i, crate::menu::Item::Entry { label, .. } if label == "Passwords"))
}

#[test]
fn accounts_are_sorted_and_found_and_every_action_has_a_key() {
    let mut b = bench();
    assert_eq!(b.focused(), SEARCH);
    b.key(Key::plain(vk::TAB));
    assert_eq!(b.focused(), row(0));
    b.key(Key::plain(vk::DOWN));
    b.key(Key::plain(vk::DOWN));
    b.key(Key::plain(b'C'.into()).ctrl());
    assert_eq!(b.take(), send(PasswordAction::Copy(3)), "sorted by site");

    // Enter opens the menu, and its first entry shows the password.
    b.key(Key::plain(vk::RETURN));
    assert!(b.rt.app.menu.is_some());
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), send(PasswordAction::Show(3)));

    b.click(SEARCH);
    b.write("IRON smi");
    assert!(b.has(row(0)) && !b.has(row(1)));
    b.key(Key::plain(vk::TAB));
    b.key(Key::plain(vk::TAB));
    b.key(Key::plain(F2));
    assert!(b.rt.app.login_form());
    b.key(Key::plain(vk::ESCAPE));
    b.click(SEARCH);
    b.key(Key::plain(vk::TAB));
    b.key(Key::plain(vk::TAB));
    b.key(Key::plain(vk::DELETE));
    assert_eq!(b.rt.app.dialog, Some(Dialog::DeleteLogin(2)));
    assert!(spoken(&b).contains("smith at iron.test"));
    assert!(b.take().is_empty(), "nothing is deleted without a question");
    b.click(DIALOG.with(2));
    assert_eq!(b.take(), send(PasswordAction::Delete(2)));
}

#[test]
fn nothing_starts_while_windows_asks() {
    let mut b = bench();
    b.show(|v| v.passwords.waiting = true);
    assert!(!b.has(Id::new("password.add")) && !b.has(Id::new("import")));
    b.key(Key::plain(vk::TAB));
    for key in [Key::plain(vk::DELETE), Key::plain(F2)] {
        b.key(key);
    }
    b.key(Key::plain(b'C'.into()).ctrl());
    b.key(Key::plain(vk::RETURN));
    b.key(Key::plain(vk::RETURN));
    assert!(b.take().is_empty());
    assert!(b.rt.app.form.is_none() && b.rt.app.dialog.is_none());
}

#[test]
fn a_visible_password_is_not_read_out_and_goes_away() {
    let mut b = bench();
    reveal(&mut b);
    let text = spoken(&b);
    assert!(text.contains("not read out") && !text.contains(PASSWORD));
    b.wait(19_000);
    assert!(b.has(HIDE));
    b.wait(1_500);
    assert!(!b.has(HIDE), "it stays after its time");

    type Act = fn(&mut Bench);
    let gone: [(&str, Act); 6] = [
        ("Escape", |b| b.key(Key::plain(vk::ESCAPE))),
        ("its button", |b| b.click(HIDE)),
        ("another window", |b| {
            b.rt.keyboard(false, false);
            b.settle();
            b.rt.keyboard(true, false);
            b.settle();
        }),
        ("another tab", |b| b.show(|v| v.active = TabId(1))),
        ("another page", |b| {
            b.show(|v| v.tabs[1] = own(2, Page::History, "History"));
        }),
        ("a closed vault", |b| {
            b.show(|v| v.passwords.list = Logins::Opening);
        }),
    ];
    for (name, act) in gone {
        let mut b = bench();
        reveal(&mut b);
        act(&mut b);
        assert!(!b.has(HIDE) && b.rt.app.shown.is_none(), "{name}");
    }

    // An earlier timer does not take a later password away.
    let mut b = bench();
    reveal(&mut b);
    b.wait(15_000);
    reveal(&mut b);
    b.wait(6_000);
    assert!(b.has(HIDE));

    // While another program has the keyboard it waits, and its time runs.
    let mut b = bench();
    b.rt.keyboard(false, false);
    b.rt.with(|app, cx| app.show_password(2, PASSWORD, cx));
    b.settle();
    assert!(!b.has(HIDE));
    b.rt.keyboard(true, false);
    b.settle();
    assert!(b.has(HIDE) && b.focused() == HIDE);
    for late in [true, false] {
        let mut b = bench();
        b.rt.keyboard(false, false);
        b.rt.with(|app, cx| app.show_password(2, PASSWORD, cx));
        b.settle();
        if late {
            b.wait(21_000);
        } else {
            b.show(|v| v.active = TabId(1));
            b.show(|v| v.active = TabId(2));
        }
        b.rt.keyboard(true, false);
        b.settle();
        assert!(!b.has(HIDE) && b.rt.app.late.is_none());
    }

    // An answer that comes too late is not shown anywhere.
    let mut b = bench();
    b.show(|v| v.active = TabId(1));
    b.rt.with(|app, cx| app.show_password(2, PASSWORD, cx));
    assert!(b.rt.app.shown.is_none());
}

#[test]
fn an_account_is_saved_without_its_password_in_the_command() {
    let mut b = bench();
    b.click(Id::new("password.add"));
    assert!(!b.rt.app.has_typed_form());
    b.write("http://iron.test");
    assert!(b.rt.app.has_typed_form());
    b.key(Key::plain(vk::RETURN));
    assert!(spoken(&b).contains("sites with https"));
    b.key(Key::plain(b'A'.into()).ctrl());
    b.write("iron.test/sign-in");
    b.click(field(1));
    b.write("smelter");
    b.key(Key::plain(vk::RETURN));
    assert!(spoken(&b).contains("Enter a password or generate one."));
    assert!(b.take().is_empty());
    b.click(field(2));
    b.write(PASSWORD);
    let text = spoken(&b);
    assert!(text.contains("PasswordInput") && !text.contains(PASSWORD));
    assert!(text.contains(&"*".repeat(PASSWORD.len())));
    // Somewhere else the user looks up the rest. What is typed stays, still covered.
    b.rt.keyboard(false, false);
    b.settle();
    b.rt.keyboard(true, false);
    b.settle();
    assert_eq!(b.focused(), field(2));
    // The click that brings the window back can land beside the form.
    b.rt.dismiss_all();
    b.settle();
    assert_eq!(b.rt.app.typed_password(str::len), Some(PASSWORD.len()));
    b.click(field(2));
    b.key(Key::plain(vk::RETURN));
    let sent = b.take();
    assert_eq!(
        sent,
        send(PasswordAction::Save {
            id: None,
            site: "https://iron.test/sign-in".into(),
            name: "smelter".into(),
        })
    );
    assert!(!format!("{sent:?}").contains("iron"));
    assert_eq!(
        b.rt.app.typed_password(str::to_owned).as_deref(),
        Some(PASSWORD)
    );

    // Windows asks in a window of its own. The form waits and sends nothing twice.
    b.show(|v| v.passwords.waiting = true);
    b.rt.keyboard(false, false);
    b.settle();
    b.key(Key::plain(vk::RETURN));
    assert!(b.take().is_empty() && b.rt.app.login_form());
    let answer = |b: &mut Bench, done, text: &str| {
        b.show(|v| {
            v.passwords.waiting = false;
            v.passwords.finished += 1;
            v.passwords.note = Some(Note {
                done,
                text: text.into(),
            });
        });
    };
    answer(&mut b, false, "Not you.");
    assert!(spoken(&b).contains("Not you."));
    assert_eq!(
        b.rt.app.typed_password(str::len),
        Some(PASSWORD.len()),
        "a refusal takes the input away"
    );
    b.rt.keyboard(true, false);
    b.settle();
    b.click(FORM.with(2));
    assert_eq!(b.take().len(), 1);
    answer(&mut b, true, "Saved.");
    assert!(b.rt.app.form.is_none());
    assert_eq!(b.rt.app.typed_password(str::len), None);
}

#[test]
fn an_edited_account_can_keep_its_password_or_get_a_random_one() {
    let mut b = bench();
    b.key(Key::plain(vk::TAB));
    b.key(Key::plain(F2));
    b.key(Key::plain(vk::RETURN));
    assert!(matches!(
        &b.take()[..],
        [Command::Passwords(PasswordAction::Save { id: Some(4), .. })]
    ));
    assert_eq!(b.rt.app.typed_password(str::len), Some(0));
    b.key(Key::plain(vk::ESCAPE));

    b.click(Id::new("password.add"));
    b.click(FORM.with(6));
    assert_eq!(b.take(), send(PasswordAction::Generate));
    b.rt.with(|app, _| app.fill_password(PASSWORD));
    b.settle();
    assert!(spoken(&b).contains("new random password"));
    assert!(!spoken(&b).contains(PASSWORD));
    assert_eq!(
        b.rt.app.typed_password(str::to_owned).as_deref(),
        Some(PASSWORD)
    );
}

#[test]
fn an_import_of_passwords_needs_consent() {
    let mut b = bench();
    b.click(Id::new("import"));
    assert!(spoken(&b).contains("clear text"));
    b.click(FORM.with(2));
    assert!(b.take().is_empty() && b.rt.app.form.is_some());
    b.click(FORM.with(50));
    b.click(FORM.with(2));
    assert_eq!(b.take(), send(PasswordAction::Import));
    assert!(b.rt.app.form.is_none());

    // The form for bookmarks and history leads there.
    let mut b = Bench::new(four());
    b.activate();
    b.rt.with(|_, cx| cx.send(Msg::Import));
    b.settle();
    b.click(FORM.with(5));
    assert_eq!(b.take(), [Command::Open(Page::Passwords)]);
    b.show(|v| *v = vault());
    assert!(spoken(&b).contains("I will delete the file myself"));
}

#[test]
fn a_vault_that_does_not_open_says_why_and_a_private_window_has_none() {
    let mut b = bench();
    b.show(|v| v.passwords.list = Logins::Failed("The reason."));
    assert!(spoken(&b).contains("The reason."));
    b.click(Id::new("password.again"));
    assert_eq!(b.take(), send(PasswordAction::Open));

    let mut view = vault();
    view.private = true;
    view.passwords = Passwords::default();
    let mut b = Bench::new(view);
    b.activate();
    b.rt.with(|app, cx| app.focus_content(cx));
    b.settle();
    assert!(spoken(&b).contains("not available in a private window"));
    assert!(!b.has(SEARCH) && !b.has(Id::new("password.add")));
    assert!(!offered(&mut b));
    assert!(offered(&mut bench()));
}
