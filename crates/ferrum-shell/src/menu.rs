//! Menus and confirmations. They are windows of their own, so they can leave the browser
//! window and never move the page.
use crate::app::{DIALOG, MENU, Msg, Shell};
use crate::theme::{BODY, HEADING, SMALL, radius};
use crate::widgets::{View, button};
use ferrum_contract::{Command, Lifecycle, Page, PasswordAction, TabId, UpdateAction};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::element::Place;
use ferrum_ui::geom::{Edges, Rect, point, rect};
use ferrum_ui::layout::{Align, FILL, Justify, Y};
use ferrum_ui::runtime::{Cx, Key, vk};
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;
use std::rc::Rc;

/// Menus are at least this wide.
const WIDTH: f32 = 252.0;

pub enum Item {
    Entry {
        icon: Option<Icon>,
        label: String,
        keys: &'static str,
        message: Msg,
        enabled: bool,
    },
    Line,
    /// Smaller and larger next to the current zoom.
    Zoom,
}

impl Item {
    pub fn new(icon: Icon, label: impl Into<String>, keys: &'static str, message: Msg) -> Self {
        Self::Entry {
            icon: Some(icon),
            label: label.into(),
            keys,
            message,
            enabled: true,
        }
    }

    pub fn plain(label: impl Into<String>, message: Msg) -> Self {
        Self::Entry {
            icon: None,
            label: label.into(),
            keys: "",
            message,
            enabled: true,
        }
    }

    pub fn keyed(label: impl Into<String>, keys: &'static str, message: Msg) -> Self {
        Self::Entry {
            icon: None,
            label: label.into(),
            keys,
            message,
            enabled: true,
        }
    }

    pub fn enabled(mut self, on: bool) -> Self {
        if let Self::Entry { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }
}

pub struct Menu {
    pub label: &'static str,
    pub items: Vec<Item>,
    pub anchor: Rect,
    pub side: Side,
    /// Gets the focus back.
    pub origin: Id,
}

impl Menu {
    pub fn first(&self) -> Option<Id> {
        self.items
            .iter()
            .position(|i| matches!(i, Item::Entry { enabled: true, .. }))
            .map(entry)
    }
}

fn entry(i: usize) -> Id {
    MENU.with(i as u64 + 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    ClearHistory,
    RemoveDay(i64),
    /// The account with this number and its password.
    DeleteLogin(u64),
}

impl Dialog {
    pub fn command(self) -> Command {
        match self {
            Self::ClearHistory => Command::ClearHistory,
            Self::RemoveDay(day) => Command::RemoveDay(day),
            Self::DeleteLogin(id) => Command::Passwords(PasswordAction::Delete(id)),
        }
    }

    fn text(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::ClearHistory => (
                "Clear history?",
                "This clears the Ferrum history list and recently closed tabs. Cookies and open tabs stay in place.",
                "Clear",
            ),
            Self::RemoveDay(_) => (
                "Remove this day?",
                "This removes every page of that day from the history. Cookies and open tabs stay in place.",
                "Remove",
            ),
            Self::DeleteLogin(_) => (
                "Delete this account?",
                "Ferrum forgets the password for good. The account at the site stays as it is.",
                "Delete",
            ),
        }
    }
}

impl Shell {
    pub fn app_menu(&self, cx: &Cx<Msg>) -> Menu {
        let send = |command| Msg::Do(command);
        let web = self.page() == Page::Web;
        let mut items = vec![
            Item::new(Icon::Plus, "New tab", "Ctrl+T", send(Command::NewTab)),
            Item::new(
                Icon::Private,
                "New private window",
                "Ctrl+Shift+N",
                send(Command::NewPrivateWindow),
            ),
            Item::new(
                Icon::Reopen,
                "Reopen closed tab",
                "Ctrl+Shift+T",
                send(Command::Reopen),
            )
            .enabled(self.view.can_reopen),
            Item::Line,
            Item::new(
                Icon::History,
                "History",
                "Ctrl+H",
                send(Command::Open(Page::History)),
            ),
            Item::new(
                Icon::Bookmark,
                "Bookmarks",
                "Ctrl+Shift+O",
                send(Command::Open(Page::Bookmarks)),
            ),
            Item::new(
                Icon::Download,
                "Downloads",
                "Ctrl+J",
                send(Command::Open(Page::Downloads)),
            ),
            Item::new(
                Icon::Gauge,
                "Performance",
                "",
                send(Command::Open(Page::Performance)),
            ),
            Item::Line,
        ];
        if !self.view.private {
            // In front of the performance page and the line.
            let passwords = send(Command::Open(Page::Passwords));
            items.insert(
                items.len() - 2,
                Item::new(Icon::Key, "Passwords", "", passwords),
            );
        }
        if web {
            items.extend([
                Item::Zoom,
                Item::new(
                    Icon::Search,
                    "Find on page",
                    "Ctrl+F",
                    send(Command::ShowFind),
                ),
                Item::new(Icon::Print, "Print…", "Ctrl+P", send(Command::Print)),
                Item::keyed("Developer tools", "F12", send(Command::ToggleTools)),
                Item::Line,
            ]);
        }
        let (icon, label) = if self.vertical() {
            (Icon::TabsTop, "Horizontal tabs")
        } else {
            (Icon::TabsLeft, "Vertical tabs")
        };
        let label_full = if self.view.fullscreen {
            "Leave full screen"
        } else {
            "Full screen"
        };
        items.extend([
            Item::new(
                Icon::Window,
                label_full,
                "F11",
                send(Command::ToggleFullscreen),
            ),
            Item::new(Icon::Tabs, "Search tabs…", "Ctrl+Shift+A", Msg::TabSearch),
            Item::new(icon, label, "Ctrl+Shift+,", send(Command::ToggleLayout)),
            Item::new(
                Icon::Settings,
                "Settings",
                "Ctrl+,",
                send(Command::Open(Page::Settings)),
            ),
        ]);
        if self.waiting_update().is_some() {
            items.extend([
                Item::Line,
                Item::new(
                    Icon::Update,
                    "Restart to update",
                    "",
                    send(Command::Update(UpdateAction::Restart)),
                ),
            ]);
        }
        // Ends below the button instead of reaching over the edge of the window.
        // Without a toolbar it opens in the corner where the button was.
        let button = cx
            .rect(Id::new("more"))
            .unwrap_or(rect(cx.window().w - 8.0, 0.0, 0.0, 0.0));
        let anchor = rect(button.right() - WIDTH, button.y, WIDTH, button.h + 3.0);
        Menu {
            label: "Ferrum menu",
            items,
            anchor,
            side: Side::Bottom,
            origin: Id::NONE,
        }
    }

    pub fn tab_menu(&self, id: TabId, cx: &Cx<Msg>) -> Option<Menu> {
        let index = self.view.tabs.iter().position(|t| t.id == id)?;
        let tab = &self.view.tabs[index];
        let send = |command| Msg::Do(command);
        let web = tab.page == Page::Web;
        let mut items = vec![
            Item::new(
                Icon::Pin,
                if tab.pinned { "Unpin tab" } else { "Pin tab" },
                "",
                send(Command::TogglePin(id)),
            ),
            Item::new(
                Icon::Copy,
                "Duplicate tab",
                "",
                send(Command::Duplicate(id)),
            ),
        ];
        if web {
            let (icon, label) = if tab.muted {
                (Icon::Sound, "Unmute tab")
            } else {
                (Icon::Muted, "Mute tab")
            };
            items.push(Item::new(icon, label, "", send(Command::ToggleMute(id))));
            items.push(Item::new(
                Icon::Copy,
                "Copy address",
                "",
                send(Command::CopyAddress(id)),
            ));
            if matches!(tab.lifecycle, Lifecycle::Background | Lifecycle::Frozen)
                && !tab.pinned
                && !tab.loading
            {
                items.push(Item::new(
                    Icon::Discarded,
                    "Put tab to sleep…",
                    "",
                    send(Command::Discard(id)),
                ));
            }
            let site = crate::pages::site(&tab.url);
            if !site.is_empty() {
                let on = !self.view.awake.iter().any(|s| s == site);
                items.push(Item::plain(
                    if on {
                        "Never put this site to sleep"
                    } else {
                        "Let this site sleep"
                    },
                    send(Command::KeepAwake {
                        site: site.into(),
                        on,
                    }),
                ));
            }
        }
        self.group_items(tab, &mut items);
        items.push(Item::Line);
        let others: Rc<[TabId]> = self
            .view
            .tabs
            .iter()
            .filter(|t| t.id != id && !t.pinned)
            .map(|t| t.id)
            .collect();
        let after: Rc<[TabId]> = self.view.tabs[index + 1..]
            .iter()
            .filter(|t| !t.pinned)
            .map(|t| t.id)
            .collect();
        let close = if id == self.view.active { "Ctrl+W" } else { "" };
        items.push(Item::new(
            Icon::Close,
            "Close tab",
            close,
            send(Command::CloseTab(id)),
        ));
        if !others.is_empty() {
            items.push(Item::plain("Close other tabs", Msg::CloseMany(others)));
        }
        if !after.is_empty() {
            let label = if self.vertical() {
                "Close tabs below"
            } else {
                "Close tabs to the right"
            };
            items.push(Item::plain(label, Msg::CloseMany(after)));
        }
        if self.view.can_reopen {
            items.push(Item::Line);
            items.push(Item::new(
                Icon::Reopen,
                "Reopen closed tab",
                "Ctrl+Shift+T",
                send(Command::Reopen),
            ));
        }
        let element = crate::tabs::id(id);
        Some(Menu {
            label: "Tab menu",
            items,
            anchor: self.menu_anchor(cx, element),
            side: Side::Bottom,
            origin: Id::NONE,
        })
    }

    pub fn menu_key(&mut self, key: Key, cx: &mut Cx<Msg>) -> bool {
        let Some(menu) = &self.menu else { return false };
        match key.code {
            vk::ESCAPE | vk::F10 | vk::TAB => {
                self.close_menu(cx);
                true
            }
            // The next entry that starts with the letter.
            code @ (0x30..=0x5a) if !key.ctrl && !key.alt => {
                let letter = char::from(code as u8).to_ascii_lowercase();
                let count = menu.items.len();
                let now = (0..count).find(|&i| entry(i) == cx.focused()).unwrap_or(0);
                let next = (1..=count).map(|d| (now + d) % count).find(|&i| {
                    matches!(&menu.items[i], Item::Entry { label, enabled: true, .. }
                        if label.to_lowercase().starts_with(letter))
                });
                if let Some(i) = next {
                    cx.focus_visibly(entry(i));
                }
                true
            }
            _ => false,
        }
    }

    pub fn menu_layer(&mut self, ui: &mut View) {
        let Some(menu) = &self.menu else { return };
        let (c, m) = (self.c, self.m);
        let place = Place::Popup {
            anchor: menu.anchor,
            side: menu.side,
            modal: true,
        };
        let count = menu.items.len();
        // The menu stays open while the zoom changes.
        let zoom = self.selected().map_or(100, |t| t.zoom_percent);
        // One highlight: the pointer wins over the keyboard.
        let hovered = (0..count).any(|i| ui.hot(entry(i)));
        ui.layer(MENU, place, |ui| {
            ui.column()
                .arrows(Y)
                .min_w(WIDTH)
                .radius(radius::SURFACE)
                .fill(c.raised)
                .border(1.0, c.line)
                .shadow(c.popup_shadow())
                .pad(Edges::all(5.0))
                .a11y(|a| {
                    a.role = Role::Menu;
                    a.label = Some(menu.label.into());
                })
                .children(|ui| {
                    for (i, item) in menu.items.iter().enumerate() {
                        match item {
                            Item::Line => {
                                ui.row()
                                    .h(9.0)
                                    .pad(Edges::new(-5.0, 4.0, -5.0, 4.0))
                                    .children(|ui| ui.row().size(FILL, 1.0).fill(c.line).done());
                            }
                            Item::Zoom => zoom_row(ui, &c, m.menu, zoom),
                            Item::Entry {
                                icon,
                                label,
                                keys,
                                message,
                                enabled,
                            } => {
                                let id = entry(i);
                                let on = *enabled
                                    && if hovered {
                                        ui.hot(id)
                                    } else {
                                        ui.focus_visible(id)
                                    };
                                let ink = if *enabled { c.text } else { c.faint };
                                ui.row()
                                    .id(id)
                                    .h(m.menu)
                                    .radius(radius::CONTROL)
                                    .pad(Edges::new(9.0, 0.0, 10.0, 0.0))
                                    .gap(10.0)
                                    .fill(if on { c.press } else { Color::CLEAR })
                                    .on_click(Msg::Chosen(Rc::new(message.clone())))
                                    .stop(true)
                                    .disabled(!enabled)
                                    .a11y(|a| {
                                        a.role = Role::MenuItem;
                                        a.label = Some(label.as_str().into());
                                        a.shortcut = (!keys.is_empty()).then_some(*keys);
                                    })
                                    .children(|ui| {
                                        ui.stack().size(16.0, 16.0).children(|ui| {
                                            if let Some(icon) = icon {
                                                let ink = if *enabled { c.soft } else { c.faint };
                                                ui.icon(*icon, 16.0, ink).done();
                                            }
                                        });
                                        ui.text(label, BODY, ink).w(FILL).done();
                                        if !keys.is_empty() {
                                            ui.text(keys, SMALL, c.faint).done();
                                        }
                                    });
                            }
                        }
                    }
                });
        });
        ui.ease_layer(point(0.0, -8.0));
    }

    pub fn dialog_layer(&mut self, ui: &mut View) {
        let Some(dialog) = self.dialog else { return };
        let c = self.c;
        let (title, text, action) = dialog.text();
        let about = match dialog {
            Dialog::DeleteLogin(id) => self.login_named(id),
            _ => None,
        };
        let window = ui.window();
        let width = 400.0_f32.min(window.w - 24.0);
        let place = Place::Popup {
            anchor: rect((window.w - width) / 2.0, window.h * 0.22, 0.0, 0.0),
            side: Side::Bottom,
            modal: true,
        };
        ui.layer(DIALOG, place, |ui| {
            ui.column()
                .w(width)
                .radius(radius::SURFACE)
                .fill(c.raised)
                .border(1.0, c.line)
                .shadow(c.popup_shadow())
                .pad(Edges::all(20.0))
                .gap(8.0)
                .a11y(|a| {
                    a.role = Role::AlertDialog;
                    a.label = Some(title.into());
                    a.description = Some(match &about {
                        Some(about) => format!("{about}. {text}").into(),
                        None => text.into(),
                    });
                })
                .children(|ui| {
                    ui.text(title, HEADING, c.text).done();
                    if let Some(about) = &about {
                        ui.paragraph(about, BODY, c.text).done();
                    }
                    ui.paragraph(text, BODY, c.soft).done();
                    ui.row()
                        .pad(Edges::new(0.0, 12.0, 0.0, 0.0))
                        .gap(8.0)
                        .justify(Justify::End)
                        .children(|ui| {
                            // Keeping everything is the default answer.
                            button(ui, &c, DIALOG.with(1), "Cancel", false, Msg::Answer(false));
                            button(ui, &c, DIALOG.with(2), action, true, Msg::Answer(true));
                        });
                });
        });
        ui.ease_layer(point(0.0, 10.0));
    }
}

fn zoom_row(ui: &mut View, c: &crate::theme::Palette, height: f32, percent: u16) {
    use crate::widgets::IconButton;
    let id = MENU.with(1000);
    ui.row()
        .h(height)
        .pad(Edges::new(9.0, 0.0, 4.0, 0.0))
        .gap(10.0)
        .children(|ui| {
            ui.icon(Icon::Search, 16.0, c.soft).opacity(0.0).done();
            ui.text("Zoom", BODY, c.text).w(FILL).done();
            let step = |icon, label, keys, automation| IconButton {
                keys,
                width: 28.0,
                height: height - 4.0,
                glyph: 14.0,
                ..IconButton::new(icon, label, automation)
            };
            step(Icon::Minus, "Zoom out", "Ctrl+−", "zoom.out").show(
                ui,
                c,
                id.with(1),
                Msg::Do(Command::ZoomOut),
            );
            let label = format!("{percent} %");
            let fill = ui.tint(id.with(2), Color::CLEAR, c.hover, c.press);
            ui.stack()
                .id(id.with(2))
                .size(52.0, height - 4.0)
                .radius(radius::CONTROL)
                .fill(fill)
                .on_click(Msg::Do(Command::ZoomReset))
                .hint("Reset zoom  (Ctrl+0)")
                .stop(true)
                .a11y(|a| {
                    a.role = Role::Button;
                    a.label = Some(format!("Reset zoom, now {percent} percent").into());
                })
                .children(|ui| {
                    ui.text(&label, SMALL, c.soft)
                        .w(FILL)
                        .text_align(Align::Center)
                        .done();
                });
            step(Icon::Plus, "Zoom in", "Ctrl++", "zoom.in").show(
                ui,
                c,
                id.with(3),
                Msg::Do(Command::ZoomIn),
            );
        });
}
