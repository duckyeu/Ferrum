//! Uses the shell the way a person does: pointer, keys and text go in, commands and
//! frames come out. No window is opened.
use crate::app::{ADDRESS, ADDRESS_BOX, FIND, LIST, MENU, Msg, PAGE, SEARCH, SIDEBAR, Shell};
use crate::form::Subject;
use crate::menu::Dialog;
use crate::tabs;
use crate::theme::System;
use ferrum_contract::{
    Accent, Bookmark, ClearData, ClosedTab, Command, DAY, Download, DownloadId, DownloadState,
    FindState, Group, GroupColor, GroupId, History, Icon, Layout, Lifecycle, Metrics, Motion, Page,
    PageAction, PageMenu, PageVisit, Reading, Sample, Security, Settings, Site, Snapshot, Tab,
    TabId, Theme,
};
use ferrum_ui::Id;
use ferrum_ui::color::Color;
use ferrum_ui::geom::{Point, Rect, point, rect, size};
use ferrum_ui::runtime::{Button, Clipboard, Effect, Event, Key, Runtime, vk};
use ferrum_ui::text::TextSystem;
use ferrum_ui::win::shot::{Camera, Meter, Picture};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod asks;
mod passwords;
mod updates;

struct NoClipboard;

impl Clipboard for NoClipboard {
    fn read(&mut self) -> Option<String> {
        None
    }
    fn write(&mut self, _: &str) {}
}

struct Bench {
    rt: Runtime<Shell>,
    sent: Arc<Mutex<Vec<Command>>>,
    now: Instant,
}

const DARK: System = System {
    dark: true,
    contrast: None,
    animations: true,
};

impl Bench {
    fn new(view: Snapshot) -> Self {
        Self::with(view, DARK, 1200.0, 800.0, 1.0)
    }

    fn with(view: Snapshot, system: System, w: f32, h: f32, scale: f32) -> Self {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let sink = sent.clone();
        let emit = Arc::new(move |command| sink.lock().unwrap().push(command));
        let shell = Shell::new(view, emit, system);
        let text = Rc::new(TextSystem::new().unwrap());
        let mut bench = Self {
            rt: Runtime::new(shell, text, Box::new(NoClipboard)),
            sent,
            now: Instant::now(),
        };
        bench.rt.set_window(size(w, h), scale, rect(0.0, 0.0, w, h));
        bench.settle();
        bench.take();
        bench
    }

    /// Runs frames until nothing moves.
    fn settle(&mut self) {
        for _ in 0..600 {
            self.now += Duration::from_millis(16);
            self.rt.frame(self.now);
            if !self.rt.is_moving() {
                self.check_access();
                return;
            }
        }
        panic!("the interface never comes to rest");
    }

    /// Reads the whole interface like a screen reader. The reader itself refuses broken
    /// trees, and everything that can be used needs a name.
    fn check_access(&self) {
        let tree = accesskit_consumer::Tree::new(self.rt.access_tree("Ferrum"), true);
        let every = |_: &accesskit_consumer::NodeRef| accesskit_consumer::FilterResult::Include;
        let mut open = vec![tree.state().root()];
        while let Some(node) = open.pop() {
            let _ = (node.controls().count(), node.active_descendant());
            if node.is_clickable(&every) || node.is_focusable(&every) {
                let name = node.label().unwrap_or_default();
                assert!(!name.trim().is_empty(), "a {:?} has no name", node.role());
                // The entries of a list box are chosen from its text field, and these
                // buttons have a key on the tab or row they belong to.
                let other = node.role() == ferrum_ui::access::Role::ListBoxOption
                    || ["Close tab", "Edit bookmark", "Remove from history"].contains(&&*name)
                    || [
                        "Show password",
                        "Copy password",
                        "Edit account",
                        "Delete account",
                    ]
                    .contains(&&*name)
                    || name.starts_with("Remove bookmark");
                assert!(node.is_focusable(&every) || other, "no key reaches {name}");
            }
            open.extend(node.children());
        }
    }

    fn wait(&mut self, ms: u64) {
        self.now += Duration::from_millis(ms);
        self.rt.tick(self.now);
        self.settle();
    }

    fn take(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.sent.lock().unwrap())
    }

    fn rect(&self, id: Id) -> Rect {
        self.rt
            .ui
            .rect(id)
            .unwrap_or_else(|| panic!("{id:?} is not on screen"))
    }

    fn has(&self, id: Id) -> bool {
        self.rt.ui.rect(id).is_some()
    }

    fn focused(&mut self) -> Id {
        self.rt.with(|_, cx| cx.focused())
    }

    fn press(&mut self, at: Point, button: Button) {
        self.rt.pointer_down(at, button, 1, false);
        self.settle();
        self.rt.pointer_up(at, button);
        self.settle();
    }

    fn click(&mut self, id: Id) {
        let at = self.rect(id).center();
        self.press(at, Button::Left);
    }

    fn hover(&mut self, id: Id) {
        let at = self.rect(id).center();
        self.rt.pointer_moved(at);
        self.settle();
    }

    fn key(&mut self, key: Key) {
        self.rt.key(key);
        self.settle();
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.rt.text(&c.to_string());
        }
        self.settle();
    }

    fn show(&mut self, change: impl FnOnce(&mut Snapshot)) {
        let mut view = self.rt.app.view.clone();
        change(&mut view);
        self.rt.with(|app, cx| app.show(&view, cx));
        self.settle();
    }

    /// The window gets the keyboard. A web page would get it at once, unless something
    /// in the shell has the focus.
    fn activate(&mut self) {
        self.rt.keyboard(true, false);
        self.settle();
        self.take();
    }

    fn address(&self) -> &str {
        self.rt.app.address.editor.text()
    }
}

fn icon(rgb: u32) -> Option<Arc<Icon>> {
    let [_, r, g, b] = rgb.to_be_bytes();
    let mut bgra = Vec::new();
    for y in 0..32_i32 {
        for x in 0..32_i32 {
            let inside = (x - 16).pow(2) + (y - 16).pow(2) < 240;
            bgra.extend(if inside { [b, g, r, 255] } else { [0; 4] });
        }
    }
    Some(Arc::new(Icon {
        width: 32,
        height: 32,
        bgra,
    }))
}

fn web(id: u64, title: &str, url: &str) -> Tab {
    Tab {
        id: TabId(id),
        page: Page::Web,
        title: title.into(),
        url: url.into(),
        lifecycle: Lifecycle::Background,
        security: if url.starts_with("https") {
            Security::Https
        } else {
            Security::Http
        },
        zoom_percent: 100,
        can_go_back: true,
        ..Tab::default()
    }
}

fn own(id: u64, page: Page, title: &str) -> Tab {
    Tab {
        id: TabId(id),
        page,
        title: title.into(),
        url: ferrum_core::navigation::internal_url(page)
            .unwrap_or_default()
            .into(),
        ..Tab::default()
    }
}

/// Four web tabs; the second one is selected.
fn four() -> Snapshot {
    Snapshot {
        tabs: vec![
            web(1, "Iron - Wikipedia", "https://en.wikipedia.org/wiki/Iron"),
            web(
                2,
                "The Rust Programming Language",
                "https://www.rust-lang.org/learn",
            ),
            web(3, "Router status", "http://router.test/status"),
            web(4, "Example Domain", "https://example.com/"),
        ],
        active: TabId(2),
        profile: "Default".into(),
        ..Snapshot::default()
    }
}

fn links(list: &[(&str, &str)]) -> Arc<[Bookmark]> {
    list.iter()
        .map(|(title, url)| Bookmark {
            title: (*title).into(),
            url: (*url).into(),
            folder: String::new(),
        })
        .collect()
}

fn visits(list: &[(&str, &str)]) -> History {
    list.iter()
        .map(|(title, url)| {
            Arc::new(PageVisit {
                title: (*title).into(),
                url: (*url).into(),
                time: 20_818 * DAY + 60,
                visits: 1,
            })
        })
        .collect()
}

#[test]
fn tabs_select_on_press_and_close_with_button_or_wheel() {
    let mut b = Bench::new(four());
    let at = b.rect(tabs::id(TabId(3))).center();
    b.rt.pointer_down(at, Button::Left, 1, false);
    assert_eq!(b.take(), [Command::Select(TabId(3))]);
    b.rt.pointer_up(at, Button::Left);
    b.press(at, Button::Middle);
    assert_eq!(b.take(), [Command::CloseTab(TabId(3))]);
    // The close button of a background tab appears below the pointer.
    b.hover(tabs::id(TabId(4)));
    b.click(tabs::id(TabId(4)).with(1));
    assert_eq!(b.take(), [Command::CloseTab(TabId(4))]);
}

#[test]
fn tabs_keep_their_width_while_the_pointer_closes_several() {
    let mut view = four();
    view.tabs = (1..=12)
        .map(|i| web(i, "Page", "https://example.com/"))
        .collect();
    let mut b = Bench::new(view);
    let width = b.rect(tabs::id(TabId(5))).w;
    b.click(tabs::id(TabId(2)).with(1));
    assert_eq!(b.take(), [Command::CloseTab(TabId(2))]);
    b.show(|v| {
        v.tabs.remove(1);
        v.active = TabId(3);
    });
    assert!((b.rect(tabs::id(TabId(5))).w - width).abs() < 0.5);
    b.rt.pointer_moved(point(600.0, 500.0));
    b.settle();
    assert!(b.rect(tabs::id(TabId(5))).w > width + 1.0);
}

#[test]
fn dragging_a_tab_moves_it_once_and_escape_puts_it_back() {
    let mut b = Bench::new(four());
    let (from, to) = (
        b.rect(tabs::id(TabId(1))).center(),
        b.rect(tabs::id(TabId(3))).center(),
    );
    b.rt.pointer_down(from, Button::Left, 1, false);
    b.rt.pointer_moved(point(from.x + 20.0, from.y));
    b.rt.pointer_moved(to);
    b.settle();
    // The others make room while the tab still hangs at the pointer.
    assert!(b.rect(tabs::id(TabId(2))).x < from.x);
    b.rt.pointer_up(to, Button::Left);
    b.settle();
    assert_eq!(
        b.take(),
        [Command::Select(TabId(1)), Command::Move(TabId(1), 2)]
    );
    let order: Vec<u64> = b.rt.app.view.tabs.iter().map(|t| t.id.0).collect();
    assert_eq!(order, [2, 3, 1, 4]);

    let from = b.rect(tabs::id(TabId(4))).center();
    b.rt.pointer_down(from, Button::Left, 1, false);
    b.rt.pointer_moved(point(40.0, from.y));
    b.settle();
    b.key(Key::plain(vk::ESCAPE));
    b.rt.pointer_up(point(40.0, from.y), Button::Left);
    b.settle();
    assert_eq!(b.take(), [Command::Select(TabId(4))]);
    assert!((b.rect(tabs::id(TabId(4))).center().x - from.x).abs() < 1.0);
}

#[test]
fn many_tabs_scroll_and_the_selected_one_stays_visible() {
    for layout in [Layout::Horizontal, Layout::Left] {
        let mut view = four();
        view.settings.layout = layout;
        view.tabs = (1..=300)
            .map(|i| web(i, "Page", "https://example.com/"))
            .collect();
        let mut b = Bench::new(view);
        b.show(|v| v.active = TabId(250));
        let at = b.rect(tabs::id(TabId(250)));
        let list = b.rect(Id::new("tabs"));
        assert!(
            at.x >= list.x - 1.0
                && at.right() <= list.right() + 1.0
                && at.y >= list.y - 1.0
                && at.bottom() <= list.bottom() + 1.0,
            "{layout:?} {at:?} {list:?}"
        );
        // Tabs far away are not built.
        assert!(!b.has(tabs::id(TabId(20))), "{layout:?}");
    }
}

#[test]
fn the_address_field_selects_edits_completes_and_submits() {
    let mut view = four();
    view.history = visits(&[("Router", "http://router.test/status")]);
    let mut b = Bench::new(view);
    assert_eq!(b.address(), "www.rust-lang.org/learn");
    b.click(ADDRESS);
    assert!(b.rt.take_effects().contains(&Effect::TakeKeyboard));
    b.activate();
    assert_eq!(b.focused(), ADDRESS);
    assert_eq!(b.address(), "https://www.rust-lang.org/learn");
    assert_eq!(
        b.rt.app.address.editor.selected(),
        "https://www.rust-lang.org/learn"
    );
    b.write("rout");
    assert_eq!(b.address(), "router.test");
    assert!(b.has(LIST.with(1)), "suggestions are shown");
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::Submit("http://router.test/".into())]);
    // Escape first restores the address, then returns to the page.
    b.write("something");
    b.key(Key::plain(vk::ESCAPE));
    assert_eq!(b.address(), "https://www.rust-lang.org/learn");
    assert_eq!(b.take(), []);
    b.key(Key::plain(vk::ESCAPE));
    assert_eq!(b.take(), [Command::FocusContent]);
    b.rt.keyboard(false, true);
    b.settle();
    assert_eq!(b.address(), "www.rust-lang.org/learn");
}

#[test]
fn a_snapshot_never_overwrites_what_the_user_types() {
    let mut b = Bench::new(four());
    b.activate();
    b.rt.with(|app, cx| app.focus_address(cx));
    b.settle();
    b.write("half a que");
    b.show(|v| {
        v.tabs[1].title = "Changed".into();
        v.tabs[1].progress = 0.5;
        v.tabs[1].loading = true;
    });
    assert_eq!(b.address(), "half a que");
    assert_eq!(b.focused(), ADDRESS);
    b.show(|v| v.active = TabId(4));
    assert_eq!(b.address(), "https://example.com/");
}

#[test]
fn suggestions_work_with_keys_and_pointer() {
    let mut b = Bench::new(four());
    b.activate();
    b.rt.with(|app, cx| app.focus_address(cx));
    b.settle();
    b.write("iron");
    b.key(Key::plain(vk::DOWN));
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::Select(TabId(1))]);
    b.rt.with(|app, cx| app.focus_address(cx));
    b.write("iron ore");
    b.click(LIST.with(1));
    assert_eq!(b.take(), [Command::Submit("iron ore".into())]);
    // A new tab for the same input.
    b.rt.with(|app, cx| app.focus_address(cx));
    b.write("example.org");
    b.key(Key::plain(vk::RETURN).alt());
    assert_eq!(
        b.take(),
        [Command::NewTab, Command::Submit("example.org".into())]
    );
    // Shift still held from the last character does not swallow the key.
    b.rt.with(|app, cx| app.focus_address(cx));
    b.write("Who?");
    b.key(Key::plain(vk::RETURN).shift());
    assert_eq!(b.take(), [Command::Submit("Who?".into())]);
}

#[test]
fn the_menu_opens_at_its_button_and_is_usable_with_the_keyboard() {
    let mut b = Bench::new(four());
    b.activate();
    b.key(Key::plain(vk::F10));
    assert!(b.has(MENU.with(1)));
    assert!(b.rt.is_modal());
    b.key(Key::plain(vk::DOWN));
    b.key(Key::plain(vk::DOWN));
    // "Reopen closed tab" is disabled and skipped.
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::Open(Page::History)]);
    assert!(!b.has(MENU.with(1)));
    b.key(Key::plain(vk::F10));
    // The first one is "Search tabs".
    b.key(Key::plain(u32::from(b'S')));
    b.key(Key::plain(u32::from(b'S')));
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::Open(Page::Settings)]);
    b.key(Key::plain(vk::F10));
    b.key(Key::plain(vk::ESCAPE));
    assert!(!b.has(MENU.with(1)));
    assert_eq!(b.take(), []);
}

#[test]
fn a_menu_opened_from_a_page_gives_the_keyboard_back() {
    let mut b = Bench::new(four());
    b.click(Id::new("more"));
    assert!(b.rt.take_effects().contains(&Effect::TakeKeyboard));
    b.activate();
    // A press outside closes the menu and does nothing else.
    b.press(point(300.0, 500.0), Button::Left);
    assert!(!b.has(MENU.with(1)));
    assert_eq!(b.take(), [Command::FocusContent]);
}

#[test]
fn a_tab_menu_offers_what_the_tab_can_do() {
    let mut b = Bench::new(four());
    b.show(|v| v.tabs[0].pinned = true);
    let at = b.rect(tabs::id(TabId(3))).center();
    b.press(at, Button::Right);
    let labels: Vec<String> =
        b.rt.app
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .filter_map(|i| match i {
                crate::menu::Item::Entry { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect();
    assert_eq!(
        labels,
        [
            "Pin tab",
            "Duplicate tab",
            "Mute tab",
            "Copy address",
            "Put tab to sleep…",
            "Never put this site to sleep",
            "Add to new group…",
            "Close tab",
            "Close other tabs",
            "Close tabs to the right"
        ]
    );
    // "Close other tabs" spares the pinned one.
    let index = 9;
    b.click(MENU.with(index + 1));
    assert_eq!(
        b.take(),
        [
            Command::FocusContent,
            Command::CloseTab(TabId(2)),
            Command::CloseTab(TabId(4))
        ]
    );
}

#[test]
fn clearing_history_asks_first_and_defaults_to_no() {
    let mut view = four();
    view.tabs[1] = own(2, Page::History, "History");
    view.history = visits(&[("A", "https://a.test/"), ("B", "https://b.test/")]);
    let mut b = Bench::new(view);
    b.activate();
    b.click(Id::new("history.clear"));
    assert!(b.rt.is_modal());
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [], "the first button keeps everything");
    b.rt.send(Msg::Ask(Dialog::ClearHistory));
    b.settle();
    b.key(Key::plain(vk::TAB));
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::ClearHistory]);
    assert!(!b.rt.is_modal());
}

#[test]
fn history_entries_and_days_can_be_removed() {
    let mut view = four();
    view.tabs[1] = own(2, Page::History, "History");
    view.history = visits(&[("A", "https://a.test/"), ("B", "https://b.test/")]);
    let mut b = Bench::new(view);
    b.activate();
    let row = |i: u64| Id::new("link.row").with(i);
    let gone = |url: &str| Command::RemoveVisit {
        url: url.into(),
        day: 20_818,
    };
    b.hover(row(2));
    b.click(row(2).with(1));
    assert_eq!(b.take(), [gone("https://b.test/")]);
    b.rt.with(|_, cx| cx.focus(row(1)));
    b.key(Key::plain(vk::DELETE));
    assert_eq!(b.take(), [gone("https://a.test/")]);
    b.click(row(0).with(1));
    assert_eq!(b.take(), [], "a whole day needs a second answer");
    b.key(Key::plain(vk::TAB));
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::RemoveDay(20_818)]);
}

#[test]
fn a_bookmark_is_edited_in_a_form() {
    let mut view = four();
    view.tabs[1] = own(2, Page::Bookmarks, "Bookmarks");
    view.bookmarks = links(&[("Iron", "https://iron.test/")]);
    let mut b = Bench::new(view);
    b.activate();
    b.rt.with(|_, cx| cx.focus(Id::new("link.row").with(0)));
    b.key(Key::plain(crate::form::F2));
    assert!(b.rt.is_modal());
    b.write("Rust");
    b.key(Key::plain(vk::TAB));
    b.write("no address");
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [], "a wrong address keeps the form open");
    assert!(b.rt.is_modal());
    b.key(Key::plain(0x41).ctrl());
    b.write("rust.test/x");
    b.key(Key::plain(vk::TAB));
    b.write("Work");
    b.key(Key::plain(vk::RETURN));
    assert_eq!(
        b.take(),
        [Command::EditBookmark {
            url: "https://iron.test/".into(),
            to: Bookmark {
                title: "Rust".into(),
                url: "https://rust.test/x".into(),
                folder: "Work".into(),
            },
        }]
    );
    assert!(!b.rt.is_modal());
    b.click(Id::new("import"));
    assert_eq!(b.take(), [Command::FindBrowsers]);
}

#[test]
fn an_import_starts_only_with_a_browser_and_a_choice() {
    let form = |i: u64| crate::form::FORM.with(i);
    let open = |view| {
        let mut b = Bench::new(view);
        b.activate();
        b.rt.with(|_, cx| cx.send(Msg::Import));
        b.settle();
        b
    };
    let mut b = open(four());
    assert!(b.rt.is_modal());
    b.click(form(3));
    assert_eq!(b.take(), [Command::ImportBookmarks]);
    assert!(!b.rt.is_modal());

    let found = |name: &str, history| ferrum_contract::BrowserProfile {
        name: name.into(),
        bookmarks: true,
        history,
    };
    let mut view = four();
    view.browsers = [found("Brave", true), found("Opera", false)].into();
    let mut b = open(view.clone());
    b.click(form(2));
    assert!(b.take().is_empty(), "nothing was chosen");
    b.click(form(50));
    b.click(form(51));
    b.click(form(101));
    b.click(form(2));
    assert!(b.take().is_empty(), "Opera has no history here");
    b.click(form(100));
    b.click(form(2));
    assert_eq!(
        b.take(),
        [Command::ImportFrom {
            browser: 0,
            bookmarks: true,
            history: true,
        }]
    );
    assert!(!b.rt.is_modal());
    // A long list scrolls and leaves the buttons in the window.
    view.browsers = (0..40)
        .map(|i| found(&format!("Browser {i}"), true))
        .collect();
    let b = open(view);
    assert!(b.rt.ui.rect(form(2)).unwrap().bottom() < 800.0);
}

#[test]
fn clearing_offers_choices_and_needs_one() {
    let mut b = Bench::new(four());
    b.activate();
    b.click(crate::app::ADDRESS);
    b.key(Key::plain(vk::DELETE).ctrl().shift());
    assert!(b.rt.is_modal());
    let choice = |i: u64| crate::form::FORM.with(50 + i);
    assert_eq!(
        b.focused(),
        choice(0),
        "nothing is cleared by the first key"
    );
    b.key(Key::plain(vk::SPACE));
    b.click(choice(2));
    let clear = |b: &mut Bench| b.click(crate::form::FORM.with(2));
    b.click(choice(1));
    clear(&mut b);
    assert_eq!(b.take(), [], "nothing was chosen");
    b.click(choice(1));
    clear(&mut b);
    let what = ClearData {
        cookies: true,
        ..Default::default()
    };
    assert_eq!(b.take(), [Command::Clear(what)]);
    assert!(!b.rt.is_modal());
}

#[test]
fn the_shield_counts_and_protection_has_an_exception_per_site() {
    let mut view = four();
    view.tabs[1].blocked = 2;
    let mut b = Bench::new(view);
    b.activate();
    b.click(crate::shield::SHIELD);
    let count = match &b.rt.app.menu.as_ref().unwrap().items[0] {
        crate::menu::Item::Entry { label, .. } => label.clone(),
        _ => String::new(),
    };
    assert_eq!(count, "2 tracker requests blocked");
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::ToggleProtection]);
}

fn grouped(layout: Layout, collapsed: bool) -> Snapshot {
    let mut view = four();
    let id = GroupId(1);
    view.active = TabId(4);
    view.settings.layout = layout;
    view.tabs[1].group = Some(id);
    view.tabs[2].group = Some(id);
    view.groups = vec![Group {
        id,
        name: "Work".into(),
        color: GroupColor::Green,
        collapsed,
    }]
    .into();
    view
}

#[test]
fn a_group_has_a_name_among_its_tabs_and_can_hide_them() {
    let head = crate::groups::id(GroupId(1));
    for layout in [Layout::Horizontal, Layout::Left, Layout::Right] {
        let mut b = Bench::new(grouped(layout, false));
        b.activate();
        let along = |r: Rect| {
            if layout == Layout::Horizontal {
                r.x
            } else {
                r.y
            }
        };
        let tab = |b: &Bench, id| along(b.rect(tabs::id(TabId(id))));
        assert!(tab(&b, 1) < along(b.rect(head)) && along(b.rect(head)) < tab(&b, 2));
        let before = tab(&b, 4);
        b.click(head);
        let sent = b.take();
        let [Command::EditGroup(group)] = &sent[..] else {
            panic!("{sent:?}");
        };
        assert!(group.collapsed);
        let next = grouped(layout, true);
        b.show(|v| *v = next);
        assert!(!b.has(tabs::id(TabId(2))) && !b.has(tabs::id(TabId(3))));
        if layout != Layout::Horizontal {
            assert!(tab(&b, 4) < before);
        }
    }
}

#[test]
fn a_tab_is_dragged_into_a_group_and_past_a_collapsed_one() {
    let mut b = Bench::new(grouped(Layout::Left, false));
    b.activate();
    let drag = |b: &mut Bench, from: TabId, to: f32| {
        let at = b.rect(tabs::id(from)).center();
        b.rt.pointer_down(at, Button::Left, 1, false);
        b.rt.pointer_moved(point(at.x, (at.y + to) / 2.0));
        b.settle();
        b.rt.pointer_moved(point(at.x, to));
        b.settle();
        b.rt.pointer_up(point(at.x, to), Button::Left);
        b.settle();
        b.take()
    };
    let second = b.rect(tabs::id(TabId(3))).center().y;
    let sent = drag(&mut b, TabId(4), second);
    assert!(sent.contains(&Command::Move(TabId(4), 2)), "{sent:?}");
    assert_eq!(b.rt.app.view.tabs[2].group, Some(GroupId(1)));

    let mut b = Bench::new(grouped(Layout::Left, true));
    b.activate();
    let first = b.rect(tabs::id(TabId(1))).center().y;
    let sent = drag(&mut b, TabId(4), first + 20.0);
    assert!(sent.contains(&Command::Move(TabId(4), 1)), "{sent:?}");
    assert_eq!(b.rt.app.view.tabs[1].group, None);
}

#[test]
fn groups_are_made_and_changed_from_menus() {
    let mut b = Bench::new(grouped(Layout::Horizontal, false));
    b.activate();
    let labels = |b: &Bench| -> Vec<String> {
        let items = &b.rt.app.menu.as_ref().unwrap().items;
        let name = |i: &crate::menu::Item| match i {
            crate::menu::Item::Entry { label, .. } => Some(label.clone()),
            _ => None,
        };
        items.iter().filter_map(name).collect()
    };
    let open = |b: &mut Bench, id| {
        let at = b.rect(id).center();
        b.press(at, Button::Right);
    };
    open(&mut b, tabs::id(TabId(1)));
    assert!(labels(&b).contains(&"Add to “Work”".to_owned()));
    b.key(Key::plain(vk::ESCAPE));
    open(&mut b, tabs::id(TabId(2)));
    assert!(labels(&b).contains(&"Remove from group".to_owned()));
    b.key(Key::plain(vk::ESCAPE));
    open(&mut b, crate::groups::id(GroupId(1)));
    assert_eq!(
        labels(&b),
        [
            "Hide tabs",
            "Name and colour…",
            "Move group left",
            "Move group right",
            "Ungroup tabs",
            "Close 2 tabs"
        ]
    );
    b.key(Key::plain(u32::from(b'N')));
    b.key(Key::plain(vk::RETURN));
    b.take();
    b.write("Work more");
    b.click(Id::new("swatch").with(4));
    b.click(crate::form::FORM.with(2));
    let sent = b.take();
    let [Command::EditGroup(group)] = &sent[..] else {
        panic!("{sent:?}");
    };
    assert_eq!((&*group.name, group.color), ("Work more", GroupColor::Red));
}

#[test]
fn a_dns_server_is_checked_before_it_is_used() {
    let mut b = Bench::new(four());
    b.activate();
    b.rt.with(|app, cx| {
        let subject = crate::form::Subject::Dns(String::new());
        ferrum_ui::runtime::App::update(app, Msg::Form(subject), cx);
    });
    b.settle();
    let save = |b: &mut Bench| b.click(crate::form::FORM.with(2));
    b.write("http://dns.example.org/");
    save(&mut b);
    assert_eq!(b.take(), []);
    b.click(crate::form::FORM.with(10));
    b.key(Key::plain(u32::from(b'A')).ctrl());
    b.write("dns.example.org/query");
    save(&mut b);
    let server = "https://dns.example.org/query".to_owned();
    assert_eq!(b.take(), [Command::SetDns(server)]);
}

#[test]
fn find_follows_typing_and_returns_to_the_page() {
    let mut b = Bench::new(four());
    b.activate();
    b.show(|v| v.tabs[1].find = Some(FindState::default()));
    b.rt.with(|app, cx| app.focus_find(cx));
    b.settle();
    assert_eq!(b.focused(), FIND);
    b.write("ox");
    let last = b.take().pop();
    assert_eq!(
        last,
        Some(Command::Find {
            text: "ox".into(),
            forward: true,
            match_case: false
        })
    );
    b.key(Key::plain(vk::RETURN).shift());
    assert_eq!(
        b.take(),
        [Command::Find {
            text: "ox".into(),
            forward: false,
            match_case: false
        }]
    );
    let next = Id::new("find.bar").with(3);
    b.click(next);
    assert_eq!(b.focused(), FIND, "typing goes on after a click");
    b.take();
    // Another tab does not show this search, and coming back brings it again.
    b.show(|v| v.active = TabId(3));
    assert!(!b.has(FIND));
    b.show(|v| v.active = TabId(2));
    assert_eq!(b.rt.app.finder.editor.text(), "ox");
    b.rt.with(|app, cx| app.focus_find(cx));
    b.settle();
    b.key(Key::plain(vk::ESCAPE));
    assert_eq!(b.take(), [Command::StopFind]);
    b.show(|v| v.tabs[1].find = None);
    assert!(!b.has(FIND));
    // The bar lies above the page and never moves it.
    assert!(!b.take().contains(&Command::LayoutChanged));
}

#[test]
fn the_layout_switches_live_and_moves_the_page_once() {
    let mut b = Bench::new(four());
    let before = b.rt.app.pixels(b.rt.app.frame.content);
    assert_eq!((before.x, before.width), (6, 1188));
    b.show(|v| v.settings.layout = Layout::Left);
    let left = b.rt.app.pixels(b.rt.app.frame.content);
    assert_eq!((left.x, left.width), (232, 962));
    assert_eq!(left.y + left.height, 794, "the gap below the page");
    assert_eq!(b.take(), [Command::LayoutChanged]);
    b.show(|v| v.settings.layout = Layout::Right);
    let right = b.rt.app.pixels(b.rt.app.frame.content);
    assert_eq!((right.x, right.width), (6, 962));
    b.take();
    // Collapsing gives the space back at once, expanding takes it at the end.
    b.show(|v| v.settings.sidebar_collapsed = true);
    assert_eq!(b.take(), [Command::LayoutChanged]);
    b.rt.with(|app, cx| {
        let mut view = app.view.clone();
        view.settings.sidebar_collapsed = false;
        app.show(&view, cx);
    });
    b.now += Duration::from_millis(16);
    b.rt.frame(b.now);
    assert_eq!(b.take(), []);
    b.settle();
    assert_eq!(b.take(), [Command::LayoutChanged]);
}

#[test]
fn the_sidebar_resizes_with_its_edge() {
    let mut view = four();
    view.settings.layout = Layout::Left;
    let mut b = Bench::new(view);
    let edge = Id::new("sidebar.edge");
    let at = b.rect(edge).center();
    b.rt.pointer_down(at, Button::Left, 1, false);
    b.rt.pointer_moved(point(at.x + 60.0, at.y));
    b.settle();
    assert!((b.rect(SIDEBAR).w - 292.0).abs() < 2.0);
    b.rt.pointer_up(point(at.x + 60.0, at.y), Button::Left);
    b.settle();
    let sent = b.take();
    let Some(Command::SetSettings(settings)) =
        sent.iter().find(|c| matches!(c, Command::SetSettings(_)))
    else {
        panic!("{sent:?}");
    };
    assert!((291..=293).contains(&settings.sidebar_width));
    assert!(!settings.sidebar_collapsed);
    // Dragged to nothing it keeps its icons.
    let at = b.rect(edge).center();
    b.rt.pointer_down(at, Button::Left, 1, false);
    b.rt.pointer_moved(point(30.0, at.y));
    b.rt.pointer_up(point(30.0, at.y), Button::Left);
    b.settle();
    assert_eq!(b.rect(SIDEBAR).w, crate::app::RAIL);
}

#[test]
fn every_setting_changes_something_and_can_be_found() {
    let mut view = four();
    view.tabs[1] = own(2, Page::Settings, "Settings");
    view.settings.layout = Layout::Left;
    let mut b = Bench::new(view);
    b.activate();
    b.rt.with(|app, cx| app.focus_content(cx));
    b.settle();
    assert_eq!(b.focused(), SEARCH);
    let now = b.rt.app.view.settings;
    for row in b.rt.app.settings_rows() {
        use crate::pages::settings::Control;
        let messages: Vec<Msg> = match row.control {
            Control::Segments(options) => {
                assert_eq!(options.iter().filter(|o| o.1).count(), 1, "{}", row.title);
                options.into_iter().filter(|o| !o.1).map(|o| o.2).collect()
            }
            Control::Switch(_, message) => vec![message],
            _ => continue,
        };
        for message in messages {
            if matches!(message, Msg::Form(_)) {
                continue;
            }
            let Msg::Do(Command::SetSettings(next)) = message else {
                panic!("{} has no effect", row.title);
            };
            assert_ne!(next, now, "{}", row.title);
        }
    }
    b.write("graphics");
    let hardware = Id::new("setting").with(Id::new("Hardware acceleration").0);
    let theme = Id::new("setting").with(Id::new("Theme").0);
    assert!(b.has(hardware) && !b.has(theme));
    b.click(hardware);
    assert!(matches!(
        b.take()[..],
        [Command::SetSettings(Settings {
            hardware_acceleration: false,
            ..
        })]
    ));
    b.key(Key::plain(u32::from(b'F')).ctrl());
    b.key(Key::plain(vk::ESCAPE));
    assert!(b.has(theme));
}

#[test]
fn the_edge_of_the_sidebar_moves_with_arrow_keys() {
    for (layout, wider) in [(Layout::Left, vk::RIGHT), (Layout::Right, vk::LEFT)] {
        let mut view = four();
        view.settings.layout = layout;
        let mut b = Bench::new(view);
        b.activate();
        b.rt.with(|_, cx| cx.focus_visibly(Id::new("sidebar.edge")));
        b.settle();
        b.key(Key::plain(wider));
        let sent = b.take();
        assert!(
            matches!(
                sent[..],
                [Command::SetSettings(Settings {
                    sidebar_width: 240,
                    ..
                })]
            ),
            "{layout:?} {sent:?}"
        );
    }
}

#[test]
fn bookmarks_filter_open_and_can_be_removed() {
    let mut view = four();
    view.tabs[1] = own(2, Page::Bookmarks, "Bookmarks");
    view.bookmarks = links(&[
        ("The Rust Book", "https://doc.rust-lang.org/book/"),
        ("Iron", "https://en.wikipedia.org/wiki/Iron"),
    ]);
    let mut b = Bench::new(view);
    b.activate();
    let row = Id::new("link.row");
    assert!(b.has(row.with(1)));
    b.hover(row.with(1));
    b.click(row.with(1).with(1));
    assert_eq!(
        b.take(),
        [Command::RemoveBookmark(
            "https://en.wikipedia.org/wiki/Iron".into()
        )]
    );
    b.rt.with(|_, cx| cx.focus_visibly(row.with(0)));
    b.settle();
    b.key(Key::plain(vk::DELETE));
    assert_eq!(
        b.take(),
        [Command::RemoveBookmark(
            "https://doc.rust-lang.org/book/".into()
        )]
    );
    // Ctrl+F searches the list instead of a page.
    b.key(Key::plain(u32::from(b'F')).ctrl());
    assert_eq!(b.focused(), SEARCH);
    b.write("rust");
    assert!(b.has(row.with(0)) && !b.has(row.with(1)));
    b.click(row.with(0));
    assert_eq!(
        b.take(),
        [Command::Submit("https://doc.rust-lang.org/book/".into())]
    );
}

#[test]
fn long_lists_only_build_visible_rows() {
    let mut view = four();
    view.tabs[1] = own(2, Page::History, "History");
    view.history = (0..500)
        .map(|i| {
            Arc::new(PageVisit {
                title: format!("Entry {i}").into(),
                url: format!("https://site{i}.test/").into(),
                ..Default::default()
            })
        })
        .collect();
    let mut b = Bench::new(view);
    let row = |i: u64| Id::new("link.row").with(i);
    // The first line names the day.
    assert!(b.has(row(1)) && !b.has(row(200)));
    b.rt.with(|_, cx| cx.scroll_to(PAGE, 200.0 * 38.0));
    b.settle();
    assert!(!b.has(row(1)) && b.has(row(205)));
}

#[test]
fn a_new_tab_has_exactly_one_address_field() {
    let mut view = four();
    view.tabs[1] = own(2, Page::NewTab, "New tab");
    view.sites = vec![Site {
        title: "Iron".into(),
        url: "https://en.wikipedia.org/wiki/Iron".into(),
        pinned: false,
    }]
    .into();
    let mut b = Bench::new(view);
    let field = b.rect(ADDRESS_BOX);
    assert!(field.y > b.rt.app.frame.toolbar.bottom());
    b.rt.with(|app, cx| app.focus_address(cx));
    b.activate();
    assert_eq!(b.focused(), ADDRESS);
    b.click(Id::new("site").with(0));
    assert_eq!(
        b.take(),
        [Command::Submit("https://en.wikipedia.org/wiki/Iron".into())]
    );
    // The menu of a tile keeps the site there.
    let at = b.rect(Id::new("site").with(0)).center();
    b.press(at, Button::Right);
    b.key(Key::plain(vk::RETURN));
    assert!(matches!(
        &b.take()[..],
        [Command::PinSite { old: None, site }] if site.title == "Iron"
    ));
}

#[test]
fn tabs_are_found_by_words_and_closed_ones_come_back() {
    use crate::tabsearch::{FIELD, Found, find};
    let mut view = four();
    view.closed = vec![ClosedTab {
        id: 7,
        title: "Rust by example".into(),
        url: "https://closed.test/".into(),
    }]
    .into();
    let open = |id| Found::Open(TabId(id));
    assert_eq!(find(&view, "rust"), [open(2), Found::Closed(7)]);
    assert_eq!(find(&view, "test router"), [open(3)]);
    assert_eq!(find(&view, "").len(), 5);
    let mut b = Bench::new(view);
    b.activate();
    let search = Key::plain(u32::from(b'A')).ctrl().shift();
    b.key(search);
    assert!(b.rt.is_modal());
    assert_eq!(b.focused(), FIELD);
    b.key(Key::plain(vk::DOWN));
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::Select(TabId(3))], "starts at this tab");
    assert!(!b.rt.is_modal());
    // Also while another field has the keyboard.
    b.rt.with(|app, cx| app.focus_address(cx));
    b.key(search);
    b.write("example");
    b.key(Key::plain(vk::UP));
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::ReopenClosed(7)]);
    b.key(search);
    b.write("nothing like this");
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), []);
    b.key(Key::plain(vk::ESCAPE));
    assert!(!b.rt.is_modal());
}

#[test]
fn an_own_search_engine_and_shortcuts_are_entered_in_forms() {
    use crate::form::{FORM, Subject};
    let mut b = Bench::new(four());
    b.activate();
    let open = |b: &mut Bench, subject| {
        b.rt.with(|app, cx| ferrum_ui::runtime::App::update(app, Msg::Form(subject), cx));
        b.settle();
    };
    open(&mut b, Subject::Search(String::new()));
    b.write("https://find.test/?q=%s");
    b.key(Key::plain(vk::RETURN));
    let template = "https://find.test/?q=%s".to_owned();
    assert_eq!(b.take(), [Command::SetSearch(template)]);
    open(&mut b, Subject::Shortcut(None));
    b.write("Mine");
    b.click(FORM.with(2));
    assert_eq!(b.take(), [], "there is no address yet");
    b.click(FORM.with(11));
    b.write("mine.test");
    b.key(Key::plain(vk::RETURN));
    assert!(matches!(
        &b.take()[..],
        [Command::PinSite { old: None, site }] if site.url == "https://mine.test/"
    ));
}

#[test]
fn an_error_page_offers_only_what_is_possible() {
    let mut view = four();
    view.tabs[1] = Tab {
        page: Page::Error,
        title: "This site can’t be reached".into(),
        error: Some("The address was not found.".into()),
        url: String::new(),
        can_go_back: false,
        ..view.tabs[1].clone()
    };
    let mut b = Bench::new(view);
    assert!(!b.has(Id::new("error.retry")) && !b.has(Id::new("error.back")));
    b.show(|v| v.tabs[1].url = "https://gone.test/".into());
    b.click(Id::new("error.retry"));
    assert_eq!(b.take(), [Command::Reload]);
}

#[test]
fn hints_appear_after_a_pause_and_hide_on_use() {
    let mut b = Bench::new(four());
    let hint = Id::new("hint");
    b.hover(Id::new("plus"));
    assert!(b.rt.ui.hint().is_none());
    b.wait(600);
    let (_, text) = b.rt.ui.hint().unwrap();
    assert_eq!(&*text, "New tab  (Ctrl+T)");
    b.click(Id::new("plus"));
    assert!(b.rt.ui.hint().is_none());
    let _ = hint;
}

#[test]
fn tab_reaches_the_controls_and_leaves_for_the_page() {
    let mut b = Bench::new(four());
    b.activate();
    let mut seen = Vec::new();
    for _ in 0..40 {
        b.key(Key::plain(vk::TAB));
        if b.take().contains(&Command::FocusContent) {
            break;
        }
        seen.push(b.focused());
    }
    for id in [
        tabs::id(TabId(2)),
        Id::new("plus"),
        Id::new("back"),
        ADDRESS,
        Id::new("star"),
        Id::new("more"),
    ] {
        assert!(seen.contains(&id), "{id:?}");
    }
    // Only one stop for all tabs. Arrows move between them.
    assert!(!seen.contains(&tabs::id(TabId(3))));
}

#[test]
fn arrows_move_between_tabs_and_return_selects() {
    let mut b = Bench::new(four());
    b.activate();
    b.rt.with(|_, cx| cx.focus_visibly(tabs::id(TabId(2))));
    b.settle();
    b.key(Key::plain(vk::RIGHT));
    assert_eq!(b.focused(), tabs::id(TabId(3)));
    b.key(Key::plain(vk::RETURN));
    assert_eq!(b.take(), [Command::Select(TabId(3))]);
    b.key(Key::plain(vk::DELETE));
    assert_eq!(b.take(), [Command::CloseTab(TabId(3))]);
    b.key(Key::plain(vk::APPS));
    assert!(b.has(MENU.with(1)));
}

#[test]
fn a_message_goes_away_by_itself() {
    let mut b = Bench::new(four());
    b.show(|v| v.status = Some("Downloads are not available yet.".into()));
    assert!(b.rt.app.toast.is_some());
    b.wait(6100);
    assert!(b.rt.app.toast.is_none());
    // The same state does not show the message again.
    b.show(|v| v.can_reopen = true);
    assert!(b.rt.app.toast.is_none());
}

#[test]
fn reduced_motion_shows_the_result_at_once() {
    let mut view = four();
    view.settings.motion = Motion::Reduced;
    view.settings.layout = Layout::Left;
    let mut b = Bench::new(view);
    b.rt.with(|app, cx| {
        let mut view = app.view.clone();
        view.settings.sidebar_collapsed = true;
        app.show(&view, cx);
    });
    b.now += Duration::from_millis(16);
    b.rt.frame(b.now);
    assert!(!b.rt.is_moving());
    assert_eq!(b.rect(SIDEBAR).w, crate::app::RAIL);
}

#[test]
fn reduced_motion_holds_for_everything_above_a_page_and_in_groups() {
    for layout in [Layout::Horizontal, Layout::Left, Layout::Right] {
        let mut view = grouped(layout, false);
        view.settings.motion = Motion::Reduced;
        let mut b = Bench::new(view);
        b.activate();
        let once = |b: &mut Bench, what: &str| {
            b.now += Duration::from_millis(16);
            b.rt.frame(b.now);
            assert!(!b.rt.is_moving(), "{what} moves");
        };
        b.rt.with(|app, cx| app.open_tab_search(cx));
        once(&mut b, "the search for tabs");
        assert!(b.has(crate::tabsearch::TABS));
        b.key(Key::plain(vk::ESCAPE));
        b.rt.send(Msg::Form(crate::form::Subject::ClearData));
        once(&mut b, "a form");
        assert!(b.has(crate::form::FORM));
        b.key(Key::plain(vk::ESCAPE));
        b.rt.send(Msg::ShieldMenu);
        once(&mut b, "the menu of the shield");
        assert!(b.has(MENU));
        b.key(Key::plain(vk::ESCAPE));
        let next = grouped(layout, true);
        b.rt.with(|app, cx| {
            let mut view = app.view.clone();
            view.groups = next.groups;
            app.show(&view, cx);
        });
        once(&mut b, "a group");
        assert!(!b.has(tabs::id(TabId(2))));
    }
}

#[test]
fn a_group_is_usable_with_the_keyboard() {
    let mut b = Bench::new(grouped(Layout::Left, false));
    b.activate();
    let head = crate::groups::id(GroupId(1));
    b.rt.with(|_, cx| cx.focus_visibly(tabs::id(TabId(2))));
    b.key(Key::plain(vk::UP));
    assert_eq!(b.focused(), head, "the name is before its first tab");
    b.key(Key::plain(vk::RETURN));
    assert!(matches!(&b.take()[..], [Command::EditGroup(g)] if g.collapsed));
    b.key(Key::plain(vk::APPS));
    assert!(b.rt.app.menu.is_some());
    b.key(Key::plain(vk::ESCAPE));
    assert_eq!(b.focused(), head, "the menu gives the keyboard back");
}

#[test]
fn any_hue_can_be_the_accent() {
    let mut view = four();
    view.tabs[1] = own(2, Page::Settings, "Settings");
    let mut b = Bench::new(view);
    let hue = Id::new("setting").with(Id::new("Custom accent").0).with(1);
    let bar = b.rect(hue);
    let accents = |sent: Vec<Command>| -> Vec<Accent> {
        let accent = |c| match c {
            Command::SetSettings(s) => Some(s.accent),
            _ => None,
        };
        sent.into_iter().filter_map(accent).collect()
    };
    let at = |part: f32| point(bar.x + bar.w * part, bar.center().y);
    let before = b.rt.app.c.accent;
    b.rt.pointer_down(at(0.25), Button::Left, 1, false);
    b.settle();
    let green = crate::theme::accent_of_hue(90.0);
    assert_eq!(accents(b.take()), [green]);
    b.rt.pointer_moved(at(0.5));
    b.settle();
    assert_ne!(b.rt.app.c.accent, before, "seen while it is dragged");
    assert_eq!(b.take(), [], "and saved at the end");
    b.rt.pointer_up(at(0.5), Button::Left);
    b.settle();
    assert_eq!(
        accents(b.take()),
        [crate::theme::accent_of_hue(180.0)],
        "once"
    );
    b.activate();
    b.rt.with(|_, cx| cx.focus_visibly(hue));
    b.settle();
    b.key(Key::plain(vk::RIGHT));
    assert_eq!(accents(b.take()).len(), 1);
}

#[test]
fn a_section_name_scrolls_to_its_settings() {
    let mut view = four();
    view.tabs[1] = own(2, Page::Settings, "Settings");
    let mut b = Bench::new(view);
    let heading = Id::new("Privacy");
    let before = b.rect(heading).y;
    let link = Id::new("section").with(heading.0);
    let place = b.rect(link);
    b.click(link);
    let page = b.rt.app.frame.content;
    assert!(b.rect(heading).y < before && b.rect(heading).y >= page.y);
    assert_eq!(b.rect(link), place, "the names stay in place");
}

#[test]
fn a_small_window_narrows_the_sidebar_and_a_maximized_one_has_no_frame() {
    let mut view = four();
    view.settings.layout = Layout::Left;
    view.settings.sidebar_width = 480;
    let mut b = Bench::new(view);
    assert_eq!(b.rect(SIDEBAR).w, 480.0);
    b.rt.set_window(size(640.0, 430.0), 1.0, rect(0.0, 0.0, 1200.0, 800.0));
    b.settle();
    assert_eq!(b.rect(SIDEBAR).w, crate::app::RAIL);
    assert!(b.rect(ADDRESS).w > 90.0, "the host can be read");
    b.rt.set_window(size(1200.0, 800.0), 1.0, rect(0.0, 0.0, 1200.0, 800.0));
    b.rt.set_maximized(true);
    b.settle();
    let page = b.rt.app.frame.content;
    assert_eq!(
        (page.x, page.right(), page.bottom()),
        (480.0, 1200.0, 800.0)
    );
}

#[test]
fn the_highlight_slides_and_neighbours_follow() {
    let mut b = Bench::new(four());
    let last = b.rect(tabs::id(TabId(4)));
    let step = |b: &mut Bench| {
        b.now += Duration::from_millis(16);
        b.rt.frame(b.now);
    };
    b.rt.with(|app, cx| {
        let mut view = app.view.clone();
        view.active = TabId(4);
        app.show(&view, cx);
    });
    step(&mut b);
    step(&mut b);
    assert!(b.rt.is_moving(), "the highlight is on its way");
    b.settle();
    b.rt.with(|app, cx| {
        let mut view = app.view.clone();
        view.tabs.remove(0);
        app.show(&view, cx);
    });
    step(&mut b);
    step(&mut b);
    let between = b.rect(tabs::id(TabId(4))).x;
    b.settle();
    let end = b.rect(tabs::id(TabId(4))).x;
    assert!(
        end < between && between < last.x,
        "{end} {between} {last:?}"
    );
    // At rest nothing asks for another frame.
    assert!(!b.rt.is_moving() && !b.rt.needs_frame());
}

#[test]
fn the_sidebar_tells_only_known_memory_and_collapses() {
    let mut view = four();
    view.settings.layout = Layout::Left;
    let mut b = Bench::new(view);
    assert!(!b.has(Id::new("tally")));
    b.show(|v| v.metrics.private_bytes = Reading::Measured(300 << 20));
    assert!(b.has(Id::new("tally")));
    b.click(Id::new("collapse"));
    assert!(matches!(
        b.take()[..],
        [Command::SetSettings(Settings {
            sidebar_collapsed: true,
            ..
        })]
    ));
}

#[test]
fn closing_the_window_and_system_changes_reach_the_shell() {
    let mut b = Bench::new(four());
    b.rt.event(Event::CloseRequested);
    assert_eq!(b.take(), [Command::CloseWindow]);
    b.rt.event(Event::SystemChanged);
    b.settle();
}

// Time from an event to the finished picture, only of what changed:
// cargo test --release -p ferrum-shell frame_times -- --ignored --nocapture
#[test]
#[ignore = "measures time"]
fn frame_times() {
    type Act = fn(&mut Bench, usize);
    let select: Act = |b, i| {
        let mut view = b.rt.app.view.clone();
        view.active = TabId([4, 5, 7][i % 3]);
        b.rt.with(|app, cx| app.show(&view, cx));
    };
    let toggle: Act = |b, _| {
        let mut view = b.rt.app.view.clone();
        view.settings.sidebar_collapsed ^= true;
        b.rt.with(|app, cx| app.show(&view, cx));
    };
    let page: Act = |b, i| {
        let mut view = b.rt.app.view.clone();
        let (page, name) = [(Page::Settings, "Settings"), (Page::History, "History")][i % 2];
        open(&mut view, page, name);
        b.rt.with(|app, cx| app.show(&view, cx));
    };
    let hover: Act = |b, i| {
        let at = b.rect(tabs::id(TabId([3, 6, 8][i % 3]))).center();
        b.rt.pointer_moved(at);
    };
    let menu: Act = |b, _| {
        b.rt.key(Key::plain(vk::F10));
    };
    for (name, layout, act) in [
        ("hover a tab", Layout::Horizontal, hover),
        ("select a tab", Layout::Horizontal, select),
        ("select a tab", Layout::Left, select),
        ("slide the sidebar", Layout::Left, toggle),
        ("open a page", Layout::Left, page),
        ("open a menu", Layout::Left, menu),
    ] {
        let mut view = rich();
        view.settings.layout = layout;
        let mut b = Bench::with(view, DARK, 1600.0, 1000.0, 1.5);
        let mut meter = Meter::new(2400, 1500).unwrap();
        b.activate();
        meter.paint(&mut b.rt).unwrap();
        let (mut times, mut pixels, mut most) = (Vec::new(), 0.0, 0);
        for i in 0..40 {
            act(&mut b, i);
            let mut frames = 0;
            loop {
                b.now += Duration::from_millis(7);
                let start = Instant::now();
                b.rt.frame(b.now);
                let painted = meter.paint(&mut b.rt).unwrap();
                times.push(start.elapsed().as_secs_f64() * 1000.0);
                pixels += painted;
                frames += 1;
                if !b.rt.is_moving() || frames > 400 {
                    break;
                }
            }
            most = most.max(frames);
        }
        times.sort_by(f64::total_cmp);
        let at = |part: f64| times[(times.len() as f64 * part) as usize];
        println!(
            "{name:18} {layout:?}: p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms, {most} frames, \
             {:.1} % of the window per frame",
            at(0.5),
            at(0.95),
            times[times.len() - 1],
            pixels / times.len() as f32 / 36_000.0,
        );
    }
}

// Pictures for design review: FERRUM_GALLERY=<directory> cargo test -p ferrum-shell gallery

fn rich() -> Snapshot {
    let mut mail = web(1, "Inbox (3)", "https://mail.example/inbox");
    mail.pinned = true;
    mail.favicon = icon(0xd0_5a_4a);
    let mut chat = web(2, "Team chat", "https://chat.example/");
    chat.pinned = true;
    chat.muted = true;
    chat.favicon = icon(0x55_a0_7a);
    let mut wiki = web(3, "Iron - Wikipedia", "https://en.wikipedia.org/wiki/Iron");
    wiki.favicon = icon(0x9a_9c_a0);
    let mut rust = web(
        4,
        "std::vec::Vec - Rust documentation of the standard library",
        "https://doc.rust-lang.org/std/vec/struct.Vec.html",
    );
    rust.lifecycle = Lifecycle::Active;
    rust.can_go_forward = false;
    rust.bookmarked = true;
    rust.favicon = icon(0xb8_86_66);
    rust.blocked = 12;
    let mut load = web(5, "Loading a large page", "https://example.com/large");
    load.loading = true;
    load.progress = 0.62;
    let mut asleep = web(6, "Sleeping documentation page", "https://docs.example/");
    asleep.lifecycle = Lifecycle::Discarded;
    asleep.favicon = icon(0x7f_a3_d8);
    let mut frozen = web(7, "Frozen background page", "https://news.example/");
    frozen.lifecycle = Lifecycle::Frozen;
    let plain = web(8, "Router status", "http://router.test/status");
    let bookmarks = links(&[
        (
            "The Rust Programming Language",
            "https://doc.rust-lang.org/book/",
        ),
        ("Iron - Wikipedia", "https://en.wikipedia.org/wiki/Iron"),
        (
            "Chromium Embedded Framework",
            "https://bitbucket.org/chromiumembedded/cef",
        ),
        (
            "Direct2D documentation",
            "https://learn.microsoft.com/windows/win32/direct2d/",
        ),
        ("Weather", "https://weather.example/today"),
    ]);
    let history = (0..60)
        .map(|i| {
            Arc::new(PageVisit {
                title: format!("Visited page number {i} with a descriptive title").into(),
                url: format!("https://site{}.example/articles/{i}?ref=index", i % 9).into(),
                time: 20_818 * DAY + 60_000 - i * 4000,
                visits: 1,
            })
        })
        .collect();
    let mb = 1024 * 1024;
    let samples = (0..90_u64)
        .map(|i| Sample {
            elapsed_ms: i * 2000,
            private_bytes: Reading::Measured((310 + (i * 7 % 41) + i) * mb),
            cpu_percent: if (40..44).contains(&i) {
                Reading::Unavailable
            } else {
                Reading::Measured(1.5 + ((i * 13) % 17) as f64)
            },
        })
        .collect();
    Snapshot {
        tabs: vec![mail, chat, wiki, rust, load, asleep, frozen, plain],
        active: TabId(4),
        profile: "Default".into(),
        can_reopen: true,
        bookmarks,
        history,
        today: 20_818,
        sites: [
            ("The Rust Book", "https://doc.rust-lang.org/book/", true),
            ("Mail", "https://mail.example/", true),
            (
                "Iron - Wikipedia",
                "https://en.wikipedia.org/wiki/Iron",
                false,
            ),
            ("Weather", "https://weather.example/today", false),
            ("Direct2D", "https://learn.microsoft.com/windows/", false),
            (
                "Chromium Embedded",
                "https://bitbucket.org/chromiumembedded/cef",
                false,
            ),
        ]
        .map(|(title, url, pinned)| Site {
            title: title.into(),
            url: url.into(),
            pinned,
        })
        .into(),
        closed: [
            (
                "Timetable of the night trains",
                "https://trains.example/night",
            ),
            ("Recipe for rye bread", "https://bread.example/rye"),
        ]
        .into_iter()
        .zip(1..)
        .map(|((title, url), id)| ClosedTab {
            id,
            title: title.into(),
            url: url.into(),
        })
        .collect(),
        downloads: downloads(),
        metrics: Metrics {
            cpu_percent: Reading::Measured(3.4),
            private_bytes: Reading::Measured(412 * mb),
            working_set_bytes: Reading::Measured(688 * mb),
            process_count: Reading::Measured(11),
            system_available_bytes: Reading::Measured(9_400 * mb),
            system_total_bytes: Reading::Measured(32_510 * mb),
            startup_ms: Reading::Measured(412),
            last_restore_ms: Reading::Unavailable,
            on_battery: Reading::Measured(false),
            samples,
        },
        ..Snapshot::default()
    }
}

/// One download in every state. All were seen.
fn downloads() -> Arc<[Download]> {
    let mb = 1024 * 1024;
    [
        ("ferrum-sources.zip", DownloadState::Running, 38 * mb),
        ("setup.exe", DownloadState::Unconfirmed, 4 * mb),
        ("night-trains.iso", DownloadState::Paused, 20 * mb),
        ("Timetable 2027.pdf", DownloadState::Done, 2 * mb),
        (
            "photos.tar",
            DownloadState::Failed("The connection was lost"),
            mb,
        ),
        ("old-map.png", DownloadState::Cancelled, 0),
    ]
    .into_iter()
    .zip(1..)
    .map(|((name, state, received), id)| Download {
        id: DownloadId(id),
        name: name.into(),
        host: "files.example".into(),
        speed: if state == DownloadState::Running {
            3 * mb
        } else {
            0
        },
        state,
        received,
        total: Some(61 * mb),
        can_retry: true,
        seen: true,
    })
    .collect()
}

/// An open group and one that hides its tabs.
fn group_tabs(view: &mut Snapshot) {
    for (i, group) in [(4, 1), (5, 1), (6, 2), (7, 2)] {
        view.tabs[i].group = Some(GroupId(group));
    }
    let group = |id, name: &str, color, collapsed| Group {
        id: GroupId(id),
        name: name.into(),
        color,
        collapsed,
    };
    view.groups = [
        group(1, "Reading", GroupColor::Orange, false),
        group(2, "Work", GroupColor::Green, true),
    ]
    .into();
}

fn open(view: &mut Snapshot, page: Page, title: &str) {
    let tab = view.tabs.iter_mut().find(|t| t.id == view.active).unwrap();
    *tab = Tab {
        can_go_back: true,
        ..own(tab.id.0, page, title)
    };
}

#[test]
fn gallery() {
    // Only when somebody wants to look.
    let Ok(folder) = std::env::var("FERRUM_GALLERY") else {
        return;
    };
    let folder = PathBuf::from(folder);
    let wanted = std::env::var("FERRUM_GALLERY_ONLY").unwrap_or_default();
    let camera = Camera::new().unwrap();
    type Act = fn(&mut Bench);
    type Change = fn(&mut Snapshot);
    let still: Act = |_| {};
    let shots: Vec<(&str, f32, Change, Act)> = vec![
        ("web-top-dark", 1.0, |_| {}, still),
        ("web-top-dark-150", 1.5, |_| {}, still),
        (
            "web-top-light-200",
            2.0,
            |v| v.settings.theme = Theme::Light,
            still,
        ),
        ("web-top-compact", 1.0, |v| v.settings.compact = true, still),
        (
            "web-left-dark",
            1.0,
            |v| v.settings.layout = Layout::Left,
            still,
        ),
        (
            "web-right-light",
            1.0,
            |v| {
                v.settings.layout = Layout::Right;
                v.settings.theme = Theme::Light;
            },
            still,
        ),
        (
            "web-left-rail",
            1.5,
            |v| {
                v.settings.layout = Layout::Left;
                v.settings.sidebar_collapsed = true;
            },
            still,
        ),
        ("web-private", 1.0, |v| v.private = true, still),
        ("web-top-narrow", 1.0, |_| {}, still),
        ("web-top-maximized", 1.0, |_| {}, still),
        (
            "web-left-maximized",
            1.0,
            |v| v.settings.layout = Layout::Left,
            still,
        ),
        (
            "web-left-narrow-light",
            1.0,
            |v| {
                v.settings.layout = Layout::Left;
                v.settings.theme = Theme::Light;
            },
            still,
        ),
        (
            "settings-narrow",
            1.0,
            |v| open(v, Page::Settings, "Settings"),
            still,
        ),
        (
            "newtab-narrow",
            1.0,
            |v| open(v, Page::NewTab, "New tab"),
            still,
        ),
        (
            "web-left-compact",
            1.0,
            |v| {
                v.settings.layout = Layout::Left;
                v.settings.compact = true;
            },
            still,
        ),
        (
            "settings-custom-light",
            1.0,
            |v| {
                open(v, Page::Settings, "Settings");
                v.settings.theme = Theme::Light;
                v.settings.accent = Accent::Custom(0x3f_9d_87);
            },
            still,
        ),
        (
            "web-left-private-150",
            1.5,
            |v| {
                v.private = true;
                v.settings.layout = Layout::Left;
            },
            still,
        ),
        (
            "suggestions",
            1.0,
            |_| {},
            |b| {
                b.activate();
                b.rt.with(|app, cx| app.focus_address(cx));
                b.settle();
                b.write("iron");
                b.key(Key::plain(vk::DOWN));
            },
        ),
        (
            "menu",
            1.0,
            |_| {},
            |b| {
                b.activate();
                b.rt.foreground(true);
                b.key(Key::plain(vk::F10));
            },
        ),
        (
            "menu-light",
            1.5,
            |v| v.settings.theme = Theme::Light,
            |b| {
                b.activate();
                b.key(Key::plain(vk::F10));
            },
        ),
        (
            "tab-menu",
            1.0,
            |_| {},
            |b| {
                let at = b.rect(tabs::id(TabId(3))).center();
                b.press(at, Button::Right);
            },
        ),
        (
            "find",
            1.0,
            |v| {
                v.tabs[3].find = Some(FindState {
                    matches: 12,
                    current: 3,
                });
            },
            |b| {
                b.activate();
                b.rt.with(|app, cx| app.focus_find(cx));
                b.settle();
                b.write("capacity");
            },
        ),
        (
            "status",
            1.0,
            |v| {
                v.hovered_url = Some(
                    "https://doc.rust-lang.org/std/vec/struct.Vec.html#method.with_capacity".into(),
                );
            },
            |b| b.show(|v| v.status = Some("The download was blocked by a rule.".into())),
        ),
        (
            "newtab-dark",
            1.0,
            |v| open(v, Page::NewTab, "New tab"),
            still,
        ),
        (
            "newtab-light-150",
            1.5,
            |v| {
                open(v, Page::NewTab, "New tab");
                v.settings.theme = Theme::Light;
                v.settings.layout = Layout::Left;
            },
            |b| {
                b.rt.with(|app, cx| app.focus_address(cx));
                b.activate();
            },
        ),
        (
            "newtab-private",
            1.0,
            |v| {
                open(v, Page::NewTab, "New tab");
                v.private = true;
            },
            still,
        ),
        (
            "settings-dark",
            1.0,
            |v| open(v, Page::Settings, "Settings"),
            still,
        ),
        (
            "settings-light-150",
            1.5,
            |v| {
                open(v, Page::Settings, "Settings");
                v.settings.theme = Theme::Light;
                v.settings.accent = Accent::Bronze;
                v.settings.layout = Layout::Left;
            },
            |b| {
                b.activate();
                b.rt.with(|app, cx| app.focus_content(cx));
                b.settle();
                b.write("sidebar");
            },
        ),
        ("history", 1.0, |v| open(v, Page::History, "History"), still),
        (
            "bookmarks-light",
            1.0,
            |v| {
                open(v, Page::Bookmarks, "Bookmarks");
                v.settings.theme = Theme::Light;
            },
            |b| b.hover(Id::new("link.row").with(2)),
        ),
        (
            "performance-dark",
            1.0,
            |v| open(v, Page::Performance, "Performance"),
            still,
        ),
        (
            "performance-light-150",
            1.5,
            |v| {
                open(v, Page::Performance, "Performance");
                v.settings.theme = Theme::Light;
            },
            still,
        ),
        (
            "error",
            1.0,
            |v| {
                let tab = &mut v.tabs[3];
                tab.page = Page::Error;
                tab.title = "This site can’t be reached".into();
                tab.error = Some(
                    "The address was not found. Check the spelling, or try again in a moment."
                        .into(),
                );
                tab.url = "https://doc.rust-lang.test/std".into();
                tab.favicon = None;
            },
            still,
        ),
        (
            "dialog",
            1.0,
            |v| open(v, Page::History, "History"),
            |b| {
                b.activate();
                b.rt.send(Msg::Ask(Dialog::ClearHistory));
                b.settle();
            },
        ),
        (
            "many-tabs",
            1.0,
            |v| {
                for i in 20..60 {
                    v.tabs.push(web(i, "Another page", "https://example.com/"));
                }
            },
            still,
        ),
        (
            "hint",
            1.0,
            |_| {},
            |b| {
                b.hover(tabs::id(TabId(6)));
                b.wait(600);
            },
        ),
        (
            "focus",
            1.5,
            |v| v.settings.layout = Layout::Left,
            |b| {
                b.activate();
                b.rt.with(|_, cx| cx.focus_visibly(tabs::id(TabId(4))));
                b.settle();
            },
        ),
        ("groups-top-dark", 1.0, group_tabs, still),
        (
            "groups-top-light-compact",
            1.0,
            |v| {
                group_tabs(v);
                v.settings.theme = Theme::Light;
                v.settings.compact = true;
            },
            still,
        ),
        (
            "groups-left-dark",
            1.0,
            |v| {
                group_tabs(v);
                v.settings.layout = Layout::Left;
            },
            still,
        ),
        (
            "groups-right-light-compact",
            1.0,
            |v| {
                group_tabs(v);
                v.settings.theme = Theme::Light;
                v.settings.layout = Layout::Right;
                v.settings.compact = true;
            },
            still,
        ),
        (
            "groups-rail-150",
            1.5,
            |v| {
                group_tabs(v);
                v.settings.layout = Layout::Left;
                v.settings.sidebar_collapsed = true;
            },
            still,
        ),
        (
            "form-group-light",
            1.0,
            |v| {
                group_tabs(v);
                v.settings.theme = Theme::Light;
            },
            |b| {
                b.activate();
                let group = b.rt.app.view.groups[0].clone();
                b.rt.send(Msg::Form(Subject::Group(None, group)));
            },
        ),
        (
            "form-clear-dark",
            1.0,
            |v| open(v, Page::Settings, "Settings"),
            |b| {
                b.activate();
                b.rt.send(Msg::Form(Subject::ClearData));
            },
        ),
        (
            "form-clear-light-compact",
            1.0,
            |v| {
                open(v, Page::Settings, "Settings");
                v.settings.theme = Theme::Light;
                v.settings.layout = Layout::Left;
                v.settings.compact = true;
            },
            |b| {
                b.activate();
                b.rt.send(Msg::Form(Subject::ClearData));
            },
        ),
        (
            "tabsearch-dark",
            1.0,
            |_| {},
            |b| {
                b.activate();
                b.rt.with(|app, cx| app.open_tab_search(cx));
            },
        ),
        (
            "tabsearch-light-compact",
            1.0,
            |v| {
                v.settings.theme = Theme::Light;
                v.settings.layout = Layout::Right;
                v.settings.compact = true;
            },
            |b| {
                b.activate();
                b.rt.with(|app, cx| app.open_tab_search(cx));
                b.settle();
                b.write("e");
            },
        ),
        (
            "shield",
            1.0,
            |_| {},
            |b| {
                b.activate();
                b.click(Id::new("shield"));
            },
        ),
        (
            "shield-light-left",
            1.0,
            |v| {
                v.settings.theme = Theme::Light;
                v.settings.layout = Layout::Left;
                v.tabs[3].unprotected = true;
            },
            |b| {
                b.activate();
                b.click(Id::new("shield"));
            },
        ),
        (
            "downloads-dark",
            1.0,
            |v| open(v, Page::Downloads, "Downloads"),
            still,
        ),
        (
            "downloads-light-compact",
            1.0,
            |v| {
                open(v, Page::Downloads, "Downloads");
                v.settings.theme = Theme::Light;
                v.settings.layout = Layout::Right;
                v.settings.compact = true;
            },
            still,
        ),
        (
            "settings-privacy",
            1.0,
            |v| open(v, Page::Settings, "Settings"),
            |b| b.click(Id::new("section").with(Id::new("Privacy").0)),
        ),
        (
            "passwords-dark",
            1.0,
            |v| *v = passwords::vault(),
            |b| b.hover(crate::pages::library::row(1)),
        ),
        (
            "passwords-shown-light",
            1.0,
            |v| {
                *v = passwords::vault();
                v.settings.theme = Theme::Light;
            },
            |b| {
                let text = "synthetic-Pa55-l0O1I";
                b.rt.with(|app, cx| app.show_password(2, text, cx));
            },
        ),
        (
            "passwords-form",
            1.0,
            |v| *v = passwords::vault(),
            |b| {
                b.click(Id::new("password.add"));
                b.rt.with(|app, _| app.fill_password("synthetic"));
            },
        ),
        (
            "passwords-import",
            1.0,
            |v| *v = passwords::vault(),
            |b| b.click(Id::new("import")),
        ),
    ];
    for (name, scale, change, act) in shots {
        if !name.contains(&wanted) {
            continue;
        }
        let mut view = rich();
        change(&mut view);
        let width = if name.contains("narrow") {
            640.0
        } else {
            1200.0
        };
        let mut b = Bench::with(view, DARK, width, 760.0, scale);
        b.rt.set_maximized(name.contains("maximized"));
        b.rt.foreground(true);
        act(&mut b);
        b.settle();
        let picture: Picture = camera.shoot(&mut b.rt, Color::hex(0xff_ff_ff)).unwrap();
        picture
            .save_png(&folder.join(format!("{name}.png")))
            .unwrap();
    }
}

#[test]
fn the_menu_of_a_page_lists_only_what_applies() {
    let mut b = Bench::new(four());
    let labels = |b: &Bench, page: &PageMenu| -> Vec<String> {
        let menu = b.rt.app.page_menu(page);
        let entries = menu.items.iter().filter_map(|i| match i {
            crate::menu::Item::Entry { label, .. } => Some(label.clone()),
            _ => None,
        });
        entries.collect()
    };
    let nothing = PageMenu::default();
    assert_eq!(
        labels(&b, &nothing),
        ["Back", "Reload", "Find on page", "Print…", "Inspect"]
    );
    // A mail address can only be copied.
    let mail = PageMenu {
        link: true,
        ..nothing.clone()
    };
    assert_eq!(labels(&b, &mail), ["Copy link", "Inspect"]);
    let text = PageMenu {
        selection: Some("rust".into()),
        copy: true,
        select_all: true,
        x: 40,
        y: 50,
        keyboard: true,
        ..nothing
    };
    assert_eq!(
        labels(&b, &text),
        [
            "Copy",
            "Select all",
            "Search DuckDuckGo for “rust”",
            "Inspect"
        ]
    );
    b.rt.with(|app, cx| {
        let menu = app.page_menu(&text);
        app.open_menu_from_page(menu, true, cx);
    });
    b.settle();
    assert_eq!(b.focused(), MENU.with(1));
    b.key(Key::plain(vk::RETURN));
    // The page has the keyboard again before it copies.
    assert_eq!(
        b.take(),
        [Command::FocusContent, Command::InPage(PageAction::Copy)]
    );
}

#[test]
fn a_page_can_be_used_while_it_comes_in() {
    let mut view = four();
    view.history = visits(&[("Iron", "https://en.wikipedia.org/wiki/Iron")]);
    let mut b = Bench::new(view);
    b.rt.with(|app, cx| {
        let mut view = app.view.clone();
        open(&mut view, Page::History, "History");
        app.show(&view, cx);
    });
    b.now += Duration::from_millis(16);
    b.rt.frame(b.now);
    let button = Id::new("history.clear");
    assert!(b.rt.is_moving() && b.has(button));
    let at = b.rect(button).center();
    b.rt.pointer_moved(at);
    b.rt.pointer_down(at, Button::Left, 1, false);
    b.now += Duration::from_millis(16);
    b.rt.frame(b.now);
    b.rt.pointer_up(at, Button::Left);
    b.settle();
    assert!(b.rt.app.dialog.is_some());
}
