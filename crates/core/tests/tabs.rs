use ferrum_contract::{Command::*, Layout, Lifecycle::*, Page, Settings, TabId, Theme};
use ferrum_core::{
    navigation::WebUrl,
    profile::{MAX_TABS, ProfileData},
    tabs::{Direction, Effect, Tabs},
};

fn profile() -> Tabs {
    Tabs::new("primary".into(), false, ProfileData::default())
}

fn visit(tabs: &mut Tabs, address: &str, get: bool) -> TabId {
    let id = tabs.active();
    let Effect::Navigate(url) = tabs.dispatch(Submit(address.into())) else {
        panic!("submit rejected")
    };
    tabs.loading(id, true, false, false);
    tabs.committed(id, url, get);
    tabs.loaded(id, get);
    tabs.loading(id, false, false, false);
    id
}

#[test]
fn pin_moves_preserve_identity_and_partition() {
    let mut t = profile();
    let a = t.active();
    t.dispatch(NewTab);
    let b = t.active();
    t.dispatch(NewTab);
    let c = t.active();
    t.dispatch(TogglePin(b));
    t.dispatch(Move(b, usize::MAX));
    t.dispatch(Move(c, 0));
    let ids = |t: &Tabs| t.snapshot().tabs.iter().map(|t| t.id).collect::<Vec<_>>();
    assert_eq!(ids(&t), [b, c, a]);
    t.dispatch(TogglePin(a));
    t.dispatch(Move(a, 0));
    assert_eq!(ids(&t), [a, b, c]);
    t.dispatch(TogglePin(a));
    assert_eq!(ids(&t), [b, a, c]);
    assert_eq!(t.active(), c);
    t.dispatch(SelectIndex(0));
    t.dispatch(Cycle(-1));
    assert_eq!(t.active(), c);
    t.dispatch(Select(TabId(u64::MAX)));
    t.close_confirmed(TabId(u64::MAX));
    assert_eq!(ids(&t), [b, a, c]);
}

#[test]
fn close_is_two_phase_reopen_has_a_fresh_identity() {
    let mut t = profile();
    let a = visit(&mut t, "https://a.test/", true);
    assert!(matches!(t.dispatch(CloseActive), Effect::Close(id) if id == a));
    assert_eq!(t.active(), a);
    t.close_confirmed(a);
    assert_eq!(t.snapshot().selected().unwrap().page, Page::NewTab);
    t.dispatch(Reopen);
    assert_ne!(t.active(), a);
    assert_eq!(t.snapshot().selected().unwrap().url, "https://a.test/");
    t.title(a, "stale");
    t.committed(a, WebUrl::parse("https://old.test").unwrap(), true);
    assert_eq!(t.snapshot().selected().unwrap().url, "https://a.test/");
}

#[test]
fn hidden_tabs_are_live_until_close_confirmation() {
    let mut t = profile();
    let a = visit(&mut t, "one.test", true);
    assert!(!t.can_discard(a));
    t.dispatch(NewTab);
    assert_eq!(t.tab(a).unwrap().lifecycle, Background);
    t.dispatch(TogglePin(a));
    assert!(!t.can_discard(a));
    t.dispatch(TogglePin(a));
    t.loading(a, true, false, false);
    assert!(!t.can_discard(a));
    t.loading(a, false, false, false);
    assert!(matches!(t.dispatch(Discard(a)), Effect::ConfirmDiscard(id) if id == a));
    assert_eq!(t.tab(a).unwrap().lifecycle, Background);
    t.discard_confirmed(a);
    assert_eq!(t.tab(a).unwrap().lifecycle, Discarded);
    t.dispatch(Select(a));
    assert_eq!(t.tab(a).unwrap().lifecycle, Restoring);
    t.dispatch(NewTab);
    t.loading(a, false, false, false);
    assert_eq!(t.tab(a).unwrap().lifecycle, Background);
}

#[test]
fn private_windows_do_not_ingest_or_persist_profile_data() {
    let mut source = profile();
    visit(&mut source, "original.test", true);
    source.dispatch(ToggleBookmark);
    let mut t = Tabs::new("private".into(), true, source.take_save().unwrap());
    assert_eq!(t.snapshot().selected().unwrap().page, Page::NewTab);
    assert!(t.snapshot().bookmarks.is_empty());
    visit(&mut t, "https://private.test", true);
    t.dispatch(ToggleBookmark);
    t.dispatch(ToggleLayout);
    assert!(t.snapshot().history.is_empty());
    assert!(t.take_save().is_none());
}

#[test]
fn post_entries_cannot_replay_or_be_discarded() {
    let mut t = profile();
    let id = visit(&mut t, "https://store.test/submit", false);
    t.dispatch(NewTab);
    assert!(!t.can_discard(id));
    assert!(matches!(t.dispatch(Duplicate(id)), Effect::None));
    let data = t.take_save().unwrap();
    assert!(data.tabs[0].url.is_empty());
    assert!(data.history.is_empty());
    t.close_confirmed(id);
    assert!(!t.snapshot().can_reopen);
}

#[test]
fn live_travel_prefers_chromium_and_restored_travel_keeps_direction() {
    let mut t = profile();
    let id = visit(&mut t, "a.test", true);
    visit(&mut t, "b.test", true);
    visit(&mut t, "c.test", true);
    t.loading(id, false, true, false);
    assert!(matches!(t.dispatch(Back), Effect::Travel(Direction::Back)));
    t.committed(id, WebUrl::parse("https://b.test").unwrap(), true);
    t.loading(id, false, true, true);
    t.dispatch(NewTab);
    t.discard_confirmed(id);
    t.dispatch(Select(id));
    t.loading(id, false, false, false);
    for (command, target) in [
        (Back, "https://a.test/"),
        (Forward, "https://b.test/"),
        (Forward, "https://c.test/"),
    ] {
        let Effect::Navigate(url) = t.dispatch(command) else {
            panic!("expected GET fallback")
        };
        assert_eq!(url.as_str(), target);
        t.committed(id, url, true);
        t.loading(id, false, true, false);
    }
    assert!(t.tab(id).unwrap().can_go_back);
    assert!(!t.tab(id).unwrap().can_go_forward);
}

#[test]
fn preferences_and_session_are_independent() {
    let mut t = profile();
    visit(&mut t, "one.test", true);
    t.dispatch(ToggleBookmark);
    t.dispatch(NewTab);
    visit(&mut t, "two.test", true);
    let prefs = Settings {
        layout: Layout::Right,
        theme: Theme::Dark,
        hardware_acceleration: false,
        ..Default::default()
    };
    t.dispatch(SetSettings(prefs));
    assert!(t.snapshot().restart_required);
    let mut t = Tabs::new("primary".into(), false, t.take_save().unwrap());
    assert!(!t.snapshot().restart_required);
    assert_eq!(t.snapshot().settings, prefs);
    assert!(t.snapshot().tabs[0].bookmarked);
    assert_eq!(t.snapshot().tabs[0].lifecycle, Discarded);
    assert_eq!(t.snapshot().tabs[1].lifecycle, Restoring);
    t.dispatch(RemoveBookmark("https://one.test/".into()));
    assert!(!t.snapshot().tabs[0].bookmarked);
    t.dispatch(SetSettings(Settings {
        restore_session: false,
        ..prefs
    }));
    let data = t.take_save().unwrap();
    assert!(data.tabs.is_empty());
    assert_eq!(data.history.len(), 2);
    t.dispatch(ClearHistory);
    assert!(t.take_save().unwrap().history.is_empty());
}

#[test]
fn maximum_collection_has_exactly_one_selected_tab() {
    let mut t = profile();
    for _ in 0..MAX_TABS + 5 {
        t.dispatch(NewTab);
    }
    assert_eq!(t.snapshot().tabs.len(), MAX_TABS);
    let first = t.snapshot().tabs[0].id;
    for _ in 0..30 {
        t.dispatch(Cycle(-1));
        t.dispatch(TogglePin(t.active()));
        t.dispatch(Move(t.active(), usize::MAX));
        t.dispatch(Select(first));
        t.dispatch(ToggleLayout);
    }
    let view = t.snapshot();
    assert_eq!(
        view.tabs
            .iter()
            .filter(|tab| tab.lifecycle == Active)
            .count(),
        1
    );
    assert!(
        view.tabs
            .windows(2)
            .all(|pair| pair[0].pinned || !pair[1].pinned)
    );
}

#[test]
fn failed_navigation_is_never_replayed_after_a_successful_retry() {
    let mut t = profile();
    let id = visit(&mut t, "https://good.test", true);
    let failed = WebUrl::parse("https://failed.test/").unwrap();
    t.dispatch(Submit(failed.as_str().into()));
    t.failed(id, Some(failed), "Connection failed.");
    t.loaded(id, true); // Some error documents produce a terminal load callback.
    assert!(t.tab(id).unwrap().can_go_back);
    assert_eq!(t.tab(id).unwrap().page, Page::Error);
    assert!(
        !t.snapshot()
            .history
            .iter()
            .any(|link| link.url.contains("failed"))
    );
    visit(&mut t, "https://other.test/", true);
    let data = t.take_save().unwrap();
    assert_eq!(data.tabs[0].back, ["https://good.test/"]);
    assert!(data.tabs[0].forward.is_empty());
}
