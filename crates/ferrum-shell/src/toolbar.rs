//! Navigation, the address field and the window buttons.
use crate::app::{ADDRESS, ADDRESS_BOX, LIST, Msg, Shell};
use crate::omnibox::{Kind, readable};
use crate::theme::{BODY, GLYPH, LARGE, SMALL, radius};
use crate::widgets::{IconButton, View, chip, field_style};
use ferrum_contract::{Command, Layout, Page, Security};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::element::{Cursor, Place, Region};
use ferrum_ui::geom::{Edges, Point, Rect, point};
use ferrum_ui::layout::{Align, FILL};
use ferrum_ui::motion::SMOOTH;
use ferrum_ui::runtime::Effect;
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

/// Minimize, maximize and close.
pub const CAPTIONS: f32 = 138.0;

impl Shell {
    pub fn toolbar(&mut self, ui: &mut View) {
        let (c, m, area) = (self.c, self.m, self.frame.toolbar);
        let title_bar = self.vertical();
        let tab = self.selected();
        let (back, forward, loading) = tab.map_or((false, false, false), |t| {
            (t.can_go_back, t.can_go_forward, t.loading)
        });
        let reloadable =
            tab.is_some_and(|t| matches!(t.page, Page::Web | Page::Error) && !t.url.is_empty());
        let control = |icon, label, keys, automation, enabled| IconButton {
            keys,
            enabled,
            width: m.control + 4.0,
            height: m.control,
            ..IconButton::new(icon, label, automation)
        };
        let send = Msg::Do;
        let left = self.view.settings.layout == Layout::Left;
        ui.row()
            .size(FILL, area.h)
            .pad(Edges::new(
                if left { 0.0 } else { 6.0 },
                0.0,
                if title_bar { 0.0 } else { 6.0 },
                0.0,
            ))
            .gap(2.0)
            .region(if title_bar {
                Region::Caption
            } else {
                Region::Client
            })
            .children(|ui| {
                if left {
                    // The buttons begin where the page begins.
                    ui.row()
                        .w(self.side.max(crate::app::RAIL) - 2.0)
                        .pad(Edges::new(7.0, 0.0, 0.0, 0.0))
                        .children(|ui| self.sidebar_toggle(ui));
                }
                control(Icon::Back, "Back", "Alt+Left", "back", back).show(
                    ui,
                    &c,
                    Id::new("back"),
                    send(Command::Back),
                );
                control(Icon::Forward, "Forward", "Alt+Right", "forward", forward).show(
                    ui,
                    &c,
                    Id::new("forward"),
                    send(Command::Forward),
                );
                let reload = Id::new("reload");
                if loading {
                    control(Icon::Close, "Stop loading", "Esc", "stop", true).show(
                        ui,
                        &c,
                        reload,
                        send(Command::Stop),
                    );
                } else {
                    control(Icon::Reload, "Reload", "Ctrl+R", "reload", reloadable).show(
                        ui,
                        &c,
                        reload,
                        send(Command::Reload),
                    );
                }
                ui.spacer().h(FILL).min_w(6.0).done();
                if self.page() == Page::NewTab {
                    // The new tab page holds the only address field.
                    ui.row().w(4.0).done();
                } else {
                    self.address_box(ui, m.control, false);
                }
                ui.spacer().h(FILL).min_w(6.0).done();
                if title_bar && self.view.private {
                    self.private_badge(ui);
                }
                self.downloads_button(ui);
                self.update_button(ui);
                if title_bar && !left {
                    self.sidebar_toggle(ui);
                }
                control(Icon::More, "Menu", "F10", "menu", true).show(
                    ui,
                    &c,
                    Id::new("more"),
                    Msg::AppMenu,
                );
                if title_bar {
                    ui.row().w(6.0).done();
                    self.captions(ui, area.h);
                }
            });
    }

    /// Real loading progress on the upper edge of the page.
    pub fn progress(&self, ui: &mut View, page: Rect) {
        let c = self.c;
        let Some(tab) = self.selected() else { return };
        let id = Id::new("seam").with(tab.id.0);
        let to = if tab.loading {
            tab.progress.clamp(0.05, 1.0)
        } else {
            1.0
        };
        let part = ui.animate(id, 0, to, SMOOTH);
        let shown = ui.animate(id, 1, f32::from(u8::from(tab.loading)), SMOOTH);
        if shown > 0.0 {
            let start = radius::CARD;
            ui.row()
                .pin(Point::default(), point(page.x + start, page.y - 1.0))
                .size((page.w - start * 2.0).max(0.0) * part, 2.0)
                .radius(1.0)
                .fill(c.accent.fade(shown))
                .a11y(|a| {
                    a.role = Role::ProgressIndicator;
                    a.label = Some("Loading page".into());
                })
                .done();
        }
    }

    /// The one field for addresses and searches. On a new tab it is part of the page.
    pub fn address_box(&mut self, ui: &mut View, height: f32, large: bool) {
        let c = self.c;
        let focused = ui.focused(ADDRESS) && ui.active();
        let hot = ui.hot(ADDRESS_BOX);
        let border = if focused {
            c.accent
        } else if hot {
            c.outline
        } else {
            c.line
        };
        let style = field_style(&c, if large { LARGE } else { BODY });
        let tab = self.selected().cloned().unwrap_or_default();
        let chosen = self.address.list.get(self.address.chosen);
        let lead = if focused || large {
            match chosen.map(|s| s.kind) {
                Some(Kind::Address | Kind::History) => (Icon::Globe, c.soft),
                Some(Kind::Bookmark) => (Icon::Star, c.soft),
                Some(Kind::Tab) => (Icon::Tabs, c.soft),
                Some(Kind::Page) => (Icon::Mark, c.soft),
                _ => (Icon::Search, c.faint),
            }
        } else {
            match tab.security {
                Security::Internal => (Icon::Mark, c.faint),
                Security::Https => (Icon::Lock, c.faint),
                Security::Http | Security::Failed => (Icon::Warning, c.warn),
            }
        };
        // A page of Ferrum shows its name, which is all important.
        let host = readable(self.address.editor.text()).1;
        // The name of the site comes before everything else in a small window.
        let tight = self.vertical() && !large && self.frame.toolbar.w - self.side < 640.0;
        let http = tab.page == Page::Web && tab.security == Security::Http;
        let fill = if focused || large { c.page } else { c.field };
        let fill = if large { c.group } else { fill };
        ui.row()
            .id(ADDRESS_BOX)
            .h(height)
            .w(ferrum_ui::layout::Len::Grow(if large { 1.0 } else { 14.0 }))
            .max_w(if large { 640.0 } else { 680.0 })
            .radius(if large { 14.0 } else { height / 2.0 })
            .fill(fill)
            .border(if focused { 1.5 } else { 1.0 }, border)
            .pad(Edges::new(
                if large { 16.0 } else { 11.0 },
                0.0,
                if large { 16.0 } else { 4.0 },
                0.0,
            ))
            .gap(if large { 12.0 } else { 8.0 })
            .cursor(Cursor::Text)
            .children(|ui| {
                let size = if large { 18.0 } else { 15.0 };
                if focused || large || tab.page != Page::Web {
                    ui.icon(lead.0, size, lead.1).done();
                } else {
                    self.site_button(ui, lead, size);
                }
                if !focused && !large && !tight && http {
                    ui.text("Not secure", SMALL, c.warn).done();
                    ui.row().size(1.0, 14.0).fill(c.line).done();
                }
                let placeholder = "Search or enter an address";
                ui.field(ADDRESS, &self.address.editor, style, placeholder)
                    .emphasize(host)
                    .a11y(|a| {
                        a.role = Role::SearchInput;
                        a.label = Some("Address and search".into());
                        a.automation = Some("address");
                        a.description = http.then(|| "Not secure".into());
                        a.expanded = Some(self.address.open);
                        a.controls = self.address.open.then_some(LIST);
                        a.active = self
                            .address
                            .open
                            .then(|| LIST.with(self.address.chosen as u64 + 1));
                    })
                    .done();
                if large || tab.page != Page::Web || (focused && self.address.changed) {
                    return;
                }
                self.shield(ui, &tab, height - 6.0, !tight);
                if tab.zoom_percent != 100 && tab.zoom_percent != 0 {
                    let id = Id::new("zoom");
                    ui.row()
                        .id(id)
                        .on_click(Msg::Do(Command::ZoomReset))
                        .hint("Reset zoom  (Ctrl+0)")
                        .radius(radius::CONTROL)
                        .stop(true)
                        .ring(1.0)
                        .a11y(|a| {
                            a.role = Role::Button;
                            a.label =
                                Some(format!("Zoom {} percent, reset", tab.zoom_percent).into());
                        })
                        .children(|ui| {
                            chip(ui, &c, &format!("{} %", tab.zoom_percent), c.soft);
                        });
                }
                if tight {
                    return;
                }
                let (icon, label) = if tab.bookmarked {
                    (Icon::StarFilled, "Remove bookmark")
                } else {
                    (Icon::Star, "Bookmark this page")
                };
                let star = IconButton {
                    keys: "Ctrl+D",
                    width: 28.0,
                    height: height - 6.0,
                    glyph: 15.0,
                    round: true,
                    ..IconButton::new(icon, label, "bookmark")
                };
                star.show(ui, &c, Id::new("star"), Msg::Do(Command::ToggleBookmark));
            });
    }

    /// Suggestions below the address field.
    pub fn suggestions(&mut self, ui: &mut View) {
        if !self.address.open {
            return;
        }
        let (c, m) = (self.c, self.m);
        let place = Place::Popup {
            anchor: self.address.anchor.grow_y(5.0),
            side: Side::Bottom,
            modal: false,
        };
        let width = self.address.anchor.w;
        ui.layer(LIST, place, |ui| {
            ui.column()
                .w(width)
                .radius(radius::SURFACE)
                .fill(c.raised)
                .border(1.0, c.line)
                .shadow(c.popup_shadow())
                .pad(Edges::all(5.0))
                .a11y(|a| {
                    a.role = Role::ListBox;
                    a.label = Some("Suggestions".into());
                    a.count = Some(self.address.list.len());
                })
                .children(|ui| {
                    for (i, entry) in self.address.list.iter().enumerate() {
                        let id = LIST.with(i as u64 + 1);
                        let chosen = i == self.address.chosen;
                        let icon = match entry.kind {
                            Kind::Address => Icon::Globe,
                            Kind::Search => Icon::Search,
                            Kind::Tab => Icon::Tabs,
                            Kind::Bookmark => Icon::Star,
                            Kind::History => Icon::History,
                            Kind::Page => Icon::Mark,
                        };
                        let fill = if chosen {
                            c.press
                        } else if ui.hot(id) {
                            c.hover
                        } else {
                            Color::CLEAR
                        };
                        ui.row()
                            .id(id)
                            .h(m.menu + 2.0)
                            .radius(radius::CONTROL)
                            .pad(Edges::xy(8.0, 0.0))
                            .gap(10.0)
                            .fill(fill)
                            .on_click(Msg::Suggest(i))
                            .a11y(|a| {
                                a.role = Role::ListBoxOption;
                                a.label = Some(format!("{}, {}", entry.title, entry.detail).into());
                                a.selected = Some(chosen);
                                a.index = Some(i);
                            })
                            .children(|ui| {
                                ui.icon(icon, 16.0, c.soft).done();
                                ui.text(&entry.title, BODY, c.text)
                                    .max_w((width * 0.56).max(120.0))
                                    .done();
                                ui.text(&entry.detail, SMALL, c.faint).w(FILL).done();
                                if entry.kind == Kind::Tab {
                                    chip(ui, &c, "Switch to tab", c.soft);
                                }
                            });
                    }
                });
        });
        ui.ease_layer(point(0.0, -6.0));
    }

    /// Window buttons with the glyphs and places Windows users expect. Windows describes
    /// them to assistive technology itself.
    pub fn captions(&self, ui: &mut View, height: f32) {
        let c = self.c;
        let restore = if ui.maximized() {
            "\u{e923}"
        } else {
            "\u{e922}"
        };
        let quiet = !ui.foreground();
        for (name, glyph, region, effect) in [
            ("minimize", "\u{e921}", Region::Minimize, Effect::Minimize),
            (
                "maximize",
                restore,
                Region::Maximize,
                Effect::ToggleMaximize,
            ),
            ("close", "\u{e8bb}", Region::Close, Effect::CloseWindow),
        ] {
            let id = Id::new(name);
            let close = region == Region::Close;
            let red = Color::hex(0xc4_2b_1c);
            let fill = if close {
                ui.tint(id, red.alpha(0.0), red, red.alpha(0.85))
            } else {
                ui.tint(id, Color::CLEAR, c.hover, c.press)
            };
            let ink = if close && ui.hot(id) {
                Color::hex(0xff_ff_ff)
            } else if quiet && !ui.hot(id) {
                c.faint
            } else {
                c.text
            };
            ui.stack()
                .id(id)
                .size(CAPTIONS / 3.0, height)
                .align_self(Align::Start)
                .fill(fill)
                .region(region)
                .on_click(Msg::Window(effect))
                .children(|ui| ui.text(glyph, GLYPH, ink).done());
        }
    }
}
