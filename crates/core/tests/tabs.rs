use ferrum_contract::{
    ClearData, Command::*, Group, GroupColor, GroupId, Layout, Lifecycle::*, Link, Page, Reason,
    SearchEngine, Settings, TabId, Theme,
};
use ferrum_core::{
    navigation::WebUrl,
    profile::{MAX_TABS, ProfileData},
    tabs::{Direction, Effect, Tabs},
    visits::Visit,
};

fn profile() -> Tabs {
    Tabs::new("primary".into(), false, ProfileData::default())
}

fn document(url: WebUrl, safe_get: bool) -> Visit {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    Visit {
        serial: NEXT.fetch_add(1, Ordering::Relaxed),
        url,
        safe_get,
        position: None,
    }
}

fn visit(tabs: &mut Tabs, address: &str, get: bool) -> TabId {
    let id = tabs.active();
    let Effect::Navigate(url) = tabs.dispatch(Submit(address.into())) else {
        panic!("submit rejected")
    };
    tabs.loading(id, true, false, false);
    let entry = document(url, get);
    tabs.committed(id, entry.clone());
    assert!(tabs.loaded(id, entry));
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
    t.committed(
        a,
        document(WebUrl::parse("https://old.test").unwrap(), true),
    );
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
    t.committed(id, document(WebUrl::parse("https://b.test").unwrap(), true));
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
        t.committed(id, document(url, true));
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
    t.failed(id, Some(failed.clone()), "Connection failed.");
    assert!(!t.loaded(id, document(failed, true))); // Some error documents produce a terminal load callback.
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

#[test]
fn cancelled_shutdown_does_not_repeat_a_closed_form_response() {
    let mut t = profile();
    let get = visit(&mut t, "https://safe.test", true);
    t.dispatch(NewTab);
    let form = visit(&mut t, "https://shop.test/receipt", false);
    t.dispatch(NewTab);
    let veto = visit(&mut t, "https://editor.test/", true);
    t.shutdown_confirmed(get);
    t.shutdown_confirmed(form);
    t.dispatch(Select(veto)); // User declines the next unload prompt.
    assert!(t.recovery_url(get).is_some());
    t.dispatch(Select(form));
    assert_eq!(t.tab(form).unwrap().page, Page::Error);
    assert!(t.tab(form).unwrap().url.is_empty());
    assert!(t.recovery_url(form).is_none());
    assert!(matches!(t.dispatch(Reload), Effect::None));
    assert!(matches!(t.dispatch(Duplicate(form)), Effect::None));
    assert!(t.take_save().unwrap().tabs[1].url.is_empty());
    visit(&mut t, "https://after.test", true);
    assert_eq!(
        t.recovery_url(form).unwrap().as_str(),
        "https://after.test/"
    );
}

#[test]
fn reordered_get_and_post_completions_cannot_promote_a_form_result() {
    let mut t = profile();
    let id = t.active();
    let Effect::Navigate(url) = t.dispatch(Submit("https://store.test/receipt".into())) else {
        panic!()
    };
    let get = document(url.clone(), true);
    let form = document(url, false);
    t.committed(id, get.clone());
    t.committed(id, form.clone());
    assert!(!t.loaded(id, get.clone()));
    t.committed(id, get); // Even a delayed commit for the same address is stale.
    assert!(t.loaded(
        id,
        Visit {
            safe_get: true,
            ..form
        }
    ));
    assert!(t.snapshot().history.is_empty());
    assert!(t.recovery_url(id).is_none());
    assert!(t.take_save().unwrap().tabs[0].url.is_empty());
}

#[test]
fn find_results_and_hover_are_scoped_to_the_live_page() {
    let mut t = profile();
    let first = visit(&mut t, "https://a.test/", true);
    assert!(t.hover(first, WebUrl::parse("https://destination.test/")));
    assert!(!t.hover(first, WebUrl::parse("https://destination.test/")));
    t.dispatch(ShowFind);
    assert!(t.tab(first).unwrap().find.is_some());
    assert!(matches!(
        t.dispatch(Find {
            text: "a private search".into(),
            forward: true,
            match_case: false
        }),
        Effect::Find { .. }
    ));
    assert!(t.find_result(first, 7, 2));
    assert!(t.find_result(first, -1, 4));
    let state = t.tab(first).unwrap().find.unwrap();
    assert_eq!((state.current, state.matches), (4, 7));
    t.dispatch(NewTab);
    assert!(t.snapshot().hovered_url.is_none());
    assert!(!t.hover(first, WebUrl::parse("https://stale.test/")));
    assert!(!t.find_result(t.active(), 4, 1));
    t.dispatch(Select(first));
    assert!(matches!(
        t.dispatch(FindNext { forward: false }),
        Effect::FindNext(false)
    ));
    assert!(matches!(t.dispatch(StopFind), Effect::StopFind));
    assert!(!t.find_result(first, 4, 1));
    assert!(t.tab(first).unwrap().find.is_none());
    let saved = serde_json::to_string(&t.take_save().unwrap()).unwrap();
    assert!(!saved.contains("private search") && !saved.contains("destination.test"));
}

#[test]
fn favicons_must_match_document_dimensions_and_generation() {
    use ferrum_contract::Icon;
    use std::sync::Arc;
    let mut t = profile();
    let id = t.active();
    let Effect::Navigate(url) = t.dispatch(Submit("https://example.test/".into())) else {
        panic!()
    };
    let entry = document(url, true);
    let serial = entry.serial;
    t.committed(id, entry);
    let icon = Arc::new(Icon {
        width: 1,
        height: 1,
        bgra: vec![0, 20, 30, 255],
    });
    assert!(!t.icon(id, serial + 1, icon.clone()));
    assert!(!t.icon(
        id,
        serial,
        Arc::new(Icon {
            width: 65,
            height: 1,
            bgra: vec![0; 260]
        })
    ));
    assert!(!t.icon(
        id,
        serial,
        Arc::new(Icon {
            width: 1,
            height: 1,
            bgra: vec![0; 3]
        })
    ));
    assert!(t.icon(id, serial, icon.clone()));
    assert!(t.tab(id).unwrap().favicon.is_some());
    visit(&mut t, "https://another.test/", true);
    assert!(!t.icon(id, serial, icon));
    assert!(t.tab(id).unwrap().favicon.is_none());
}

#[test]
fn legacy_settings_gain_appearance_defaults_and_rgb_is_normalized() {
    use ferrum_contract::{Accent, Motion};
    let mut prefs: Settings = serde_json::from_str(r#"{"theme":"Light"}"#).unwrap();
    assert_eq!(prefs.accent, Accent::Blue);
    assert_eq!(prefs.motion, Motion::System);
    prefs.accent = Accent::Custom(0xff12_3456);
    prefs.motion = Motion::Reduced;
    let mut t = profile();
    t.dispatch(SetSettings(prefs));
    let record = t.take_save().unwrap();
    assert_eq!(record.settings.accent, Accent::Custom(0x12_3456));
    let serialized = serde_json::to_string(&record).unwrap();
    let restored: ProfileData = serde_json::from_str(&serialized).unwrap();
    assert_eq!(restored.settings, record.settings);
}

#[test]
fn restored_trail_hands_fresh_get_and_post_entries_back_to_chromium() {
    let mut t = profile();
    let id = visit(&mut t, "a.test", true);
    visit(&mut t, "b.test", true);
    visit(&mut t, "c.test", true);
    t.dispatch(NewTab);
    t.discard_confirmed(id);
    t.dispatch(Select(id));
    t.loading(id, false, false, false);
    let Effect::Navigate(previous) = t.dispatch(Back) else {
        panic!("saved Back")
    };
    assert_eq!(previous.as_str(), "https://b.test/");
    t.committed(id, document(previous, true));
    t.loading(id, false, true, false);

    // Replayed B follows C in the new physical history. Fresh D and E are
    // Chromium-owned, including D's non-repeatable form response.
    visit(&mut t, "d.test", false);
    visit(&mut t, "e.test", true);
    t.loading(id, false, true, false);
    for (command, dir, url, safe) in [
        (Back, Direction::Back, "https://d.test", false),
        (Back, Direction::Back, "https://b.test", true),
        (Forward, Direction::Forward, "https://d.test", false),
        (Back, Direction::Back, "https://b.test", true),
    ] {
        assert!(matches!(t.dispatch(command), Effect::Travel(d) if d == dir));
        t.committed(id, document(WebUrl::parse(url).unwrap(), safe));
        t.loading(id, false, true, true);
    }
    let Effect::Navigate(older) = t.dispatch(Back) else {
        panic!("reversed into synthetic history")
    };
    assert_eq!(older.as_str(), "https://a.test/");
    let record = t.take_save().unwrap();
    assert!(
        record.tabs[0]
            .forward
            .iter()
            .all(|url| !url.contains("d.test"))
    );
}

#[test]
fn a_visit_goes_on_while_a_page_of_the_site_only_fails_to_load() {
    let mut t = profile();
    let id = visit(&mut t, "https://a.test/one", true);
    assert!(t.shows("https://a.test", |_| true));
    assert!(!t.shows("https://a.test", |_| false), "without a live page");
    t.failed(id, WebUrl::parse("https://a.test/two"), "refused");
    assert!(t.shows("https://a.test", |_| true));
    t.failed(id, WebUrl::parse("https://b.test/"), "refused");
    assert!(!t.shows("https://a.test", |_| true));
    // The address of a form is not kept, so its site is unknown.
    t.failed(id, None, "refused");
    assert!(!t.shows("https://b.test", |_| true));
}

#[test]
fn failed_form_and_lost_renderer_never_offer_a_get_retry() {
    let mut t = profile();
    let id = visit(&mut t, "https://shop.test/checkout", true);
    for address in ["https://shop.test/receipt", "https://shop.test/checkout"] {
        visit(&mut t, address, false);
        t.failed(id, None, "A form response failed.");
        assert_eq!(t.tab(id).unwrap().page, Page::Error);
        assert!(t.tab(id).unwrap().url.is_empty());
        assert!(matches!(t.dispatch(Reload), Effect::None));
        assert!(matches!(t.dispatch(ReloadIgnoringCache), Effect::None));
        assert!(t.recovery_url(id).is_none());
    }
    let retry = WebUrl::parse("https://safe.test/").unwrap();
    t.failed(id, Some(retry), "A GET failed.");
    assert!(matches!(t.dispatch(Reload), Effect::Reload { .. }));
}

#[test]
fn same_url_history_moves_past_a_replayed_boundary_without_saving_a_post() {
    use ferrum_core::visits::HistoryPosition;
    let mut t = profile();
    let id = visit(&mut t, "a.test", true);
    visit(&mut t, "b.test", true);
    visit(&mut t, "c.test", true);
    t.dispatch(NewTab);
    t.discard_confirmed(id);
    t.dispatch(Select(id));
    t.loading(id, false, false, false);
    let Effect::Navigate(previous) = t.dispatch(Back) else {
        panic!("saved Back")
    };
    let entry = |index, safe| Visit {
        position: Some(HistoryPosition { index, total: 3 }),
        ..document(previous.clone(), safe)
    };
    t.committed(id, entry(1, true));
    t.loading(id, false, true, false);
    t.committed(id, entry(2, false));
    t.loading(id, false, true, false);
    assert!(t.recovery_url(id).is_none());
    assert!(matches!(t.dispatch(Back), Effect::Travel(Direction::Back)));
    t.committed(id, entry(1, true));
    t.loading(id, false, true, true);
    assert!(matches!(
        t.dispatch(Forward),
        Effect::Travel(Direction::Forward)
    ));
    t.committed(id, entry(2, false));
    t.loading(id, false, true, false);
    t.dispatch(Back);
    t.committed(id, entry(1, true));
    t.loading(id, false, true, true);
    assert!(matches!(t.dispatch(Back), Effect::Navigate(url) if url.as_str()=="https://a.test/"));
}

#[test]
fn frozen_pages_continue_when_selected_and_can_sleep() {
    let mut t = profile();
    let a = visit(&mut t, "one.test", true);
    t.frozen(a, true);
    assert_eq!(t.tab(a).unwrap().lifecycle, Active, "the active page froze");
    t.dispatch(NewTab);
    t.frozen(a, true);
    assert_eq!(t.tab(a).unwrap().lifecycle, Frozen);
    assert!(t.can_discard(a));
    t.dispatch(Select(a));
    assert_eq!(t.tab(a).unwrap().lifecycle, Active);
}

#[test]
fn the_browser_knows_reasons_against_rest() {
    let mut t = profile();
    let a = visit(&mut t, "https://one.test:8080/x", true);
    let reasons = |t: &Tabs| t.reasons(a).collect::<Vec<_>>();
    assert_eq!(reasons(&t), []);
    t.dispatch(TogglePin(a));
    assert_eq!(reasons(&t), [Reason::Pinned]);
    t.dispatch(TogglePin(a));
    t.loading(a, true, false, false);
    assert_eq!(reasons(&t), [Reason::Loading]);
    t.loading(a, false, false, false);
    let awake = |site: &str, on| KeepAwake {
        site: site.into(),
        on,
    };
    t.dispatch(awake("one.test", true));
    t.dispatch(awake("one.test", true));
    t.dispatch(awake("not a site", true));
    assert_eq!(t.snapshot().awake[..], ["one.test"]);
    assert_eq!(reasons(&t), [Reason::Excluded]);
    assert_eq!(t.take_save().unwrap().awake, ["one.test"]);
    t.dispatch(awake("one.test", false));
    assert_eq!(reasons(&t), []);
    let form = visit(&mut t, "https://form.test/", false);
    assert_eq!(t.reasons(form).collect::<Vec<_>>(), [Reason::Unrepeatable]);
}

#[test]
fn single_visits_and_whole_days_can_be_forgotten() {
    let mut t = profile();
    t.set_clock(|| 20_000 * 86_400);
    visit(&mut t, "https://a.test/", true);
    visit(&mut t, "https://b.test/", true);
    t.set_clock(|| 20_001 * 86_400 + 5);
    assert_eq!(t.snapshot().today, 20_001);
    visit(&mut t, "https://a.test/", true);
    assert_eq!(t.snapshot().history.len(), 3);
    t.dispatch(RemoveVisit {
        url: "https://a.test/".into(),
        day: 20_000,
    });
    let left: Vec<_> = t.snapshot().history.iter().map(|v| v.day()).collect();
    assert_eq!(left, [20_001, 20_000]);
    t.take_save();
    t.dispatch(RemoveDay(20_001));
    assert_eq!(&*t.take_save().unwrap().history[0].url, "https://b.test/");
}

#[test]
fn bookmarks_can_be_edited_and_imported() {
    use ferrum_contract::Bookmark;
    let mark = |title: &str, url: &str| Bookmark {
        title: title.into(),
        url: url.into(),
        folder: String::new(),
    };
    let mut t = profile();
    visit(&mut t, "https://a.test/", true);
    t.dispatch(ToggleBookmark);
    let edit = |t: &mut Tabs, url: &str, to: Bookmark| {
        t.dispatch(EditBookmark {
            url: url.into(),
            to,
        });
        t.snapshot().status.clone()
    };
    assert!(edit(&mut t, "https://a.test/", mark("x", "javascript:x")).is_some());
    assert!(t.snapshot().tabs[0].bookmarked);
    let mut to = mark("  New ", "https://b.test");
    to.folder = "Work".into();
    assert_eq!(edit(&mut t, "https://a.test/", to), None);
    let b = &t.snapshot().bookmarks[0];
    assert_eq!(
        (&*b.title, &*b.url, &*b.folder),
        ("New", "https://b.test/", "Work")
    );
    assert!(!t.snapshot().tabs[0].bookmarked);

    t.import_bookmarks(ferrum_core::bookmarks::Import {
        bookmarks: vec![mark("A", "https://a.test/"), mark("B", "https://b.test/")],
        skipped: 2,
    });
    assert!(t.snapshot().tabs[0].bookmarked);
    assert_eq!(
        t.snapshot().status.as_deref(),
        Some("Imported 1 bookmark. Skipped 2 without a web address.")
    );
    assert!(edit(&mut t, "https://a.test/", mark("", "https://b.test/")).is_some());
    assert_eq!(t.take_save().unwrap().bookmarks.len(), 2);
}

#[test]
fn clearing_names_the_sites_whose_storage_has_to_go() {
    let mut t = profile();
    visit(&mut t, "https://one.test/a", true);
    visit(&mut t, "https://one.test/b", true);
    visit(&mut t, "http://two.test:81/", true);
    let all = ClearData {
        history: true,
        cookies: true,
        cache: true,
    };
    assert!(matches!(
        t.dispatch(Clear(ClearData::default())),
        Effect::None
    ));
    let Effect::Clear { what, origins } = t.dispatch(Clear(all)) else {
        panic!("nothing was cleared")
    };
    assert_eq!(what, all);
    assert_eq!(origins, ["http://two.test:81", "https://one.test"]);
    assert!(t.snapshot().history.is_empty() && !t.snapshot().can_reopen);
    // The open tab still has a site.
    assert!(matches!(t.dispatch(ClearSite), Effect::ClearSite(u) if u.host() == "two.test"));
    t.dispatch(Open(Page::Settings));
    assert!(matches!(t.dispatch(ClearSite), Effect::None));
}

#[test]
fn typed_addresses_are_encrypted_until_the_user_allows_otherwise() {
    fn goes(t: &mut Tabs, text: &str) -> String {
        match t.dispatch(Submit(text.into())) {
            Effect::Navigate(url) => url.into_string(),
            _ => panic!("{text} was not opened"),
        }
    }
    let mut t = profile();
    let id = t.active();
    assert_eq!(
        goes(&mut t, "http://old.example/a"),
        "https://old.example/a"
    );
    t.failed(id, WebUrl::parse("https://old.example/a"), "refused");
    assert!(!t.tab(id).unwrap().offer_http, "only for some failures");
    t.offer_http(id);
    assert!(t.tab(id).unwrap().offer_http);
    let Effect::Navigate(url) = t.dispatch(UseHttp) else {
        panic!("no way without encryption")
    };
    assert_eq!(url.as_str(), "http://old.example/a");
    t.failed(id, Some(url), "refused");
    t.offer_http(id);
    assert!(!t.tab(id).unwrap().offer_http, "it was not upgraded");
    // The choice holds for this site, except for an explicit request.
    assert_eq!(goes(&mut t, "old.example"), "http://old.example/");
    assert_eq!(goes(&mut t, "https://old.example"), "https://old.example/");
    t.failed(id, WebUrl::parse("https://old.example/"), "refused");
    t.offer_http(id);
    assert!(
        !t.tab(id).unwrap().offer_http,
        "the user asked for encryption"
    );
    assert_eq!(goes(&mut t, "http://127.0.0.1:81/"), "http://127.0.0.1:81/");
    let settings = Settings {
        https_first: false,
        ..t.snapshot().settings
    };
    t.dispatch(SetSettings(settings));
    assert_eq!(goes(&mut t, "http://new.example/"), "http://new.example/");
}

#[test]
fn protection_is_turned_off_for_one_site_and_kept() {
    let mut t = profile();
    let id = visit(&mut t, "https://www.shop.example/a", true);
    t.blocked(id, 3);
    assert!(matches!(
        t.dispatch(ToggleProtection),
        Effect::Reload { .. }
    ));
    assert!(t.tab(id).unwrap().unprotected);
    assert!(t.unprotected().contains("shop.example"));
    let data = t.take_save().unwrap();
    let mut t = Tabs::new("primary".into(), false, data.clone());
    visit(&mut t, "https://shop.example/b", true);
    assert!(t.snapshot().selected().unwrap().unprotected);
    visit(&mut t, "https://other.example/", true);
    assert!(!t.snapshot().selected().unwrap().unprotected);
    let t = Tabs::new("".into(), true, data);
    assert!(t.unprotected().is_empty(), "a private window knows nothing");
}

#[test]
fn new_tabs_open_next_to_the_one_they_come_from() {
    let mut t = profile();
    let urls = |t: &Tabs| -> Vec<String> {
        let tabs = t.snapshot().tabs.iter();
        tabs.map(|t| t.url.trim_start_matches("https://").replace(".test/", ""))
            .collect()
    };
    let open = |t: &mut Tabs, name: &str, background| {
        let url = WebUrl::parse(&format!("https://{name}.test/")).unwrap();
        t.open_web(url, background);
    };
    visit(&mut t, "https://a.test/", true);
    open(&mut t, "z", false);
    t.dispatch(SelectIndex(0));
    // Links opened in the background keep the order in which they were opened.
    open(&mut t, "b", true);
    open(&mut t, "c", true);
    assert_eq!(urls(&t), ["a", "b", "c", "z"]);
    open(&mut t, "now", false);
    assert_eq!(urls(&t), ["a", "now", "b", "c", "z"]);
    let pinned = t.snapshot().tabs[4].id;
    t.dispatch(TogglePin(pinned));
    t.dispatch(SelectIndex(0));
    open(&mut t, "d", true);
    assert_eq!(urls(&t), ["z", "d", "a", "now", "b", "c"]);
}

#[test]
fn a_certain_closed_tab_can_be_reopened() {
    let mut t = profile();
    for name in ["one", "two", "three"] {
        visit(&mut t, &format!("https://{name}.test/"), true);
        let id = t.active();
        t.dispatch(NewTab);
        t.close_confirmed(id);
    }
    let closed = t.snapshot().closed.clone();
    assert_eq!(closed[0].url, "https://three.test/");
    t.dispatch(ReopenClosed(closed[1].id));
    assert_eq!(t.snapshot().selected().unwrap().url, "https://two.test/");
    assert_eq!(t.snapshot().closed.len(), 2);
    let count = t.snapshot().tabs.len();
    t.dispatch(ReopenClosed(closed[1].id));
    assert_eq!(t.snapshot().tabs.len(), count);
}

#[test]
fn an_own_search_engine_is_kept_and_shortcuts_go_elsewhere() {
    let mut t = profile();
    let leads = |t: &mut Tabs, text: &str| match t.dispatch(Submit(text.into())) {
        Effect::Navigate(url) => url.into_string(),
        _ => panic!("no navigation"),
    };
    let wanted = Settings {
        search: SearchEngine::Custom,
        ..Default::default()
    };
    t.dispatch(SetSettings(wanted));
    assert_eq!(t.snapshot().settings.search, SearchEngine::DuckDuckGo);
    t.dispatch(SetSearch("https://find.test/".into()));
    assert!(t.snapshot().search_template.is_empty());
    t.dispatch(SetSearch("find.test/?q=%s".into()));
    assert_eq!(
        leads(&mut t, "two words"),
        "https://find.test/?q=two%20words"
    );
    assert_eq!(
        leads(&mut t, "!gh ferrum"),
        "https://github.com/search?q=ferrum"
    );
    let bytes = serde_json::to_vec(&t.take_save().unwrap()).unwrap();
    let t = Tabs::new(
        "primary".into(),
        false,
        serde_json::from_slice(&bytes).unwrap(),
    );
    assert_eq!(t.snapshot().settings.search, SearchEngine::Custom);
}

#[test]
fn shortcuts_of_the_user_come_first_on_a_new_tab() {
    let mut t = profile();
    visit(&mut t, "https://often.test/", true);
    let pin = |old: Option<&str>, title: &str, url: &str| PinSite {
        old: old.map(str::to_owned),
        site: Link {
            title: title.into(),
            url: url.into(),
        },
    };
    t.dispatch(pin(None, "Mine", "https://mine.test/"));
    t.dispatch(pin(None, "Again", "https://mine.test/"));
    t.dispatch(pin(None, "Script", "javascript:alert(1)"));
    t.dispatch(NewTab);
    let shown = |t: &Tabs| -> Vec<String> {
        let sites = t.snapshot().sites.iter();
        sites.map(|s| format!("{} {}", s.title, s.url)).collect()
    };
    assert_eq!(shown(&t)[0], "Mine https://mine.test/");
    assert!(shown(&t)[1].ends_with("https://often.test/"));
    t.dispatch(pin(Some("https://mine.test/"), "New", "https://new.test/"));
    assert_eq!(shown(&t)[0], "New https://new.test/");
    assert_eq!(t.take_save().unwrap().pins.len(), 1);
    t.dispatch(UnpinSite("https://new.test/".into()));
    assert_eq!(shown(&t).len(), 1);
}

#[test]
fn groups_survive_a_restart_and_never_hide_the_selected_tab() {
    let mut t = profile();
    for name in ["a", "b", "c", "d"] {
        let url = WebUrl::parse(&format!("https://{name}.test/")).unwrap();
        t.open_web(url, false);
    }
    t.close_confirmed(t.snapshot().tabs[0].id);
    let ids: Vec<TabId> = t.snapshot().tabs.iter().map(|t| t.id).collect();
    t.dispatch(NewGroup {
        tab: ids[1],
        name: "Work".into(),
        color: GroupColor::Red,
    });
    let id = t.snapshot().groups[0].id;
    t.dispatch(SetGroup(ids[2], Some(id)));
    t.dispatch(Select(ids[2]));
    // A tab opened from a member belongs to the group.
    t.open_web(WebUrl::parse("https://child.test/").unwrap(), true);
    let inside = |t: &Tabs| -> Vec<bool> {
        let tabs = t.snapshot().tabs.iter();
        tabs.map(|t| t.group.is_some()).collect()
    };
    assert_eq!(inside(&t), [false, true, true, true, false]);
    let shut = Group {
        collapsed: true,
        ..t.snapshot().groups[0].clone()
    };
    t.dispatch(EditGroup(shut.clone()));
    assert_eq!(t.active(), ids[0], "the nearest tab outside");
    t.dispatch(Cycle(1));
    assert_eq!(t.active(), ids[3], "hidden tabs are skipped");
    t.dispatch(SelectIndex(1));
    assert_eq!(t.active(), ids[3]);

    let bytes = serde_json::to_vec(&t.take_save().unwrap()).unwrap();
    let data = serde_json::from_slice(&bytes).unwrap();
    let mut t = Tabs::new("primary".into(), false, data);
    assert_eq!(t.snapshot().groups.to_vec(), vec![shut.clone()]);
    assert_eq!(inside(&t), [false, true, true, true, false]);
    // Selecting a hidden tab shows its group.
    let hidden = t.snapshot().tabs[1].id;
    t.dispatch(Select(hidden));
    assert!(!t.snapshot().groups[0].collapsed);
    // A closed member comes back to its group.
    t.close_confirmed(hidden);
    t.dispatch(SelectIndex(0));
    t.dispatch(Reopen);
    assert_eq!(inside(&t), [false, true, true, true, false]);
    for _ in 0..3 {
        let id = t.snapshot().tabs[1].id;
        t.close_confirmed(id);
    }
    assert!(t.snapshot().groups.is_empty());
    let none = GroupId(99);
    t.dispatch(SetGroup(t.active(), Some(none)));
    assert!(t.snapshot().selected().unwrap().group.is_none());
}

#[test]
fn a_group_stays_open_when_nothing_else_could_be_shown() {
    let mut t = profile();
    t.dispatch(NewGroup {
        tab: t.active(),
        name: String::new(),
        color: GroupColor::Blue,
    });
    let shut = Group {
        collapsed: true,
        ..t.snapshot().groups[0].clone()
    };
    t.dispatch(EditGroup(shut));
    assert!(!t.snapshot().groups[0].collapsed);
    assert!(t.snapshot().status.is_some());
    // A pinned tab leaves its group.
    t.dispatch(TogglePin(t.active()));
    assert!(t.snapshot().groups.is_empty());
}

#[test]
fn a_page_that_sleeps_asks_and_plays_nothing() {
    let mut tabs = profile();
    let id = visit(&mut tabs, "https://a.test/path", true);
    tabs.dispatch(NewTab);
    tabs.set_audible(id, true);
    tabs.set_capturing(id, true);
    assert!(tabs.is_audible());
    let reasons = |t: &Tabs| t.reasons(id).collect::<Vec<_>>();
    assert_eq!(reasons(&tabs), [Reason::Audio, Reason::Capture]);
    // Windows cannot hear a muted tab, so its silence proves nothing.
    tabs.dispatch(ToggleMute(id));
    tabs.hush();
    assert_eq!(reasons(&tabs), [Reason::Audio, Reason::Capture]);
    tabs.dispatch(ToggleMute(id));
    tabs.hush();
    assert_eq!(reasons(&tabs), [Reason::Capture]);
    tabs.set_audible(id, true);
    let copied = tabs.dispatch(CopyAddress(id));
    assert!(matches!(copied, Effect::Copy(url) if url == "https://a.test/path"));
    tabs.discard_confirmed(id);
    assert!(!tabs.is_audible() && !tabs.tab(id).unwrap().capturing);
}

#[test]
fn an_import_needs_a_known_browser_and_is_never_private() {
    use ferrum_contract::Command;
    let want = |browser| Command::ImportFrom {
        browser,
        bookmarks: true,
        history: true,
    };
    for private in [false, true] {
        let mut t = Tabs::new("test".into(), private, Default::default());
        assert!(matches!(t.dispatch(want(0)), Effect::None));
        t.set_browsers(vec![ferrum_contract::BrowserProfile {
            name: "Brave".into(),
            bookmarks: true,
            history: false,
        }]);
        let effect = t.dispatch(want(0));
        if private {
            assert!(matches!(effect, Effect::None));
        } else {
            // Only what this browser has.
            assert!(matches!(
                effect,
                Effect::ImportFrom {
                    browser: 0,
                    bookmarks: true,
                    history: false,
                }
            ));
        }
        assert!(matches!(t.dispatch(want(1)), Effect::None));
        let effect = t.dispatch(Command::FindBrowsers);
        assert_eq!(matches!(effect, Effect::None), private);
    }
}

#[test]
fn a_restart_for_an_update_keeps_the_tabs_once() {
    let mut t = profile();
    let mut settings = t.snapshot().settings;
    settings.restore_session = false;
    t.dispatch(SetSettings(settings));
    visit(&mut t, "a.test", true);
    assert!(t.take_save().unwrap().tabs.is_empty());
    t.resume_next_time(true);
    let data = t.take_save().unwrap();
    assert!(data.resume && data.tabs.len() == 1);
    let text = serde_json::to_string(&data).unwrap();
    let mut next = Tabs::new(
        "primary".into(),
        false,
        serde_json::from_str(&text).unwrap(),
    );
    assert_eq!(next.snapshot().tabs[0].url, "https://a.test/");
    // The new version may still fail, so the one before finds the tabs as well.
    assert!(next.take_save().is_none());
    visit(&mut next, "b.test", true);
    let early = next.take_save().unwrap();
    assert!(early.resume && early.tabs.len() == 1);
    // The start after that is a normal one again, even if nothing else happens.
    next.resume_next_time(false);
    let after = next.take_save().unwrap();
    assert!(!after.resume && after.tabs.is_empty());
    next.resume_next_time(false);
    assert!(next.take_save().is_none());
}

#[test]
fn a_private_window_has_no_passwords() {
    use ferrum_contract::{Logins, PasswordAction, Passwords as State};
    for private in [false, true] {
        let mut t = Tabs::new("test".into(), private, Default::default());
        t.dispatch(Open(Page::Passwords));
        assert_eq!(t.snapshot().selected().unwrap().page, Page::Passwords);
        let effect = t.dispatch(Passwords(PasswordAction::Show(1)));
        assert_eq!(matches!(effect, Effect::None), private);
        t.set_passwords(State {
            list: Logins::Opening,
            ..State::default()
        });
        let empty = t.snapshot().passwords == State::default();
        assert_eq!(empty, private);
    }
}
