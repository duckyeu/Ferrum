//! Everything that lies above the page. None of it ever moves or resizes the page.
use crate::app::{FIND, FIND_BAR, Msg, Shell};
use crate::omnibox::readable;
use crate::theme::{BODY, SMALL, STRONG, radius};
use crate::widgets::{IconButton, View, field_style};
use ferrum_contract::{Command, Layout, Page};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::element::Place;
use ferrum_ui::geom::{Edges, Point, Rect, point, rect};
use ferrum_ui::layout::{Align, FILL};
use ferrum_ui::motion::QUICK;
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

const HINT: Id = Id::new("hint");
const LINK: Id = Id::new("link");
const TOAST: Id = Id::new("toast");
const FULL: Id = Id::new("fullscreen");

impl Shell {
    /// The window itself. A web page shows through the part that is not painted.
    pub fn base(&mut self, ui: &mut View) {
        let frame = self.frame;
        let page = self.card();
        ui.stack().size(FILL, FILL).children(|ui| {
            if self.page() != Page::Web {
                self.own_page(ui);
            }
            if self.view.fills_screen() {
                return;
            }
            self.surround(ui, page);
            self.progress(ui, page);
            if self.vertical() || self.side > 0.0 {
                self.sidebar(ui);
            }
            ui.column()
                .pin(point(0.0, 0.0), point(0.0, 0.0))
                .size(FILL, frame.toolbar.bottom())
                .children(|ui| {
                    if !self.vertical() {
                        self.strip(ui);
                    }
                    self.toolbar(ui);
                });
        });
    }

    /// The visible part of the page. A sidebar on its way out covers some of it.
    fn card(&self) -> Rect {
        let (page, side) = (self.frame.content, self.side);
        let (mut left, mut right) = (page.x, page.right());
        match self.view.settings.layout {
            Layout::Horizontal => {}
            Layout::Left => left = left.max(side),
            Layout::Right => right = right.min(self.frame.toolbar.w - side),
        }
        rect(left, page.y, (right - left).max(0.0), page.h)
    }

    fn own_page(&mut self, ui: &mut View) {
        let at = self.frame.content;
        let tab = self.selected().map_or(0, |t| t.id.0);
        let key = Id::new("enter").with(tab).with(self.page() as u64);
        let shown = if self.strip.ready {
            // Repaints the page, so it is over quickly.
            ui.animate_from(key, 0, 0.0, 1.0, QUICK)
        } else {
            ui.place(key, 0, 1.0)
        };
        ui.stack()
            .id(Id::new("content"))
            .pin(point(0.0, 0.0), point(at.x, at.y))
            .size(at.w, at.h)
            .fill(self.c.page)
            .clip()
            .children(|ui| {
                ui.column()
                    .size(FILL, FILL)
                    .shift(0.0, 8.0 * (1.0 - shown))
                    .children(|ui| self.local_page(ui));
                // A cover in the colour of the page looks like a fade of its content, for
                // a fraction of the time.
                if shown < 1.0 {
                    ui.row()
                        .pin(point(0.0, 0.0), point(0.0, 0.0))
                        .size(at.w, at.h)
                        .fill(self.c.page.alpha(1.0 - shown))
                        .through()
                        .done();
                }
            });
    }

    /// The frame around the page: everything outside of it, its round corners and its
    /// border. Painting over the corners works for web pages and our own alike and is
    /// much cheaper than clipping.
    fn surround(&self, ui: &mut View, page: Rect) {
        let c = self.c;
        let (window, pixel) = (ui.window(), ui.pixel());
        let r = page.snap(ui.scale());
        ui.draw(move |canvas, _| {
            let (right, bottom) = (window.w - r.right(), window.h - r.bottom());
            for part in [
                rect(0.0, 0.0, window.w, r.y),
                rect(0.0, r.y, r.x, r.h),
                rect(r.right(), r.y, right, r.h),
                rect(0.0, r.bottom(), window.w, bottom),
            ] {
                canvas.fill(part, 0.0, c.window);
            }
            // No corner where the page meets the edge of a maximized window.
            let (left, right, bottom) = (r.x > 0.5, right > 0.5, bottom > 0.5);
            let size = radius::CARD;
            for (on, x, y, dx, dy) in [
                (left, r.x, r.y, 1.0, 1.0),
                (right, r.right(), r.y, -1.0, 1.0),
                (right && bottom, r.right(), r.bottom(), -1.0, -1.0),
                (left && bottom, r.x, r.bottom(), 1.0, -1.0),
            ] {
                if on {
                    canvas.corner(point(x, y), size * dx, size * dy, c.window);
                }
            }
            let out = |open: bool| if open { pixel } else { 40.0 };
            let border = rect(
                r.x - out(left),
                r.y - pixel,
                r.w + out(left) + out(right),
                r.h + pixel + out(bottom),
            );
            canvas.stroke(border, size + pixel, pixel, c.line);
        })
        .pin(point(0.0, 0.0), point(0.0, 0.0))
        .size(FILL, FILL)
        .done();
    }

    pub fn overlays(&mut self, ui: &mut View) {
        self.link(ui);
        self.message(ui);
        self.fullscreen_hint(ui);
        self.find_bar(ui);
        self.question_layer(ui);
        self.suggestions(ui);
        self.menu_layer(ui);
        self.dialog_layer(ui);
        self.form_layer(ui);
        self.tab_search_layer(ui);
        self.hint(ui);
    }

    /// Where a link leads, in the corner of the page.
    fn link(&mut self, ui: &mut View) {
        let Some(url) = &self.view.hovered_url else {
            return;
        };
        let (c, area) = (self.c, self.frame.content);
        let (text, host) = readable(url);
        let (name, rest) = text.split_at(host.end);
        let limit = (area.w * 0.6).max(200.0) - 18.0;
        let wide = ui.measure(name, SMALL).w + ui.measure(rest, SMALL).w;
        let width = (wide.min(limit) + 18.0).ceil();
        let place = Place::Overlay(rect(area.x + 6.0, area.bottom() - 30.0, width, 24.0));
        ui.layer(LINK, place, |ui| {
            ui.row()
                .size(FILL, FILL)
                .radius(radius::CONTROL)
                .fill(c.raised)
                .border(1.0, c.line)
                .pad(Edges::xy(9.0, 0.0))
                .children(|ui| {
                    // The host is never the part that is cut.
                    let least = ui.measure(name, SMALL).w.min(limit);
                    ui.text(name, SMALL, c.text).min_w(least).done();
                    ui.text(rest, SMALL, c.soft).w(FILL).done();
                });
        });
        ui.ease_layer(Point::default());
    }

    /// A message from the browser, for a few seconds.
    fn message(&mut self, ui: &mut View) {
        if let Some((_, text)) = &self.toast {
            let bottom = self.frame.content.bottom() - 56.0;
            self.note(ui, TOAST, text, bottom);
        }
    }

    /// Names the site that fills the screen, so that it cannot pose as something else.
    fn fullscreen_hint(&mut self, ui: &mut View) {
        if let Some((_, text)) = &self.full_hint {
            self.note(ui, FULL, text, 24.0);
        }
    }

    fn note(&self, ui: &mut View, layer: Id, text: &str, y: f32) {
        let (c, area) = (self.c, self.frame.content);
        let limit = (area.w - 48.0).max(100.0);
        let width = (ui.measure(text, BODY).w + 52.0).min(limit).ceil();
        let place = Place::Overlay(rect(
            (area.x + (area.w - width) / 2.0).round(),
            y,
            width,
            36.0,
        ));
        ui.layer(layer, place, |ui| {
            ui.row()
                .size(FILL, FILL)
                .radius(radius::SURFACE)
                .fill(c.raised)
                .border(1.0, c.outline)
                .pad(Edges::xy(12.0, 0.0))
                .gap(10.0)
                .a11y(|a| {
                    a.role = Role::Status;
                    a.live = true;
                    a.label = Some(text.into());
                })
                .children(|ui| {
                    ui.icon(Icon::Info, 16.0, c.accent).done();
                    ui.text(text, BODY, c.text).w(FILL).done();
                });
        });
        ui.ease_layer(point(0.0, 10.0));
    }

    fn find_bar(&mut self, ui: &mut View) {
        let Some(tab) = self.selected().filter(|t| t.page == Page::Web) else {
            return;
        };
        let Some(find) = tab.find else { return };
        let (c, area) = (self.c, self.frame.content);
        let width = 372.0_f32.min(area.w - 16.0);
        let at = rect(area.right() - width - 16.0, area.y + 8.0, width, 42.0);
        let empty = self.finder.editor.text().is_empty();
        let count = if empty {
            String::new()
        } else if find.matches == 0 {
            "No matches".into()
        } else {
            format!("{} of {}", find.current, find.matches)
        };
        ui.layer(FIND_BAR, Place::Panel(at, radius::SURFACE), |ui| {
            // Its edge continues into the corners, which the window cuts off.
            let edge = c.raised.mix(c.text, 0.18);
            ui.row().size(FILL, FILL).fill(edge).children(|ui| {
                ui.row()
                    .size(FILL, FILL)
                    .radius(radius::SURFACE)
                    .fill(c.raised)
                    .border(1.0, c.outline)
                    .pad(Edges::new(13.0, 0.0, 6.0, 0.0))
                    .gap(2.0)
                    .a11y(|a| {
                        a.role = Role::Search;
                        a.label = Some("Find on page".into());
                    })
                    .children(|ui| {
                        ui.icon(Icon::Search, 16.0, c.faint).done();
                        ui.row().w(8.0).done();
                        ui.field(
                            FIND,
                            &self.finder.editor,
                            field_style(&c, BODY),
                            "Find on page",
                        )
                        .a11y(|a| {
                            a.label = Some("Find on page".into());
                            a.automation = Some("find");
                        })
                        .done();
                        let ink = if find.matches == 0 { c.warn } else { c.soft };
                        ui.text(&count, SMALL, ink)
                            .pad(Edges::xy(6.0, 0.0))
                            .a11y(|a| {
                                a.role = Role::Status;
                                a.live = true;
                                a.automation = Some("find.count");
                            })
                            .done();
                        ui.row().size(1.0, 18.0).fill(c.line).done();
                        let step = |icon, label, keys, automation| IconButton {
                            keys,
                            enabled: !empty,
                            width: 28.0,
                            height: 28.0,
                            glyph: 14.0,
                            ..IconButton::new(icon, label, automation)
                        };
                        let case = FIND_BAR.with(1);
                        let on = self.finder.match_case;
                        let rest = if on { c.chosen } else { Color::CLEAR };
                        let fill = ui.tint(case, rest, c.hover, c.press);
                        ui.stack()
                            .id(case)
                            .size(28.0, 28.0)
                            .radius(radius::CONTROL)
                            .fill(fill)
                            .border(1.0, if on { c.outline } else { Color::CLEAR })
                            .on_click(Msg::MatchCase)
                            .hint("Match case")
                            .stop(true)
                            .a11y(|a| {
                                a.role = Role::CheckBox;
                                a.label = Some("Match case".into());
                                a.toggled = Some(on);
                            })
                            .children(|ui| {
                                ui.text("Aa", SMALL, if on { c.text } else { c.soft })
                                    .done();
                            });
                        step(
                            Icon::ChevronUp,
                            "Previous match",
                            "Shift+F3",
                            "find.previous",
                        )
                        .show(ui, &c, FIND_BAR.with(2), Msg::Find(false));
                        step(Icon::ChevronDown, "Next match", "F3", "find.next").show(
                            ui,
                            &c,
                            FIND_BAR.with(3),
                            Msg::Find(true),
                        );
                        IconButton {
                            enabled: true,
                            ..step(Icon::Close, "Close", "Esc", "find.close")
                        }
                        .show(
                            ui,
                            &c,
                            FIND_BAR.with(4),
                            Msg::Do(Command::StopFind),
                        );
                    })
            });
        });
        ui.ease_layer(point(0.0, -12.0));
    }

    /// Explains what the pointer rests on. The first line is the name.
    fn hint(&mut self, ui: &mut View) {
        let Some((anchor, text)) = ui.hint() else {
            return;
        };
        if self.menu.is_some() || self.address.open {
            return;
        }
        let c = self.c;
        let beside = self.vertical() && self.frame.side.contains(anchor.center());
        let side = match (beside, self.view.settings.layout) {
            (true, Layout::Right) => Side::Left,
            (true, _) => Side::Right,
            _ => Side::Bottom,
        };
        let place = Place::Popup {
            anchor: anchor.grow(5.0),
            side,
            modal: false,
        };
        ui.layer(HINT, place, |ui| {
            ui.column()
                .radius(6.0)
                .fill(c.raised)
                .border(1.0, c.line)
                .shadow(c.popup_shadow())
                .pad(Edges::xy(9.0, 6.0))
                .align(Align::Start)
                .a11y(|a| a.role = Role::Tooltip)
                .children(|ui| {
                    let many = text.contains('\n');
                    for (i, line) in text.lines().enumerate() {
                        let (style, ink) = if i > 0 {
                            (SMALL, c.soft)
                        } else if many {
                            (STRONG, c.text)
                        } else {
                            (SMALL, c.text)
                        };
                        ui.text(line, style, ink).max_w(360.0).done();
                    }
                });
        });
        ui.ease_layer(Point::default());
        ui.passive_layer();
    }
}
