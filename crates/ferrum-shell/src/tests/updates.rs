//! What the settings, the toolbar and the menu say about updates.
use super::*;
use crate::menu::Item;
use crate::pages::settings::Control;
use ferrum_contract::{Update, UpdateAction, UpdateState};

fn with(state: UpdateState) -> Snapshot {
    let mut view = four();
    view.tabs[1] = own(2, Page::Settings, "Settings");
    view.update = Update {
        engine: "158.0.8127.108".into(),
        state,
        automatic: true,
    };
    view
}

#[test]
fn every_state_says_something_and_offers_only_what_works() {
    use UpdateState::*;
    let version = || "0.2.0".to_owned();
    let check = Command::Update(UpdateAction::Check);
    let restart = Command::Update(UpdateAction::Restart);
    for (state, offer, switch) in [
        (NotInstalled, None, false),
        (NoKey, None, false),
        (Private, None, false),
        (Unknown, Some(&check), true),
        (Checking, None, true),
        (Current, Some(&check), true),
        (
            Downloading {
                version: version(),
                percent: 42,
            },
            None,
            true,
        ),
        (Preparing(version()), None, true),
        (Waiting, Some(&check), true),
        (Ready(version()), Some(&restart), true),
        (Failed("Because.".into()), Some(&check), true),
    ] {
        let b = Bench::new(with(state.clone()));
        let rows = b.rt.app.update_rows();
        assert!(!rows[0].detail.is_empty());
        let sent = match &rows[0].control {
            Control::Button(_, Msg::Do(command)) => Some(command),
            _ => None,
        };
        assert_eq!(sent, offer, "{state:?}");
        assert_eq!(b.rt.app.view.update.can_check(), offer == Some(&check));
        let has = rows
            .iter()
            .any(|r| matches!(r.control, Control::Switch(..)));
        assert_eq!(has, switch, "{state:?}");
    }
}

#[test]
fn a_waiting_version_is_offered_in_the_toolbar_and_the_menu() {
    let button = Id::new("update");
    let offers = |b: &mut Bench| {
        let menu = b.rt.with(|app, cx| app.app_menu(cx));
        let is = |i: &Item| matches!(i, Item::Entry { label, .. } if label == "Restart to update");
        menu.items.iter().any(is)
    };
    let mut b = Bench::new(with(UpdateState::Current));
    assert!(!b.has(button) && !offers(&mut b));
    let mut b = Bench::new(with(UpdateState::Ready("0.2.0".into())));
    b.activate();
    assert!(offers(&mut b));
    b.click(button);
    assert_eq!(b.take(), [Command::Update(UpdateAction::Restart)]);
}
