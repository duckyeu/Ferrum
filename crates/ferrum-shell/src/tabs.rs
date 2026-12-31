//! Tabs along the top edge or in a sidebar. Both layouts share the elements, the order
//! and the way tabs move while they are dragged.
use crate::app::{Msg, SIDEBAR, Shell};
use crate::omnibox::host;
use crate::theme::{BODY, SMALL, TINY};
use crate::widgets::{IconButton, View};
use ferrum_contract::{Command, Layout, Lifecycle, Page, Tab, TabId};
use ferrum_ui::Id;
use ferrum_ui::access::{Numeric, Role};
use ferrum_ui::color::Color;
use ferrum_ui::element::{Cursor, Drag, Phase, Region};
use ferrum_ui::geom::{Edges, Point, Rect, point, rect};
use ferrum_ui::layout::{Align, FILL, X, Y};
use ferrum_ui::motion::{QUICK, SMOOTH};
use ferrum_ui::runtime::Cx;
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;
use ferrum_ui::text::{Family, TextStyle};
use std::ops::Range;

const SCROLL: Id = Id::new("tabs");
const PINNED: f32 = 36.0;
const NARROW: f32 = 72.0;
const WIDE: f32 = 224.0;
const TILE: f32 = 40.0;
const GAP: f32 = 4.0;
/// Smallest and largest sidebar.
pub const WIDTHS: (f32, f32) = (160.0, 480.0);
const LETTER: TextStyle = TextStyle::new(Family::Text, 10.0, 600, 16.0);

pub fn id(tab: TabId) -> Id {
    Id::new("tab").with(tab.0)
}

#[derive(Default)]
pub struct Strip {
    drag: Option<Moving>,
    /// Width of a tab while the pointer closes several in a row.
    keep: Option<f32>,
    width: f32,
    /// False until the first frame of a layout, so nothing flies in.
    pub ready: bool,
    /// Where the first slot is in the window, for dragging.
    origin: Point,
    slots: Slots,
}

#[derive(Clone, Copy)]
struct Moving {
    id: TabId,
    grab: Point,
    at: Point,
    to: usize,
}

impl Strip {
    pub fn hold(&mut self) {
        self.keep = Some(self.width);
    }
}

/// Places of tabs relative to the first one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Slots {
    pinned: usize,
    count: usize,
    /// Pinned tabs form rows of this many tiles.
    columns: usize,
    tile: Point,
    size: Point,
    /// Where the other tabs begin.
    lead: Point,
    vertical: bool,
}

impl Slots {
    fn horizontal(pinned: usize, count: usize, width: f32, height: f32) -> Self {
        Self {
            pinned,
            count,
            columns: pinned.max(1),
            tile: point(PINNED, height),
            size: point(width, height),
            lead: point(pinned as f32 * PINNED, 0.0),
            vertical: false,
        }
    }

    fn sidebar(pinned: usize, count: usize, width: f32, row: f32) -> Self {
        let columns = (((width + GAP) / (TILE + GAP)).floor() as usize).max(1);
        let rows = pinned.div_ceil(columns);
        let tile = if columns == 1 {
            width
        } else {
            (width + GAP) / columns.min(pinned.max(1)).max(4).min(columns) as f32 - GAP
        };
        let head = rows as f32 * (row + GAP);
        Self {
            pinned,
            count,
            columns,
            tile: point(tile.min(width), row),
            size: point(width, row),
            lead: point(0.0, if pinned > 0 { head + 5.0 } else { 0.0 }),
            vertical: true,
        }
    }

    fn rect(&self, i: usize) -> Rect {
        if i < self.pinned {
            let gap = if self.vertical { GAP } else { 0.0 };
            let (column, row) = (i % self.columns, i / self.columns);
            return rect(
                column as f32 * (self.tile.x + gap),
                row as f32 * (self.tile.y + gap),
                self.tile.x,
                self.tile.y,
            );
        }
        let n = (i - self.pinned) as f32;
        if self.vertical {
            rect(0.0, self.lead.y + n * self.size.y, self.size.x, self.size.y)
        } else {
            rect(self.lead.x + n * self.size.x, 0.0, self.size.x, self.size.y)
        }
    }

    fn total(&self) -> f32 {
        let last = self.rect(self.count);
        if self.vertical { last.y } else { last.x }
    }

    /// The slot nearest to a point, among those the dragged tab may take.
    fn nearest(&self, at: Point, pinned: bool) -> usize {
        let range: Range<usize> = if pinned {
            0..self.pinned
        } else {
            self.pinned..self.count
        };
        range
            .min_by(|&a, &b| {
                let far = |i: usize| {
                    let c = self.rect(i).center();
                    (c.x - at.x).abs() + (c.y - at.y).abs()
                };
                far(a).total_cmp(&far(b))
            })
            .unwrap_or(0)
    }
}

/// How a tab is drawn, depending on the layout and its size.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Strip,
    Row,
    Tile,
}

pub fn state(tab: &Tab) -> Option<&'static str> {
    match tab.lifecycle {
        Lifecycle::Discarded => Some("Asleep to save memory. Loads again when you select it."),
        Lifecycle::Frozen => Some("Frozen. Continues when you select it."),
        Lifecycle::Throttled => Some("Slowed down in the background."),
        Lifecycle::Restoring => Some("Waking up"),
        Lifecycle::Active | Lifecycle::Background => None,
    }
}

impl Shell {
    /// Order of the tabs on screen. A dragged tab is already shown at its new place.
    fn order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.view.tabs.len()).collect();
        if let Some(moving) = &self.strip.drag
            && let Some(from) = self.view.tabs.iter().position(|t| t.id == moving.id)
        {
            order.remove(from);
            order.insert(moving.to.min(order.len()), from);
        }
        order
    }

    pub fn drag_tab(&mut self, tab: TabId, drag: Drag, cx: &mut Cx<Msg>) {
        let Some(index) = self.view.tabs.iter().position(|t| t.id == tab) else {
            self.strip.drag = None;
            return;
        };
        match drag.phase {
            Phase::Start => {
                let at = cx.rect(id(tab)).unwrap_or_default();
                self.strip.drag = Some(Moving {
                    id: tab,
                    grab: point(drag.from.x - at.x, drag.from.y - at.y),
                    at: drag.at,
                    to: index,
                });
            }
            Phase::Move => {
                let (slots, origin) = (self.strip.slots, self.strip.origin);
                let pinned = self.view.tabs[index].pinned;
                if let Some(moving) = &mut self.strip.drag {
                    moving.at = drag.at;
                    let size = slots.rect(index);
                    let center = point(
                        drag.at.x - moving.grab.x + size.w / 2.0 - origin.x,
                        drag.at.y - moving.grab.y + size.h / 2.0 - origin.y,
                    );
                    moving.to = slots.nearest(center, pinned);
                }
                self.scroll_at_edge(drag.at, cx);
            }
            Phase::End => {
                if let Some(moving) = self.strip.drag.take()
                    && moving.to != index
                {
                    // Shown at once, confirmed by the next snapshot.
                    let item = self.view.tabs.remove(index);
                    let to = moving.to.min(self.view.tabs.len());
                    self.view.tabs.insert(to, item);
                    self.send(Command::Move(tab, to));
                }
            }
            Phase::Cancel => self.strip.drag = None,
        }
    }

    fn scroll_at_edge(&self, at: Point, cx: &mut Cx<Msg>) {
        let Some(area) = cx.rect(SCROLL) else { return };
        let (at, start, end) = if self.vertical() {
            (at.y, area.y, area.bottom())
        } else {
            (at.x, area.x, area.right())
        };
        let (now, _) = cx.scroll_view(SCROLL);
        if at < start + 24.0 {
            cx.scroll_to(SCROLL, now - 32.0);
        } else if at > end - 24.0 {
            cx.scroll_to(SCROLL, now + 32.0);
        }
    }

    /// The row of tabs in the title bar.
    pub fn strip(&mut self, ui: &mut View) {
        let (c, m, area) = (self.c, self.m, self.frame.strip);
        let captions = crate::toolbar::CAPTIONS;
        let count = self.view.tabs.len();
        let pinned = self.view.tabs.iter().filter(|t| t.pinned).count();
        let badge = if self.view.private { 84.0 } else { 0.0 };
        let room = (area.w - 8.0 - 34.0 - 56.0 - badge - captions).max(NARROW);
        let fair = (room - pinned as f32 * PINNED) / (count - pinned).max(1) as f32;
        let fair = fair.clamp(NARROW, WIDE);
        if ui.pointer().is_none_or(|p| !area.contains(p)) {
            self.strip.keep = None;
        }
        let width = self.strip.keep.map_or(fair, |keep| keep.min(fair));
        self.strip.width = width;
        let slots = Slots::horizontal(pinned, count, width, m.tab);
        let view = slots.total().min(room);
        self.strip.slots = slots;
        self.strip.origin = point(8.0 - ui.scroll_position(SCROLL), area.bottom() - m.tab);
        ui.row()
            .size(FILL, area.h)
            .fill(c.window)
            .align(Align::End)
            .region(Region::Caption)
            .children(|ui| {
                // The seam below the strip, interrupted by the selected tab.
                let pixel = ui.pixel();
                ui.row()
                    .pin(point(0.0, 1.0), Point::default())
                    .size(area.w, pixel)
                    .fill(c.line)
                    .done();
                ui.row().size(8.0, m.tab).done();
                ui.row()
                    .id(SCROLL)
                    .size(view, m.tab)
                    .scroll_x()
                    .arrows(X)
                    .a11y(|a| {
                        a.role = Role::TabList;
                        a.label = Some("Tabs".into());
                        a.count = Some(count);
                        a.automation = Some("tabs");
                    })
                    .children(|ui| {
                        ui.stack()
                            .size(slots.total(), m.tab)
                            .children(|ui| self.tabs(ui, Shape::Strip, view));
                    });
                ui.stack().size(34.0, m.tab).children(|ui| {
                    let plus = IconButton {
                        keys: "Ctrl+T",
                        width: 28.0,
                        height: m.tab - 6.0,
                        glyph: 14.0,
                        ..IconButton::new(Icon::Plus, "New tab", "new-tab")
                    };
                    plus.show(ui, &c, Id::new("plus"), Msg::Do(Command::NewTab));
                });
                ui.spacer().h(FILL).done();
                if self.view.private {
                    self.private_badge(ui);
                }
                self.captions(ui, area.h);
            });
    }

    pub fn private_badge(&self, ui: &mut View) {
        let c = self.c;
        ui.row()
            .h(self.m.tab)
            .pad(Edges::xy(8.0, 0.0))
            .gap(6.0)
            .children(|ui| {
                ui.icon(Icon::Private, 16.0, c.accent).done();
                ui.text("Private", SMALL, c.soft).done();
            });
    }

    /// Builds the visible tabs into their slots.
    fn tabs(&mut self, ui: &mut View, shape: Shape, view: f32) {
        let slots = self.strip.slots;
        let scroll = ui.scroll_position(SCROLL);
        let order = self.order();
        let ready = self.strip.ready;
        for (place, &index) in order.iter().enumerate() {
            let tab = &self.view.tabs[index];
            let active = tab.id == self.view.active;
            let at = slots.rect(place);
            let (start, end) = if slots.vertical {
                (at.y, at.bottom())
            } else {
                (at.x, at.right())
            };
            let moving = self.strip.drag.filter(|d| d.id == tab.id);
            // Long lists only build what can be seen, plus what must keep its state.
            let near = end > scroll - view * 0.5 && start < scroll + view * 1.5;
            if !near && !active && moving.is_none() && !ui.focused(id(tab.id)) {
                continue;
            }
            let id = id(tab.id);
            let mut goal = point(at.x, at.y);
            if let Some(moving) = moving {
                let origin = self.strip.origin;
                goal = if slots.vertical && index >= slots.pinned {
                    point(at.x, moving.at.y - moving.grab.y - origin.y)
                } else if slots.vertical {
                    point(
                        moving.at.x - moving.grab.x - origin.x,
                        moving.at.y - moving.grab.y - origin.y,
                    )
                } else {
                    let far = (slots.total() - at.w).max(0.0);
                    point(
                        (moving.at.x - moving.grab.x - origin.x).clamp(0.0, far),
                        at.y,
                    )
                };
            }
            let place_at = |ui: &mut View, channel, value| {
                if ready && moving.is_none() {
                    ui.animate(id, channel, value, SMOOTH)
                } else {
                    ui.place(id, channel, value)
                }
            };
            let x = place_at(ui, 0, goal.x);
            let y = place_at(ui, 1, goal.y);
            let w = place_at(ui, 2, at.w);
            let shown = if ready {
                ui.animate_from(id, 3, 0.0, 1.0, SMOOTH)
            } else {
                ui.place(id, 3, 1.0)
            };
            let before = place.checked_sub(1).map(|i| &self.view.tabs[order[i]]);
            let line = shape == Shape::Strip
                && !active
                && before.is_some_and(|b| {
                    b.id != self.view.active && !ui.hot(crate::tabs::id(b.id)) && !ui.hot(id)
                });
            let tile = index < slots.pinned || slots.size.x < 80.0;
            let shape = match shape {
                Shape::Row if tile => Shape::Tile,
                other => other,
            };
            self.tab(
                ui,
                tab,
                place,
                shape,
                rect(x, y, w, at.h),
                shown,
                line,
                moving.is_some(),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tab(
        &self,
        ui: &mut View,
        tab: &Tab,
        place: usize,
        shape: Shape,
        at: Rect,
        shown: f32,
        line: bool,
        dragged: bool,
    ) {
        let c = self.c;
        let id = id(tab.id);
        let active = tab.id == self.view.active;
        let hot = ui.hot(id) || ui.held(id.with(1)) || dragged;
        let asleep = matches!(tab.lifecycle, Lifecycle::Discarded | Lifecycle::Frozen);
        let strip = shape == Shape::Strip;
        let narrow = tab.pinned || shape == Shape::Tile || at.w < 56.0;
        let fill = if active && strip {
            c.chrome
        } else {
            let tile = shape == Shape::Tile && tab.pinned && at.w > PINNED;
            let rest = if active {
                c.chosen
            } else if tile {
                c.hover
            } else {
                Color::CLEAR
            };
            let hover = if active || tile { c.chosen } else { c.hover };
            ui.tint(id, rest, hover, if strip { c.press } else { c.chosen })
        };
        let ink = if active || hot {
            c.text
        } else if asleep {
            c.faint
        } else {
            c.soft
        };
        let border = if !strip || (!active && !dragged) {
            Color::CLEAR
        } else {
            c.line
        };
        let radius = if strip { 6.0 } else { 5.0 };
        let close = !narrow && (active || hot || ui.focused(id)) && (active || at.w >= 96.0);
        let hint = {
            let mut text = tab.title.clone();
            if tab.page == Page::Web {
                text = format!("{text}\n{}", host(&tab.url));
            }
            if let Some(state) = state(tab) {
                text = format!("{text}\n{state}");
            }
            text
        };
        let mut element = ui
            .row()
            .id(id)
            .pin(Point::default(), point(at.x, at.y))
            .size(at.w, at.h)
            .radius(radius)
            .fill(if dragged && !active {
                c.press.over(c.window)
            } else {
                fill
            })
            .border(1.0, border)
            .opacity(shown)
            .raise(active || dragged)
            .on_press(Msg::Do(Command::Select(tab.id)))
            .on_middle(Msg::Close(tab.id))
            .on_menu(Msg::TabMenu(tab.id))
            .on_drag(6.0, {
                let tab = tab.id;
                move |drag| Msg::DragTab(tab, drag)
            })
            .hint(&hint)
            .stop(active)
            .ring(if strip { -3.0 } else { -1.0 })
            .a11y(|a| {
                a.role = Role::Tab;
                a.label = Some(tab.title.as_str().into());
                a.selected = Some(active);
                a.index = Some(place);
                let mut notes = Vec::new();
                notes.extend(tab.pinned.then_some("Pinned"));
                notes.extend(tab.muted.then_some("Muted"));
                notes.extend(tab.loading.then_some("Loading"));
                notes.extend(state(tab));
                a.description = (!notes.is_empty()).then(|| notes.join(", ").into());
            })
            .clip();
        if strip {
            element = element.flat(Side::Bottom);
        }
        element.children(|ui| {
            if line {
                ui.row()
                    .pin(point(0.0, 0.5), Point::default())
                    .size(1.0, 14.0)
                    .fill(c.line)
                    .done();
            }
            if narrow {
                ui.stack().size(FILL, FILL).children(|ui| {
                    ui.stack()
                        .size(16.0, 16.0)
                        .children(|ui| self.emblem(ui, tab));
                    self.badge(ui, tab, true);
                });
                return;
            }
            let lead = if strip { 11.0 } else { 10.0 };
            ui.row()
                .size(FILL, FILL)
                .pad(Edges::new(lead, 0.0, 5.0, 0.0))
                .gap(8.0)
                .children(|ui| {
                    ui.stack()
                        .size(16.0, 16.0)
                        .children(|ui| self.emblem(ui, tab));
                    ui.text(&tab.title, BODY, ink).w(FILL).done();
                    self.badge(ui, tab, false);
                    if close {
                        let button = IconButton {
                            width: 20.0,
                            height: 20.0,
                            glyph: 12.0,
                            keys: if active { "Ctrl+W" } else { "" },
                            stop: false,
                            ..IconButton::new(Icon::Close, "Close tab", "close-tab")
                        };
                        button.show(ui, &c, id.with(1), Msg::Close(tab.id));
                    }
                });
        });
    }

    /// Mute and lifecycle marks. Shapes tell them apart, never colour alone.
    fn badge(&self, ui: &mut View, tab: &Tab, corner: bool) {
        let c = self.c;
        let mark = match tab.lifecycle {
            _ if tab.muted => Some((Icon::Muted, "Muted")),
            Lifecycle::Discarded => Some((Icon::Discarded, "Asleep")),
            Lifecycle::Frozen => Some((Icon::Frozen, "Frozen")),
            _ => None,
        };
        let Some((icon, _)) = mark else { return };
        if corner {
            ui.stack()
                .pin(point(0.5, 0.5), point(9.0, 7.0))
                .size(13.0, 13.0)
                .radius(6.5)
                .fill(if tab.id == self.view.active {
                    c.chrome
                } else {
                    c.window
                })
                .children(|ui| ui.icon(icon, 10.0, c.soft).done());
        } else {
            ui.icon(icon, 13.0, c.faint).done();
        }
    }

    /// Favicon, page symbol or a letter. A loading page shows its real progress.
    pub fn emblem(&self, ui: &mut View, tab: &Tab) {
        let c = self.c;
        let asleep = matches!(tab.lifecycle, Lifecycle::Discarded | Lifecycle::Frozen);
        if tab.loading || tab.lifecycle == Lifecycle::Restoring {
            let ring = id(tab.id).with(2);
            let to = tab.progress.clamp(0.06, 1.0);
            let part = ui.animate(ring, 0, to, SMOOTH);
            ui.draw(move |canvas, r| {
                let r = r.grow(-1.5);
                canvas.stroke(r, r.w / 2.0, 1.5, c.outline);
                let (center, radius) = (r.center(), r.w / 2.0 - 0.75);
                let steps = (part * 40.0).ceil().max(1.0);
                let points: Vec<Point> = (0..=steps as usize)
                    .map(|i| {
                        let turn = part * i as f32 / steps * std::f32::consts::TAU;
                        point(
                            center.x + radius * turn.sin(),
                            center.y - radius * turn.cos(),
                        )
                    })
                    .collect();
                canvas.polyline(&points, 1.5, c.accent);
            })
            .size(16.0, 16.0)
            .done();
            return;
        }
        let ink = if tab.id == self.view.active {
            c.text
        } else if asleep {
            c.faint
        } else {
            c.soft
        };
        if let Some((_, image)) = self.icons.get(&tab.id) {
            let part = if asleep { 0.45 } else { 1.0 };
            ui.image(image, 16.0).dim(part, asleep).done();
            return;
        }
        let icon = match tab.page {
            Page::NewTab => Icon::Mark,
            Page::Settings => Icon::Settings,
            Page::Performance => Icon::Gauge,
            Page::History => Icon::History,
            Page::Bookmarks => Icon::Bookmark,
            Page::Downloads => Icon::Download,
            Page::Error => Icon::Warning,
            Page::Web => {
                monogram(ui, &c, host(&tab.url), 16.0, ink);
                return;
            }
        };
        ui.icon(icon, 16.0, ink).done();
    }

    /// The tab list beside the page.
    pub fn sidebar(&mut self, ui: &mut View, width: f32) {
        let (c, m) = (self.c, self.m);
        let area = self.frame.toolbar;
        let window = ui.window();
        let left = self.view.settings.layout == Layout::Left;
        let height = window.h - area.bottom();
        let x = if left { 0.0 } else { window.w - width };
        let rail = width < 110.0;
        let inner = (width - 12.0).max(0.0);
        let count = self.view.tabs.len();
        let pinned = self.view.tabs.iter().filter(|t| t.pinned).count();
        let slots = Slots::sidebar(pinned, count, inner, m.row);
        let head = m.row + 10.0;
        let foot = m.row + 9.0;
        let view = (height - head - foot).max(0.0);
        self.strip.slots = slots;
        self.strip.origin = point(x + 6.0, area.bottom() + head - ui.scroll_position(SCROLL));
        ui.column()
            .id(SIDEBAR)
            .pin(Point::default(), point(x, area.bottom()))
            .size(width, height)
            .fill(c.window)
            .edge(if left { Side::Right } else { Side::Left }, c.line)
            .children(|ui| {
                ui.row()
                    .h(head)
                    .pad(Edges::new(6.0, 6.0, 6.0, 4.0))
                    .children(|ui| {
                        self.side_button(
                            ui,
                            Id::new("plus"),
                            Icon::Plus,
                            "New tab",
                            "Ctrl+T",
                            rail,
                            Msg::Do(Command::NewTab),
                        );
                    });
                ui.column()
                    .id(SCROLL)
                    .size(width, view)
                    .pad(Edges::xy(6.0, 0.0))
                    .align(Align::Start)
                    .scroll_y()
                    .arrows(Y)
                    .a11y(|a| {
                        a.role = Role::TabList;
                        a.vertical = true;
                        a.label = Some("Tabs".into());
                        a.count = Some(count);
                        a.automation = Some("tabs");
                    })
                    .children(|ui| {
                        ui.stack().size(inner, slots.total()).children(|ui| {
                            if pinned > 0 && pinned < count {
                                let pixel = ui.pixel();
                                ui.row()
                                    .pin(Point::default(), point(0.0, slots.lead.y - 5.0))
                                    .size(inner, pixel)
                                    .fill(c.line)
                                    .done();
                            }
                            self.tabs(ui, Shape::Row, view);
                        });
                    });
                let (icon, label) = match (left, self.view.settings.sidebar_collapsed) {
                    (true, false) | (false, true) => (Icon::ChevronLeft, "Collapse sidebar"),
                    (true, true) | (false, false) => (Icon::ChevronRight, "Collapse sidebar"),
                };
                let label = if self.view.settings.sidebar_collapsed {
                    "Expand sidebar"
                } else {
                    label
                };
                ui.row()
                    .h(foot)
                    .pad(Edges::new(6.0, 4.0, 6.0, 5.0))
                    .edge(Side::Top, c.line)
                    .children(|ui| {
                        let message = self.with_settings(|s| s.sidebar_collapsed ^= true);
                        self.side_button(ui, Id::new("collapse"), icon, label, "", rail, message);
                    });
            });
        // The handle lies on the edge and reaches a little over the page.
        let edge = if left { width - 3.0 } else { x - 2.0 };
        let handle = Id::new("sidebar.edge");
        let near = ui.hot(handle) || ui.held(handle) || self.drag_side.is_some();
        let near = near || ui.focus_visible(handle);
        let glow = ui.animate(handle, 0, f32::from(u8::from(near)), QUICK);
        let settings = self.view.settings;
        ui.stack()
            .id(handle)
            .pin(Point::default(), point(edge, area.bottom()))
            .size(5.0, height)
            .cursor(Cursor::ResizeX)
            .on_drag(1.0, Msg::DragSidebar)
            .on_double(Msg::ResetSidebar)
            .on_adjust(move |at| {
                let mut settings = settings;
                let width = if left { at } else { f64::from(window.w) - at };
                settings.sidebar_width = width.round() as u16;
                settings.sidebar_collapsed = false;
                Msg::Do(Command::SetSettings(settings))
            })
            .stop(true)
            .ring(1.0)
            .a11y(|a| {
                let ends = if left {
                    (WIDTHS.0, WIDTHS.1)
                } else {
                    (window.w - WIDTHS.1, window.w - WIDTHS.0)
                };
                a.role = Role::Splitter;
                a.label = Some("Sidebar width".into());
                a.vertical = true;
                a.number = Some(Numeric {
                    value: f64::from(if left { width } else { window.w - width }),
                    min: f64::from(ends.0),
                    max: f64::from(ends.1),
                    step: 8.0,
                });
                a.value = Some(format!("{width:.0} pixels").into());
            })
            .children(|ui| {
                ui.row()
                    .size(2.0, FILL)
                    .fill(c.accent.fade(glow))
                    .align_self(Align::Stretch)
                    .done();
            });
    }

    #[allow(clippy::too_many_arguments)]
    fn side_button(
        &self,
        ui: &mut View,
        id: Id,
        icon: Icon,
        label: &str,
        keys: &'static str,
        rail: bool,
        message: Msg,
    ) {
        let c = self.c;
        let fill = ui.tint(id, Color::CLEAR, c.hover, c.press);
        let ink = if ui.hot(id) { c.text } else { c.soft };
        let mut row = ui
            .row()
            .id(id)
            .size(FILL, self.m.row)
            .radius(5.0)
            .pad(Edges::xy(10.0, 0.0))
            .gap(8.0)
            .fill(fill)
            .clip()
            .on_click(message)
            .stop(true)
            .ring(-1.0)
            .a11y(|a| {
                a.role = Role::Button;
                a.label = Some(label.into());
                a.shortcut = (!keys.is_empty()).then_some(keys);
            });
        if rail {
            let keys = if keys.is_empty() {
                String::new()
            } else {
                format!("  ({keys})")
            };
            row = row.hint(&format!("{label}{keys}"));
        }
        row.children(|ui| {
            ui.icon(icon, 16.0, ink).done();
            if !rail {
                ui.text(label, BODY, ink).w(FILL).done();
                ui.text(keys, TINY, c.faint).done();
            }
        });
    }
}

/// The first letter of a site for pages without an icon.
pub fn monogram(ui: &mut View, c: &crate::theme::Palette, host: &str, size: f32, ink: Color) {
    let name = host.strip_prefix("www.").unwrap_or(host);
    let letter: String = name
        .chars()
        .find(|ch| ch.is_alphanumeric())
        .map(|ch| ch.to_uppercase().collect())
        .unwrap_or_default();
    ui.stack()
        .size(size, size)
        .radius(size / 5.0)
        .fill(c.chosen)
        .children(|ui| {
            let style = TextStyle {
                size: size * 0.625,
                line: size,
                ..LETTER
            };
            ui.text(&letter, style, ink).done();
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_of_a_strip_follow_each_other() {
        let s = Slots::horizontal(2, 5, 100.0, 32.0);
        assert_eq!(s.rect(1), rect(36.0, 0.0, 36.0, 32.0));
        assert_eq!(s.rect(2), rect(72.0, 0.0, 100.0, 32.0));
        assert_eq!(s.total(), 372.0);
        // A tab never leaves its own part of the strip.
        assert_eq!(s.nearest(point(0.0, 16.0), false), 2);
        assert_eq!(s.nearest(point(1000.0, 16.0), true), 1);
        assert_eq!(s.nearest(point(230.0, 16.0), false), 3);
    }

    #[test]
    fn pinned_tabs_in_a_sidebar_wrap_into_rows() {
        let s = Slots::sidebar(7, 10, 220.0, 34.0);
        assert_eq!(s.columns, 5);
        assert_eq!(s.rect(5).x, 0.0);
        assert!(s.rect(5).y > s.rect(4).y);
        assert!(s.rect(4).right() <= 220.01);
        assert!(s.rect(7).y >= s.rect(6).bottom());
        let rail = Slots::sidebar(3, 4, 36.0, 34.0);
        assert_eq!(rail.columns, 1);
        assert_eq!(rail.rect(2).x, 0.0);
        assert_eq!(rail.rect(2).w, 36.0);
    }
}
