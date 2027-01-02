//! State of the interface and its reactions. The browser state itself only changes in
//! the host: the shell sends commands and shows the next snapshot.
use crate::filter::Lines;
use crate::form::{FORM, Form, Subject};
use crate::menu::{Dialog, Menu};
use crate::omnibox::Omnibox;
use crate::pages::passwords::{HIDE, Shown};
use crate::tabs::Strip;
use crate::tabsearch::{self, Found, TabSearch};
use crate::theme::{Metrics, Palette, System};
use ferrum_contract::{
    Answer, Bookmark, Command, CommandSink, GroupColor, GroupId, Icon as Favicon, Layout, Login,
    Logins, Motion, Page, PageVisit, Panel, PasswordAction, Settings, Snapshot, Tab, TabId,
    shortcut,
};
use ferrum_ui::Id;
use ferrum_ui::editor::Editor;
use ferrum_ui::element::{Drag, Phase, Place, Ui};
use ferrum_ui::geom::{Rect, Size, rect};
use ferrum_ui::motion::CALM;
use ferrum_ui::runtime::{App, Button, Cx, Effect, Event, Key, vk};
use ferrum_ui::scene::Image;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

pub const ADDRESS: Id = Id::new("address");
pub const ADDRESS_BOX: Id = Id::new("address.box");
pub const LIST: Id = Id::new("address.list");
pub const FIND: Id = Id::new("find");
pub const FIND_BAR: Id = Id::new("find.bar");
pub const SEARCH: Id = Id::new("search");
pub const PAGE: Id = Id::new("page");
pub const SIDEBAR: Id = Id::new("sidebar");
pub const MENU: Id = Id::new("menu");
pub const DIALOG: Id = Id::new("dialog");

const TOAST: Duration = Duration::from_secs(6);
const FULL_HINT: Duration = Duration::from_secs(5);
/// Width of the sidebar when only icons are shown.
pub const RAIL: f32 = 48.0;

#[derive(Clone)]
pub enum Msg {
    Do(Command),
    /// Close with the pointer. The other tabs keep their width until it leaves.
    Close(TabId),
    CloseMany(Rc<[TabId]>),
    DragTab(TabId, Drag),
    DragSidebar(Drag),
    ResetSidebar,
    PressHue(Id),
    DragHue(Id, Drag),
    Hue(f64),
    AppMenu,
    TabMenu(TabId),
    GroupMenu(GroupId),
    /// Chosen in the form of a group.
    GroupColor(GroupColor),
    /// Shows the browsers that were found.
    Import,
    /// Selects one of them.
    Source(usize),
    /// Chooses a bookmark file in place of a browser.
    ImportFile,
    /// Something was chosen in a menu.
    Chosen(Rc<Msg>),
    Suggest(usize),
    Ask(Dialog),
    Answer(bool),
    ClearField(Id),
    /// Scrolls the page to one of its headings.
    Section(Id),
    Find(bool),
    MatchCase,
    ToastDone(u64),
    /// The hint how to leave the full screen was visible long enough.
    FullDone(u64),
    Window(Effect),
    Form(Subject),
    ShieldMenu,
    TabSearch,
    FoundTab(Found),
    /// For a site on the new tab page.
    SiteMenu(usize),
    /// Turns a choice of the form on or off.
    Check(usize),
    /// Goes on with the passwords of another browser, which come from a file.
    OtherPasswords,
    LoginMenu(u64),
    /// The password with this number was visible long enough.
    HidePassword(u64),
    /// Save or cancel.
    EndForm(bool),
    /// For the question of the page. Nothing means yes, with what was typed.
    Reply(Option<Answer>),
    /// A permission was visible long enough to be decided.
    QuestionReady(u64),
    SiteInfo,
}

#[derive(Default)]
pub struct Finder {
    pub editor: Editor,
    pub match_case: bool,
    /// What was searched in other tabs with an open bar.
    texts: HashMap<TabId, String>,
}

/// Room the toolbar keeps beside the sidebar.
const TOOLBAR: f32 = 520.0;

/// Where the parts of the window are, in device-independent pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub strip: Rect,
    pub toolbar: Rect,
    /// Space of the sidebar, which can slide in or out above the page.
    pub side: Rect,
    pub content: Rect,
}

/// The page is a card in the frame. A maximized window has no gap around it, so its
/// scroll bar reaches the edge of the screen.
pub fn frame(window: Size, maximized: bool, m: &Metrics, layout: Layout, side: f32) -> Frame {
    let gap = if maximized { 0.0 } else { m.gap };
    if layout == Layout::Horizontal {
        let strip = m.tab + if maximized { 4.0 } else { m.above };
        let top = strip + m.toolbar;
        return Frame {
            strip: rect(0.0, 0.0, window.w, strip),
            toolbar: rect(0.0, strip, window.w, m.toolbar),
            side: Rect::default(),
            content: rect(
                gap,
                top,
                window.w - gap * 2.0,
                (window.h - top - gap).max(0.0),
            ),
        };
    }
    let top = m.toolbar + if maximized { 0.0 } else { 2.0 };
    let height = (window.h - top).max(0.0);
    let (at, content) = if layout == Layout::Left {
        (0.0, side)
    } else {
        (window.w - side, gap)
    };
    Frame {
        strip: Rect::default(),
        toolbar: rect(0.0, 0.0, window.w, top),
        side: rect(at, top, side, height),
        content: rect(content, top, window.w - side - gap, (height - gap).max(0.0)),
    }
}

pub struct Shell {
    emit: CommandSink,
    pub view: Snapshot,
    pub system: System,
    pub c: Palette,
    pub m: Metrics,
    pub address: Omnibox,
    pub finder: Finder,
    pub menu: Option<Menu>,
    pub dialog: Option<Dialog>,
    pub strip: Strip,
    pub icons: HashMap<TabId, (Arc<Favicon>, Arc<Image>)>,
    /// Text of the search field on lists and settings.
    pub query: Editor,
    pub days: Lines<Arc<PageVisit>>,
    pub shelf: Lines<Bookmark>,
    pub accounts: Lines<Login>,
    /// A password on the screen, and how many there were.
    pub shown: Option<Shown>,
    /// A password that arrived while another program had the keyboard.
    pub late: Option<Shown>,
    pub secrets: u64,
    pub form: Option<Form>,
    pub tab_search: Option<TabSearch>,
    pub reply: crate::question::Reply,
    pub toast: Option<(u64, String)>,
    toasts: u64,
    /// Who fills the screen and how to leave. Messages of a page never replace it.
    pub full_hint: Option<(u64, String)>,
    /// Width of the sidebar while it is dragged.
    pub drag_side: Option<f32>,
    /// The accent to go back to when choosing another one is cancelled.
    hue_before: Option<ferrum_contract::Accent>,
    /// Width the page currently makes room for.
    room: f32,
    /// Width of the window, unknown before the first frame.
    wide: f32,
    /// Width of the sidebar in this frame, on its way to `room`.
    pub side: f32,
    pub frame: Frame,
    maximized: bool,
    scale: f32,
    /// The page gets the keyboard back after a menu or dialog.
    lent: bool,
}

impl Shell {
    pub fn new(view: Snapshot, emit: CommandSink, system: System) -> Self {
        let mut shell = Self {
            emit,
            system,
            c: Palette::new(&view.settings, view.private, &system),
            m: Metrics::new(view.settings.compact),
            address: Omnibox::default(),
            finder: Finder::default(),
            menu: None,
            dialog: None,
            strip: Strip::default(),
            icons: HashMap::new(),
            query: Editor::default(),
            days: Lines::default(),
            shelf: Lines::default(),
            accounts: Lines::default(),
            shown: None,
            late: None,
            secrets: 0,
            form: None,
            tab_search: None,
            reply: Default::default(),
            toast: None,
            toasts: 0,
            full_hint: None,
            drag_side: None,
            hue_before: None,
            room: 0.0,
            wide: f32::INFINITY,
            side: 0.0,
            frame: Frame::default(),
            maximized: false,
            scale: 1.0,
            lent: false,
            view,
        };
        shell.room = shell.side_target();
        shell.refresh_icons();
        let url = shell.address_url().to_owned();
        shell.address.rest(&url);
        shell
    }

    pub fn send(&self, command: Command) {
        (self.emit)(command);
    }

    pub fn selected(&self) -> Option<&Tab> {
        self.view.selected()
    }

    pub fn page(&self) -> Page {
        self.selected().map_or(Page::NewTab, |t| t.page)
    }

    /// Text of the address field for the selected tab.
    pub fn address_url(&self) -> &str {
        self.selected()
            .filter(|t| t.page != Page::NewTab)
            .map_or("", |t| t.url.as_str())
    }

    pub fn title(&self) -> String {
        let title = self.selected().map_or("Ferrum", |t| t.title.as_str());
        if self.view.private {
            format!("{title}  —  Ferrum  ·  Private")
        } else {
            format!("{title}  —  Ferrum")
        }
    }

    pub fn vertical(&self) -> bool {
        self.view.settings.layout != Layout::Horizontal
    }

    /// A small window narrows the sidebar, so all of the toolbar stays usable. Without
    /// room for titles and its buttons only icons are left.
    fn side_target(&self) -> f32 {
        let s = &self.view.settings;
        let least = crate::tabs::WIDTHS.0;
        let most = (self.wide - TOOLBAR).max(RAIL);
        let width = if s.layout == Layout::Horizontal {
            0.0
        } else if let Some(width) = self.drag_side {
            width
        } else if s.sidebar_collapsed {
            RAIL
        } else {
            f32::from(s.sidebar_width).max(least)
        };
        if width > most && most < least {
            RAIL
        } else {
            width.min(most)
        }
    }

    /// Recomputes the frame and tells the host when the page has to move.
    fn place(&mut self, window: Size, maximized: bool, scale: f32) {
        self.maximized = maximized;
        self.scale = scale;
        let next = if self.view.fills_screen() {
            Frame {
                content: rect(0.0, 0.0, window.w, window.h),
                ..Frame::default()
            }
        } else {
            frame(
                window,
                self.maximized,
                &self.m,
                self.view.settings.layout,
                self.room,
            )
        };
        let moved = self.pixels(next.content) != self.pixels(self.frame.content);
        self.frame = next;
        if moved {
            self.send(Command::LayoutChanged);
        }
    }

    pub fn pixels(&self, r: Rect) -> ferrum_contract::Bounds {
        let px = |v: f32| (v * self.scale).round() as i32;
        ferrum_contract::Bounds {
            x: px(r.x),
            y: px(r.y),
            width: (px(r.right()) - px(r.x)).max(0),
            height: (px(r.bottom()) - px(r.y)).max(0),
        }
    }

    fn restyle(&mut self) {
        self.c = Palette::new(&self.view.settings, self.view.private, &self.system);
        self.m = Metrics::new(self.view.settings.compact);
    }

    fn refresh_icons(&mut self) {
        let mut old = std::mem::take(&mut self.icons);
        for tab in &self.view.tabs {
            let Some(icon) = &tab.favicon else { continue };
            let kept = old.remove(&tab.id).filter(|k| Arc::ptr_eq(&k.0, icon));
            let entry = kept.or_else(|| {
                let image = Image::new(icon.width, icon.height, icon.bgra.clone())?;
                Some((icon.clone(), image))
            });
            if let Some(entry) = entry {
                self.icons.insert(tab.id, entry);
            }
        }
    }

    /// Takes over the state of the browser.
    pub fn show(&mut self, next: &Snapshot, cx: &mut Cx<Msg>) {
        let old = std::mem::replace(&mut self.view, next.clone());
        let (page, before) = (self.page(), old.selected().map_or(Page::NewTab, |t| t.page));
        let switched = old.active != self.view.active;
        self.restyle();
        self.refresh_icons();
        self.leave_ghosts(&old, cx);
        if old.settings.layout != self.view.settings.layout {
            // A different layout is a new arrangement, not a movement.
            self.room = self.side_target();
            self.strip.ready = false;
        }
        if switched || old.tabs.len() != self.view.tabs.len() || !self.strip.ready {
            cx.reveal(crate::tabs::id(self.view.active));
        }
        if switched || page != before {
            self.query.set("");
            self.days.forget();
            self.shelf.forget();
            self.shown = None;
            self.late = None;
            self.address.changed = false;
            cx.scroll_to(PAGE, 0.0);
        }
        if cx.focused() != ADDRESS || !cx.active() || switched || page != before {
            let url = self.address_url().to_owned();
            if cx.focused() == ADDRESS && cx.active() {
                self.address.enter(&url);
            } else {
                self.address.rest(&url);
            }
        }
        if switched {
            let text = self.finder.editor.text().to_owned();
            self.finder.texts.insert(old.active, text);
            let tabs = &self.view.tabs;
            let texts = &mut self.finder.texts;
            texts.retain(|id, _| tabs.iter().any(|t| t.id == *id && t.find.is_some()));
            let text = texts.remove(&self.view.active).unwrap_or_default();
            self.finder.editor.set(&text);
        }
        if let Some(status) = &self.view.status
            && old.status.as_ref() != Some(status)
        {
            self.toasts += 1;
            self.toast = Some((self.toasts, status.clone()));
            cx.send_after(TOAST, Msg::ToastDone(self.toasts));
        } else if self.view.status.is_none() && switched {
            self.toast = None;
        }
        if !self.view.fills_screen() {
            self.full_hint = None;
        } else if !old.fills_screen()
            || switched
            || old.selected().map(|t| t.fullscreen) != self.selected().map(|t| t.fullscreen)
        {
            self.toasts += 1;
            self.full_hint = Some((self.toasts, self.full_text()));
            cx.send_after(FULL_HINT, Msg::FullDone(self.toasts));
        }
        self.follow_question(&old, cx);
        if !matches!(self.view.passwords.list, Logins::Open(_)) {
            self.accounts.forget();
            self.shown = None;
            self.late = None;
        }
        self.follow_login(cx);
        if self.side_target() < self.room {
            self.room = self.side_target();
        }
        self.place(cx.window(), cx.maximized(), cx.scale());
    }

    fn full_text(&self) -> String {
        match self.selected().filter(|t| t.fullscreen) {
            Some(tab) => {
                let (text, host) = crate::omnibox::readable(&tab.url);
                format!("{} fills the screen. Press Esc to leave.", &text[host])
            }
            None => "Press F11 to leave the full screen.".into(),
        }
    }

    pub fn focus_find(&mut self, cx: &mut Cx<Msg>) {
        self.finder.editor.select_all();
        cx.focus(FIND);
    }

    pub fn focus_address(&mut self, cx: &mut Cx<Msg>) {
        if cx.focused() == ADDRESS && cx.active() {
            let url = self.address_url().to_owned();
            self.address.enter(&url);
        }
        cx.focus(ADDRESS);
    }

    /// Focus after navigation to a page of our own, or to one that waits for an answer.
    pub fn focus_content(&mut self, cx: &mut Cx<Msg>) {
        match self.page() {
            Page::NewTab => cx.focus(ADDRESS),
            Page::Passwords if self.view.private => cx.blur(),
            Page::Passwords if self.is_covered() => {}
            Page::Settings
            | Page::History
            | Page::Bookmarks
            | Page::Downloads
            | Page::Passwords => cx.focus(SEARCH),
            _ if self.question_waits() && self.is_covered() => {}
            _ if self.question_waits() => self.focus_question(cx),
            _ => {
                cx.blur();
                cx.effect(Effect::TakeKeyboard);
            }
        }
    }

    // Menus and dialogs

    pub fn open_menu(&mut self, menu: Menu, cx: &mut Cx<Msg>) {
        self.open_menu_from_page(menu, cx.pointer().is_none(), cx);
    }

    /// The pointer is above the page, so the page knows whether it opened the menu.
    pub fn open_menu_from_page(&mut self, mut menu: Menu, keyboard: bool, cx: &mut Cx<Msg>) {
        self.address.close();
        self.lent = !cx.active();
        let first = menu.first();
        if cx.focus_visible() {
            menu.origin = cx.focused();
        }
        self.menu = Some(menu);
        if let Some(first) = first {
            if keyboard {
                cx.focus_visibly(first);
            } else {
                cx.focus(first);
            }
        }
    }

    pub fn close_menu(&mut self, cx: &mut Cx<Msg>) {
        if let Some(menu) = self.menu.take() {
            self.give_back(menu.origin, cx);
        }
    }

    pub fn ask(&mut self, dialog: Dialog, cx: &mut Cx<Msg>) {
        self.lent = !cx.active();
        self.dialog = Some(dialog);
        cx.focus(DIALOG.with(1));
    }

    /// Something is open above the page and keeps the keyboard until it closes.
    pub fn is_covered(&self) -> bool {
        self.menu.is_some()
            || self.dialog.is_some()
            || self.form.is_some()
            || self.tab_search.is_some()
    }

    fn give_back(&mut self, origin: Id, cx: &mut Cx<Msg>) {
        let lent = std::mem::take(&mut self.lent);
        if self.question_waits() {
            self.focus_question(cx);
        } else if lent && self.page() == Page::Web {
            self.send(Command::FocusContent);
        } else if origin != Id::NONE {
            cx.focus_visibly(origin);
        } else {
            cx.blur();
        }
    }

    /// Where a menu opens: at the pointer, or at the focused element for the keyboard.
    pub fn menu_anchor(&self, cx: &Cx<Msg>, element: Id) -> Rect {
        match cx.pointer() {
            Some(at) => rect(at.x, at.y, 0.0, 0.0),
            None => cx.rect(element).unwrap_or_default(),
        }
    }

    fn submit(&mut self, new_tab: bool) {
        let Some(command) = self.address.accept() else {
            return;
        };
        if new_tab && matches!(command, Command::Submit(_)) {
            self.send(Command::NewTab);
        }
        self.address.close();
        self.send(command);
    }

    fn address_key(&mut self, key: Key, cx: &mut Cx<Msg>) -> bool {
        match key.code {
            vk::UP | vk::DOWN if !key.ctrl && !key.shift && !key.alt => {
                self.address.step(key.code == vk::DOWN)
            }
            // Shift is often still down after a capital letter or a question mark.
            vk::RETURN if !key.ctrl => {
                self.submit(key.alt);
                true
            }
            vk::ESCAPE => {
                if self.address.changed {
                    let url = self.address_url().to_owned();
                    self.address.enter(&url);
                } else if self.page() == Page::Web {
                    self.send(Command::FocusContent);
                } else {
                    cx.blur();
                }
                true
            }
            _ => false,
        }
    }

    fn drag_sidebar(&mut self, drag: Drag, cx: &mut Cx<Msg>) {
        let left = self.view.settings.layout == Layout::Left;
        let raw = if left {
            drag.at.x
        } else {
            cx.window().w - drag.at.x
        };
        // Narrower than any title means icons only.
        let (min, max) = crate::tabs::WIDTHS;
        let width = if raw < 110.0 {
            RAIL
        } else {
            raw.clamp(min, max)
        };
        match drag.phase {
            Phase::Start | Phase::Move => self.drag_side = Some(width),
            Phase::Cancel => self.drag_side = None,
            Phase::End => {
                self.drag_side = None;
                let mut settings = self.view.settings;
                settings.sidebar_collapsed = width == RAIL;
                if width != RAIL {
                    settings.sidebar_width = width.round() as u16;
                }
                // Shown at once, confirmed by the next snapshot.
                self.view.settings = settings;
                self.send(Command::SetSettings(settings));
            }
        }
        self.room = self.side_target();
        self.place(cx.window(), cx.maximized(), cx.scale());
    }

    /// The whole interface shows the colour while it is chosen. It is saved once.
    fn drag_hue(&mut self, id: Id, drag: Drag, cx: &mut Cx<Msg>) {
        let Some(area) = cx.rect(id) else { return };
        let part = ((drag.at.x - area.x) / area.w.max(1.0)).clamp(0.0, 1.0);
        let now = self.view.settings.accent;
        let before = *self.hue_before.get_or_insert(now);
        self.view.settings.accent = if drag.phase == Phase::Cancel {
            self.hue_before = None;
            before
        } else {
            crate::theme::accent_of_hue(part * 360.0)
        };
        if drag.phase == Phase::End {
            self.hue_before = None;
            self.send(Command::SetSettings(self.view.settings));
        }
        self.restyle();
    }

    pub fn with_settings(&self, change: impl FnOnce(&mut Settings)) -> Msg {
        let mut settings = self.view.settings;
        change(&mut settings);
        Msg::Do(Command::SetSettings(settings))
    }
}

impl App for Shell {
    type Msg = Msg;

    fn view(&mut self, ui: &mut Ui<Msg>) {
        ui.reduce_motion(self.view.settings.motion == Motion::Reduced || !self.system.animations);
        ui.ring = self.c.accent;
        ui.thumb = self.c.text.alpha(0.35);
        // A growing sidebar slides over the page, which then resizes once. A shrinking
        // one gives its space back at once and slides out above the page.
        let resized = std::mem::replace(&mut self.wide, ui.window().w) != ui.window().w;
        let target = self.side_target();
        let side = if resized || self.drag_side.is_some() || !self.strip.ready {
            ui.place(SIDEBAR, 0, target)
        } else {
            ui.animate(SIDEBAR, 0, target, CALM)
        };
        if target < self.room || side == target {
            self.room = target;
        }
        self.side = side;
        self.place(ui.window(), ui.maximized(), ui.scale());
        let window = ui.window();
        let whole = rect(0.0, 0.0, window.w, window.h);
        ui.layer(Id::new("window"), Place::Base(whole), |ui| {
            self.base(ui);
        });
        self.overlays(ui);
        self.strip.ready = true;
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Do(command) => self.send(command),
            Msg::Close(id) => {
                if cx.pointer().is_some() {
                    self.strip.hold();
                }
                self.send(Command::CloseTab(id));
            }
            Msg::CloseMany(ids) => ids.iter().for_each(|&id| self.send(Command::CloseTab(id))),
            Msg::DragTab(id, drag) => self.drag_tab(id, drag, cx),
            Msg::DragSidebar(drag) => self.drag_sidebar(drag, cx),
            Msg::ResetSidebar => {
                let mut settings = self.view.settings;
                settings.sidebar_width = Settings::default().sidebar_width;
                settings.sidebar_collapsed = false;
                self.send(Command::SetSettings(settings));
            }
            Msg::PressHue(id) => {
                if let (Some(at), Some(area)) = (cx.pointer(), cx.rect(id)) {
                    let part = f64::from((at.x - area.x) / area.w.max(1.0));
                    cx.send(Msg::Hue(part.clamp(0.0, 1.0) * 360.0));
                }
            }
            Msg::DragHue(id, drag) => self.drag_hue(id, drag, cx),
            Msg::Hue(hue) => {
                let accent = crate::theme::accent_of_hue(hue as f32);
                let mut settings = self.view.settings;
                settings.accent = accent;
                self.send(Command::SetSettings(settings));
            }
            Msg::AppMenu => {
                if self.menu.is_some() {
                    self.close_menu(cx);
                } else {
                    let menu = self.app_menu(cx);
                    self.open_menu(menu, cx);
                }
            }
            Msg::TabMenu(id) => {
                if let Some(menu) = self.tab_menu(id, cx) {
                    self.open_menu(menu, cx);
                }
            }
            Msg::GroupMenu(id) => {
                if let Some(menu) = self.group_menu(id, cx) {
                    self.open_menu(menu, cx);
                }
            }
            Msg::Import => {
                let found = self.view.browsers.clone();
                self.open_form(Subject::Import(found, 0), cx);
            }
            Msg::Source(i) => {
                if let Some(form) = &mut self.form {
                    form.choose_source(i);
                }
            }
            Msg::ImportFile => {
                self.end_form(false, cx);
                self.send(Command::ImportBookmarks);
            }
            Msg::GroupColor(color) => {
                if let Some(form) = &mut self.form {
                    form.paint(color);
                }
            }
            Msg::Chosen(message) => {
                self.close_menu(cx);
                cx.send((*message).clone());
            }
            Msg::Suggest(i) => {
                self.address.chosen = i;
                self.submit(false);
            }
            Msg::Ask(dialog) => self.ask(dialog, cx),
            Msg::Answer(yes) => {
                if let Some(dialog) = self.dialog.take() {
                    if yes {
                        self.send(dialog.command());
                    }
                    self.give_back(Id::NONE, cx);
                }
            }
            Msg::ClearField(id) => {
                if let Some(editor) = self.editor(id) {
                    editor.set("");
                }
                self.edited(id, cx);
                cx.focus(id);
            }
            Msg::Section(id) => {
                if let (Some(page), Some(at)) = (cx.rect(PAGE), cx.rect(id)) {
                    let (now, _) = cx.scroll_view(PAGE);
                    cx.scroll_to(PAGE, now + at.y - page.y);
                }
            }
            Msg::Find(forward) => {
                // A click on a button of the bar leaves the keyboard in the field.
                if cx.pointer().is_some() || self.finder.editor.text().is_empty() {
                    cx.focus(FIND);
                }
                if !self.finder.editor.text().is_empty() {
                    self.send(Command::Find {
                        text: self.finder.editor.text().to_owned(),
                        forward,
                        match_case: self.finder.match_case,
                    });
                }
            }
            Msg::MatchCase => {
                self.finder.match_case ^= true;
                if cx.pointer().is_some() {
                    cx.focus(FIND);
                }
                self.edited(FIND, cx);
            }
            Msg::ToastDone(n) => {
                if self.toast.as_ref().is_some_and(|t| t.0 == n) {
                    self.toast = None;
                }
            }
            Msg::FullDone(n) => {
                if self.full_hint.as_ref().is_some_and(|h| h.0 == n) {
                    self.full_hint = None;
                }
            }
            Msg::Window(effect) => cx.effect(effect),
            Msg::Form(subject) => self.open_form(subject, cx),
            Msg::ShieldMenu => {
                if let Some(menu) = self.shield_menu(cx) {
                    self.open_menu(menu, cx);
                }
            }
            Msg::TabSearch => self.open_tab_search(cx),
            Msg::FoundTab(found) => self.choose_tab(found, cx),
            Msg::SiteMenu(i) => {
                if let Some(menu) = self.site_menu(i, cx) {
                    self.open_menu(menu, cx);
                }
            }
            Msg::Check(i) => self.check(i),
            Msg::OtherPasswords => {
                self.form = None;
                self.send(Command::Open(Page::Passwords));
                self.open_form(Subject::ImportPasswords, cx);
            }
            Msg::LoginMenu(id) => {
                if let Some(menu) = self.login_menu(id, cx) {
                    self.open_menu(menu, cx);
                }
            }
            Msg::HidePassword(n) => self.hide_password(Some(n), cx),
            Msg::EndForm(save) => self.end_form(save, cx),
            Msg::Reply(answer) => self.reply(answer),
            Msg::QuestionReady(id) => self.question_ready(id),
            Msg::SiteInfo => {
                if let Some(menu) = self.site_info(cx) {
                    self.open_menu(menu, cx);
                }
            }
        }
    }

    fn key(&mut self, key: Key, cx: &mut Cx<Msg>) -> bool {
        if self.dialog.is_some() && key.code == vk::ESCAPE {
            cx.send(Msg::Answer(false));
            return true;
        }
        if self.menu.is_some() {
            return self.menu_key(key, cx);
        }
        if self.form.is_some() {
            return self.form_key(key, cx);
        }
        if self.tab_search.is_some() {
            return self.tab_search_key(key, cx);
        }
        if self.question_key(key, cx) {
            return true;
        }
        match cx.focused() {
            ADDRESS => self.address_key(key, cx),
            FIND if key.code == vk::RETURN => {
                cx.send(Msg::Find(!key.shift));
                true
            }
            FIND if key.code == vk::ESCAPE => {
                self.send(Command::StopFind);
                true
            }
            SEARCH if key.code == vk::ESCAPE && !self.query.text().is_empty() => {
                cx.send(Msg::ClearField(SEARCH));
                true
            }
            focus if key == Key::plain(vk::DELETE) => {
                let tab = self
                    .view
                    .tabs
                    .iter()
                    .find(|t| crate::tabs::id(t.id) == focus);
                if let Some(tab) = tab {
                    self.send(Command::CloseTab(tab.id));
                } else if let Some(bookmark) = self.focused_bookmark(focus) {
                    self.send(Command::RemoveBookmark(bookmark.url));
                } else if let Some(command) = self.focused_visit(focus) {
                    self.send(command);
                } else if let Some(login) = self.focused_login(focus) {
                    self.ask(Dialog::DeleteLogin(login.id), cx);
                } else {
                    return false;
                }
                true
            }
            HIDE if key.code == vk::ESCAPE => {
                self.hide_password(None, cx);
                true
            }
            focus if key == Key::plain(b'C'.into()).ctrl() => {
                let Some(login) = self.focused_login(focus) else {
                    return false;
                };
                self.send(Command::Passwords(PasswordAction::Copy(login.id)));
                true
            }
            focus if key == Key::plain(crate::form::F2) => {
                if let Some(login) = self.focused_login(focus) {
                    self.open_form(Subject::Login(Some(login)), cx);
                    return true;
                }
                let Some(bookmark) = self.focused_bookmark(focus) else {
                    return false;
                };
                self.open_form(Subject::Bookmark(bookmark), cx);
                true
            }
            _ if key.code == vk::ESCAPE => {
                if self.page() == Page::Web {
                    self.send(Command::FocusContent);
                } else {
                    cx.blur();
                }
                true
            }
            _ => false,
        }
    }

    fn shortcut(&mut self, key: Key, cx: &mut Cx<Msg>) -> bool {
        let Some(command) = shortcut(key.code, key.ctrl, key.shift, key.alt) else {
            return false;
        };
        if self.menu.is_some() {
            self.close_menu(cx);
        }
        if command == Command::ShowMenu {
            cx.send(Msg::AppMenu);
            return true;
        }
        if command == Command::Show(Panel::ClearData) {
            cx.send(Msg::Form(Subject::ClearData));
            return true;
        }
        if command == Command::Show(Panel::TabSearch) {
            cx.send(Msg::TabSearch);
            return true;
        }
        if command == Command::ShowFind && self.page() != Page::Web {
            // Lists and settings have their own search.
            cx.focus(SEARCH);
            return true;
        }
        self.send(command);
        true
    }

    fn editor(&mut self, id: Id) -> Option<&mut Editor> {
        match id {
            ADDRESS => Some(&mut self.address.editor),
            FIND => Some(&mut self.finder.editor),
            SEARCH => Some(&mut self.query),
            tabsearch::FIELD => self.tab_search.as_mut().map(|t| &mut t.editor),
            _ if self.form.is_none() => self.question_editor(id),
            _ => self.form_editor(id),
        }
    }

    fn edited(&mut self, id: Id, cx: &mut Cx<Msg>) {
        match id {
            ADDRESS => self.address.edited(&self.view, cx.rect(ADDRESS_BOX)),
            FIND => self.send(Command::Find {
                text: self.finder.editor.text().to_owned(),
                forward: true,
                match_case: self.finder.match_case,
            }),
            SEARCH => cx.scroll_to(PAGE, 0.0),
            tabsearch::FIELD => self.tab_search_edited(cx),
            _ => {}
        }
    }

    fn focus_changed(&mut self, from: Id, to: Id, _: &mut Cx<Msg>) {
        let url = self.address_url().to_owned();
        if to == ADDRESS {
            self.address.enter(&url);
        } else if from == ADDRESS {
            self.address.rest(&url);
        }
    }

    fn dismiss(&mut self, layer: Id, cx: &mut Cx<Msg>) {
        match layer {
            LIST => self.address.close(),
            MENU if cx.active() => self.close_menu(cx),
            MENU => {
                self.menu = None;
                self.lent = false;
            }
            DIALOG if cx.active() => cx.send(Msg::Answer(false)),
            // A click beside it must not take a typed or generated password away.
            FORM if self.login_form() => {}
            FORM => self.form = None,
            tabsearch::TABS => self.tab_search = None,
            _ => {}
        }
        if layer != LIST && cx.active() && self.question_waits() && !self.is_covered() {
            self.focus_question(cx);
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match event {
            Event::CloseRequested => self.send(Command::CloseWindow),
            Event::KeyboardArrived => {
                if self.show_late_password(cx) || self.page() != Page::Web || self.is_covered() {
                } else if !self.question_waits() {
                    self.send(Command::FocusContent);
                } else if cx.focused() == Id::NONE {
                    self.focus_question(cx);
                }
            }
            Event::KeyboardLeft => {
                self.address.close();
                self.hide_password(None, cx);
            }
            Event::FocusEnd { .. } => {
                if self.page() == Page::Web {
                    self.send(Command::FocusContent);
                }
            }
            Event::SystemChanged => {
                self.system = System::read();
                self.restyle();
            }
            Event::Resized => {
                self.address.close();
                self.place(cx.window(), cx.maximized(), cx.scale());
                self.fit_password(cx);
            }
            Event::Mouse(Button::Back) => self.send(Command::Back),
            Event::Mouse(Button::Forward) => self.send(Command::Forward),
            Event::Mouse(_) => {}
        }
    }
}
