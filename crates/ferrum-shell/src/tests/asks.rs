//! Questions of pages, the sign before the address, and sound.
use super::*;
use crate::menu::Item;
use crate::siteinfo::SITE;
use ferrum_contract::{Access, Answer, Asked, Grant, Permission, Question, Secret};

const QUESTION: Id = Id::new("question");
const FIRST: Id = Id::new("question.first");
const SECOND: Id = Id::new("question.second");

fn ask(v: &mut Snapshot, id: u64, kind: Asked) {
    v.tabs[1].question = Some(Arc::new(Question {
        id,
        site: "https://a.test".into(),
        kind,
    }));
}

fn permission(keep: bool) -> Asked {
    Asked::Permissions {
        wants: vec![Permission::Camera, Permission::Microphone],
        keep,
    }
}

#[test]
fn a_permission_takes_no_keys_and_waits_a_moment() {
    let mut b = Bench::new(four());
    b.activate();
    b.click(ADDRESS_BOX);
    b.show(|v| ask(v, 5, permission(true)));
    assert_eq!(b.focused(), ADDRESS);
    b.click(QUESTION.with(3));
    assert_eq!(b.take(), [], "a click that was meant for something else");
    b.wait(600);
    b.click(QUESTION.with(3));
    assert_eq!(b.take(), [Command::Answer(5, Answer::AllowAlways)]);
    b.click(QUESTION.with(3));
    assert_eq!(b.take(), [], "one click is one answer");

    // The next question starts over, and closing it always works.
    b.show(|v| ask(v, 6, permission(true)));
    b.click(QUESTION.with(1));
    assert_eq!(b.take(), []);
    b.click(QUESTION.with(5));
    assert_eq!(b.take(), [Command::Answer(6, Answer::No)]);

    // Only for the tab in front.
    b.show(|v| v.active = TabId(1));
    assert!(!b.has(QUESTION.with(1)));
}

#[test]
fn nothing_offers_to_remember_what_is_not_remembered() {
    let mut view = four();
    view.private = true;
    let mut b = Bench::new(view);
    b.show(|v| ask(v, 1, permission(true)));
    assert!(b.has(QUESTION.with(2)) && !b.has(QUESTION.with(3)));
    let mut b = Bench::new(four());
    b.show(|v| ask(v, 1, permission(false)));
    assert!(b.has(QUESTION.with(2)) && !b.has(QUESTION.with(3)));
    b.wait(600);
    b.click(QUESTION.with(1));
    assert_eq!(b.take(), [Command::Answer(1, Answer::No)]);
}

#[test]
fn messages_are_answered_with_keys() {
    let text = || "Sure?".to_owned();
    let mut b = Bench::new(four());
    b.activate();
    b.show(|v| {
        let kind = Asked::Alert {
            text: text(),
            again: false,
        };
        ask(v, 1, kind);
    });
    assert_eq!(b.focused(), QUESTION.with(1));
    assert!(!b.has(QUESTION.with(3)));
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::Answer(1, Answer::Yes)]);

    b.show(|v| {
        let kind = Asked::Confirm {
            text: text(),
            again: true,
        };
        ask(v, 2, kind);
    });
    b.key(Key::plain(vk::ESCAPE));
    assert_eq!(b.take(), [Command::Answer(2, Answer::No)]);

    b.show(|v| {
        let kind = Asked::Prompt {
            text: text(),
            preset: "iron".into(),
            again: true,
        };
        ask(v, 3, kind);
    });
    assert_eq!(b.focused(), FIRST);
    b.write("rust");
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::Answer(3, Answer::Text("rust".into()))]);

    b.show(|v| {
        let kind = Asked::Alert {
            text: text(),
            again: true,
        };
        ask(v, 4, kind);
    });
    b.click(QUESTION.with(3));
    assert_eq!(b.take(), [Command::Answer(4, Answer::Silence)]);

    // Return keeps the changes on the page.
    b.show(|v| ask(v, 5, Asked::Leave));
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::Answer(5, Answer::No)]);
}

#[test]
fn an_address_that_is_typed_is_not_interrupted() {
    let mut b = Bench::new(four());
    b.activate();
    b.click(ADDRESS_BOX);
    b.write("iron");
    b.show(|v| ask(v, 1, Asked::Leave));
    assert_eq!(b.focused(), ADDRESS);
}

#[test]
fn a_password_is_sent_but_never_shown() {
    let mut b = Bench::new(four());
    b.activate();
    let kind = Asked::Login {
        proxy: false,
        encrypted: true,
    };
    b.show(|v| ask(v, 1, kind));
    b.write("me");
    b.key(Key::plain(vk::TAB));
    assert_eq!(b.focused(), SECOND);
    b.write("pä€𝄞 x");
    b.key(Key::plain(vk::LEFT));
    b.key(Key::plain(vk::BACK));
    let editor = b.rt.app.question_editor(SECOND).unwrap();
    assert_eq!(editor.text(), "pä€𝄞x");
    let (shown, _, caret) = editor.shown();
    assert!(!shown.contains(['p', 'ä', '€', 'x']), "{shown}");
    assert_eq!((shown.len(), caret), (editor.text().len(), 10));
    editor.select_all();
    assert_eq!(editor.selected(), "");
    let tree = format!("{:?}", b.rt.access_tree("Ferrum"));
    assert!(tree.contains("me") && !tree.contains("pä€"));
    b.key(Key::plain(vk::RETURN));
    let login = Answer::Login {
        name: "me".into(),
        password: Secret("pä€𝄞x".into()),
    };
    assert_eq!(b.take(), [Command::Answer(1, login)]);
    assert_eq!(b.rt.app.question_editor(SECOND).unwrap().text(), "");
}

#[test]
fn the_sign_before_the_address_lists_decisions() {
    let mut b = Bench::new(four());
    let grant = |permission, access| Grant { permission, access };
    b.show(|v| {
        v.tabs[1].grants = Arc::new([
            grant(Permission::Camera, Access::AllowedNow),
            grant(Permission::Location, Access::Blocked),
        ]);
    });
    b.click(SITE);
    let menu = b.rt.app.menu.as_ref().unwrap();
    let labels: Vec<&str> = menu
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Entry { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        labels,
        [
            "www.rust-lang.org",
            "The connection is encrypted",
            "Camera: allowed this time. Ask again",
            "Location: blocked. Ask again",
            "Ask again for everything",
            "Clear cookies and data of this site",
        ]
    );
    b.click(MENU.with(5));
    assert!(
        b.take()
            .contains(&Command::ResetPermission(Some(Permission::Location)))
    );
}

#[test]
fn a_tab_with_sound_is_muted_with_one_click() {
    let mut view = four();
    view.tabs[2].audible = true;
    let mut b = Bench::new(view);
    let button = tabs::id(TabId(3)).with(3);
    b.click(button);
    assert_eq!(b.take(), [Command::ToggleMute(TabId(3))]);
    b.show(|v| {
        v.tabs[2].muted = true;
        v.tabs[2].audible = false;
    });
    assert!(b.has(button));
}
