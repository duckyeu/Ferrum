//! Tabs along the top edge or in a sidebar. Both layouts share the elements, the order
//! and the way tabs move while they are dragged.
use crate::app::{Msg, SIDEBAR, Shell};
use crate::groups::{Cell, Head, cells};
use crate::omnibox::host;
use crate::theme::{BODY, SMALL, radius};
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
use ferrum_ui::shape::Icon;
use ferrum_ui::text::{Family, TextStyle};
use std::ops::Range;
use std::rc::Rc;

const SCROLL: Id = Id::new("tabs");
const MARK: Id = Id::new("tabs.mark");
const PINNED: f32 = 36.0;
const NARROW: f32 = 64.0;
const WIDE: f32 = 220.0;
const TILE: f32 = 40.0;
/// Between pinned tiles, and between tabs that follow each other.
const GAP: f32 = 4.0;
const SEAM: f32 = 2.0;
/// Left of the first tab, in line with the page below.
const START: f32 = 6.0;
/// Smallest and largest sidebar.
/// The narrowest holds the row of buttons below the tabs.
pub const WIDTHS: (f32, f32) = (192.0, 480.0);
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
    /// The selected tab and where its highlight was drawn last.
    mark: Option<(TabId, Rect)>,
    /// Closed tabs that still give their space away.
    ghosts: Vec<Ghost>,
    /// Tabs that were just opened. Others only come into view, which is no event.
    fresh: Vec<TabId>,
}

struct Ghost {
    tab: Tab,
    at: Rect,
}

/// One tab of a frame: its place in the order, its rectangle and how it is drawn.
#[derive(Clone, Copy)]
struct Placed {
    index: usize,
    place: usize,
    shape: Shape,
    /// Its slot, which it owns for the pointer from the first moment.
    at: Rect,
    /// The part that is drawn while it opens.
    seen: Rect,
    line: bool,
    dragged: bool,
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

    /// Free space above a tab, and its height.
    pub fn line(&self) -> (f32, f32) {
        (self.slots.inset, self.slots.size.y - self.slots.inset)
    }
}

/// Places of tabs relative to the first one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slots {
    pinned: usize,
    count: usize,
    /// Pinned tabs form rows of this many tiles.
    columns: usize,
    tile: Point,
    size: Point,
    /// Where the other tabs begin.
    lead: Point,
    /// Free space above the tabs of a strip, which belongs to them for the pointer.
    inset: f32,
    vertical: bool,
    /// Places of the tabs that are not pinned, if groups have names between them.
    cells: Rc<[Cell]>,
}

impl Slots {
    fn horizontal(pinned: usize, count: usize, width: f32, height: f32, inset: f32) -> Self {
        Self {
            pinned,
            count,
            columns: pinned.max(1),
            tile: point(PINNED, height + inset),
            size: point(width, height + inset),
            lead: point(pinned as f32 * (PINNED + SEAM), 0.0),
            inset,
            vertical: false,
            cells: Rc::default(),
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
            inset: 0.0,
            vertical: true,
            cells: Rc::default(),
        }
    }

    fn with_groups(mut self, heads: &mut [Head]) -> Self {
        let size = if self.vertical {
            self.size.y
        } else {
            self.size.x
        };
        self.cells = cells(heads, self.pinned, self.count, size, SEAM);
        self
    }

    fn cell(&self, i: usize) -> Option<&Cell> {
        self.cells.get(i.checked_sub(self.pinned)?)
    }

    fn rect(&self, i: usize) -> Rect {
        if i < self.pinned {
            let gap = if self.vertical { GAP } else { SEAM };
            let (column, row) = (i % self.columns, i / self.columns);
            return rect(
                column as f32 * (self.tile.x + gap),
                row as f32 * (self.tile.y + gap),
                self.tile.x,
                self.tile.y,
            );
        }
        if let Some(cell) = self.cell(i) {
            return if self.vertical {
                rect(0.0, self.lead.y + cell.start, self.size.x, cell.size)
            } else {
                rect(self.lead.x + cell.start, 0.0, cell.size, self.size.y)
            };
        }
        let n = (i - self.pinned) as f32;
        if self.vertical {
            let y = self.lead.y + n * (self.size.y + SEAM);
            rect(0.0, y, self.size.x, self.size.y)
        } else {
            let x = self.lead.x + n * (self.size.x + SEAM);
            rect(x, 0.0, self.size.x, self.size.y)
        }
    }

    fn total(&self) -> f32 {
        let last = self.rect(self.count);
        if self.vertical { last.y } else { last.x }
    }

    /// The slot nearest to a point, among those the dragged tab may take. A collapsed
    /// group is passed as a whole, in the direction away from the present slot.
    fn nearest(&self, at: Point, pinned: bool, now: usize) -> usize {
        let range: Range<usize> = if pinned {
            0..self.pinned
        } else {
            self.pinned..self.count
        };
        let free = |i: &usize| match self.cell(*i) {
            Some(cell) if cell.hidden => (cell.first && *i < now) || (cell.last && *i > now),
            _ => true,
        };
        range
            .filter(free)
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
                let (slots, origin) = (self.strip.slots.clone(), self.strip.origin);
                let pinned = self.view.tabs[index].pinned;
                if let Some(moving) = &mut self.strip.drag {
                    moving.at = drag.at;
                    let size = if pinned { slots.tile } else { slots.size };
                    let center = point(
                        drag.at.x - moving.grab.x + size.x / 2.0 - origin.x,
                        drag.at.y - moving.grab.y + size.y / 2.0 - origin.y,
                    );
                    moving.to = slots.nearest(center, pinned, moving.to);
                }
                self.scroll_at_edge(drag.at, cx);
            }
            Phase::End => {
                if let Some(moving) = self.strip.drag.take()
                    && moving.to != index
                {
                    // Shown at once, confirmed by the next snapshot.
                    let group = self.lands_in(&self.view.tabs[index], moving.to);
                    let mut item = self.view.tabs.remove(index);
                    item.group = group;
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

    /// Tabs that were just closed stay for a moment as pictures that make room.
    pub fn leave_ghosts(&mut self, old: &ferrum_contract::Snapshot, cx: &Cx<Msg>) {
        let now = &self.view.tabs;
        if self.strip.ready {
            let new = now.iter().map(|t| t.id);
            let new = new.filter(|id| old.tabs.iter().all(|t| t.id != *id));
            self.strip.fresh = new
                .chain(self.strip.fresh.iter().copied())
                .take(8)
                .collect();
        }
        let gone = |t: &&Tab| now.iter().all(|n| n.id != t.id);
        if !self.strip.ready || old.tabs.iter().filter(gone).count() > 4 {
            return;
        }
        let origin = self.strip.origin;
        let ghosts = old.tabs.iter().filter(gone).filter_map(|tab| {
            let at = cx.rect(id(tab.id))?;
            Some(Ghost {
                tab: tab.clone(),
                at: at.offset(-origin.x, -origin.y),
            })
        });
        self.strip.ghosts.extend(ghosts);
    }

    /// The row of tabs in the title bar.
    pub fn strip(&mut self, ui: &mut View) {
        let (c, m, area) = (self.c, self.m, self.frame.strip);
        let captions = crate::toolbar::CAPTIONS;
        let count = self.view.tabs.len();
        let pinned = self.view.tabs.iter().filter(|t| t.pinned).count();
        let badge = if self.view.private { 84.0 } else { 0.0 };
        let room = (area.w - START - 34.0 - 48.0 - badge - captions).max(NARROW);
        let dragged = self.strip.drag.map(|d| d.id);
        let mut heads = self.heads(ui, &self.order(), dragged);
        let names: f32 = heads.iter().map(|h| h.length + SEAM).sum();
        let shut = heads.iter().filter(|h| h.group.collapsed);
        let shut: usize = shut.map(|h| h.count).sum();
        let others = (count - pinned - shut).max(1) as f32;
        let fair = (room - names - pinned as f32 * (PINNED + SEAM)) / others - SEAM;
        let fair = fair.clamp(NARROW, WIDE);
        if ui.pointer().is_none_or(|p| !area.contains(p)) {
            self.strip.keep = None;
        }
        let width = self.strip.keep.map_or(fair, |keep| keep.min(fair));
        self.strip.width = width;
        let slots = Slots::horizontal(pinned, count, width, m.tab, area.h - m.tab);
        let slots = slots.with_groups(&mut heads);
        self.strip.slots = slots.clone();
        self.strip.origin = point(START - ui.scroll_position(SCROLL), area.y);
        // The button follows the last tab. The list itself always has all the room, so
        // its size does not change while tabs move.
        let end = slots.total().min(room);
        let end = if self.strip.ready {
            ui.animate(SCROLL, 1, end, SMOOTH)
        } else {
            ui.place(SCROLL, 1, end)
        };
        ui.row()
            .size(FILL, area.h)
            .region(Region::Caption)
            .children(|ui| {
                ui.row().size(START, area.h).done();
                ui.row()
                    .id(SCROLL)
                    .size(room, area.h)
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
                            .size(slots.total(), area.h)
                            .children(|ui| self.tabs(ui, Shape::Strip, room, &heads));
                    });
                ui.spacer().h(FILL).done();
                if self.view.private {
                    self.private_badge(ui);
                }
                self.captions(ui, area.h);
                let plus = IconButton {
                    keys: "Ctrl+T",
                    width: 30.0,
                    height: m.tab - 4.0,
                    glyph: 15.0,
                    ..IconButton::new(Icon::Plus, "New tab", "new-tab")
                };
                ui.stack()
                    .pin(
                        Point::default(),
                        point(START + end + 1.0, area.h - m.tab + 2.0),
                    )
                    .size(30.0, m.tab - 4.0)
                    .children(|ui| {
                        plus.show(ui, &c, Id::new("plus"), Msg::Do(Command::NewTab));
                    });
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
    fn tabs(&mut self, ui: &mut View, shape: Shape, view: f32, heads: &[Head]) {
        self.ghosts(ui, shape);
        let placed = self.arrange(ui, shape, view);
        self.mark(ui, &placed);
        // Names stand before their tabs, as arrow keys and screen readers pass them.
        let seen: Vec<(usize, Rect)> = placed.iter().map(|p| (p.place, p.seen)).collect();
        let lead = self.strip.slots.lead;
        let mut rest = heads;
        for &p in &placed {
            let passed = rest.iter().take_while(|h| h.first <= p.place).count();
            let (now, later) = rest.split_at(passed);
            self.group_heads(ui, now, lead, &seen);
            rest = later;
            self.tab(ui, &self.view.tabs[p.index], p);
        }
        self.group_heads(ui, rest, lead, &seen);
    }

    fn arrange(&self, ui: &mut View, shape: Shape, view: f32) -> Vec<Placed> {
        let slots = &self.strip.slots;
        let scroll = ui.scroll_position(SCROLL);
        let order = self.order();
        let ready = self.strip.ready;
        let mut placed = Vec::new();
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
            if slots.cell(place).is_some_and(|c| c.hidden) && moving.is_none() {
                continue;
            }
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
            // A new tab opens at the speed its neighbours make room.
            let grown = if ready && self.strip.fresh.contains(&tab.id) {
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
            let slot = rect(x, y, w, at.h);
            let seen = match shape {
                Shape::Strip => rect(x, y, w * grown, at.h),
                Shape::Row => rect(x, y, w, at.h * grown),
                Shape::Tile => {
                    let (dx, dy) = (w * (1.0 - grown) / 2.0, at.h * (1.0 - grown) / 2.0);
                    rect(x + dx, y + dy, w * grown, at.h * grown)
                }
            };
            placed.push(Placed {
                index,
                place,
                shape,
                at: slot,
                seen,
                line,
                dragged: moving.is_some(),
            });
        }
        placed
    }

    /// The highlight behind the selected tab. It slides to the next one and from then on
    /// moves with it, so it also follows a tab that is dragged or makes room.
    fn mark(&mut self, ui: &mut View, placed: &[Placed]) {
        let c = self.c;
        let active = self.view.active;
        let Some(tab) = placed.iter().find(|p| self.view.tabs[p.index].id == active) else {
            self.strip.mark = None;
            return;
        };
        let inset = self.strip.slots.inset;
        let to = tab.seen;
        let to = rect(to.x, to.y + inset, to.w, to.h - inset);
        let ends = |r: Rect| [r.x, r.y, r.right(), r.bottom()];
        let mut now = ends(to);
        let from = self.strip.mark.filter(|m| m.0 != active).map(|m| ends(m.1));
        for (side, value) in now.iter_mut().enumerate() {
            let channel = side as u8;
            if !self.strip.ready {
                ui.place(MARK, channel, 0.0);
                continue;
            }
            if let Some(from) = from {
                ui.place(MARK, channel, from[side] - *value);
            }
            *value += ui.animate(MARK, channel, 0.0, SMOOTH);
        }
        let at = rect(
            now[0],
            now[1],
            (now[2] - now[0]).max(0.0),
            (now[3] - now[1]).max(0.0),
        );
        self.strip.mark = Some((active, at));
        let lift = ui.animate(MARK, 4, f32::from(u8::from(tab.dragged)), QUICK);
        let mut mark = ui
            .row()
            .pin(Point::default(), point(at.x, at.y))
            .size(at.w, at.h)
            .radius(radius::ROW)
            .fill(c.tab)
            .border(1.0, c.line)
            .raise(tab.dragged);
        if lift > 0.0 {
            mark = mark.shadow(c.lift(lift));
        }
        mark.done();
    }

    /// Closed tabs shrink at the speed their neighbours close the gap.
    fn ghosts(&mut self, ui: &mut View, shape: Shape) {
        let c = self.c;
        let inset = self.strip.slots.inset;
        let ready = self.strip.ready;
        let mut ghosts = std::mem::take(&mut self.strip.ghosts);
        ghosts.retain(|ghost| {
            let key = Id::new("ghost").with(ghost.tab.id.0);
            let left = ui.animate_from(key, 0, 1.0, 0.0, SMOOTH);
            let ink = ui.animate_from(key, 1, 1.0, 0.0, QUICK);
            // A tab can come back, and a new layout has other places.
            if left <= 0.02 || !ready || self.view.tabs.iter().any(|t| t.id == ghost.tab.id) {
                return false;
            }
            let at = ghost.at;
            let (w, h) = if shape == Shape::Strip {
                (at.w * left, at.h)
            } else {
                (at.w, at.h * left)
            };
            ui.row()
                .pin(Point::default(), point(at.x, at.y + inset))
                .size(w, h - inset)
                .pad(Edges::new(10.0, 0.0, 4.0, 0.0))
                .gap(9.0)
                .clip()
                .children(|ui| {
                    if let Some((_, image)) = self.icons.get(&ghost.tab.id) {
                        ui.image(image, 16.0).dim(ink, false).done();
                    } else {
                        ui.row().size(16.0, 16.0).done();
                    }
                    ui.text(&ghost.tab.title, BODY, c.soft.fade(ink))
                        .w(FILL)
                        .done();
                });
            true
        });
        self.strip.ghosts = ghosts;
    }

    fn tab(&self, ui: &mut View, tab: &Tab, p: Placed) {
        let (c, at) = (self.c, p.at);
        let id = id(tab.id);
        let active = tab.id == self.view.active;
        let hot = ui.hot(id) || ui.held(id.with(1)) || p.dragged;
        let asleep = matches!(tab.lifecycle, Lifecycle::Discarded | Lifecycle::Frozen);
        let narrow = tab.pinned || p.shape == Shape::Tile || p.seen.w < 56.0;
        let tile = p.shape == Shape::Tile && tab.pinned && at.w > PINNED;
        let rest = if tile && !active {
            c.hover
        } else {
            Color::CLEAR
        };
        let fill = if active {
            Color::CLEAR
        } else if p.dragged {
            c.press.over(c.window)
        } else {
            ui.tint(id, rest, if tile { c.chosen } else { c.hover }, c.press)
        };
        let quiet = if asleep { c.faint } else { c.soft };
        let on = ui.animate(id, 4, f32::from(u8::from(active || hot)), QUICK);
        let ink = quiet.mix(c.text, on);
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
        let ring = if ui.focus_visible(id) {
            (2.0, c.accent)
        } else {
            (0.0, Color::CLEAR)
        };
        let inset = self.strip.slots.inset;
        let part = rect(
            p.seen.x - at.x,
            p.seen.y - at.y + inset,
            p.seen.w,
            p.seen.h - inset,
        );
        // The element reaches to the top edge of the window, its picture does not.
        ui.stack()
            .id(id)
            .pin(Point::default(), point(at.x, at.y))
            .size(at.w, at.h)
            .raise(active || p.dragged)
            .on_press(Msg::Do(Command::Select(tab.id)))
            .on_middle(Msg::Close(tab.id))
            .on_menu(Msg::TabMenu(tab.id))
            .on_drag(6.0, {
                let tab = tab.id;
                move |drag| Msg::DragTab(tab, drag)
            })
            .hint(&hint)
            .stop(active)
            .a11y(|a| {
                a.role = Role::Tab;
                a.label = Some(tab.title.as_str().into());
                a.selected = Some(active);
                a.index = Some(p.place);
                let mut notes = Vec::new();
                notes.extend(tab.pinned.then_some("Pinned"));
                notes.extend(tab.muted.then_some("Muted"));
                notes.extend(tab.audible.then_some("Plays sound"));
                let captures = "Uses camera, microphone or screen";
                notes.extend(tab.capturing.then_some(captures));
                notes.extend(tab.question.is_some().then_some("Asks something"));
                notes.extend(tab.loading.then_some("Loading"));
                notes.extend(state(tab));
                a.description = (!notes.is_empty()).then(|| notes.join(", ").into());
            })
            .children(|ui| {
                let mut picture = ui
                    .row()
                    .pin(Point::default(), point(part.x, part.y))
                    .size(part.w, part.h)
                    .radius(radius::ROW)
                    .fill(fill)
                    .border(ring.0, ring.1);
                if p.seen != at {
                    picture = picture.clip();
                }
                picture.children(|ui| {
                    if p.line {
                        ui.row()
                            .pin(point(0.0, 0.5), Point::default())
                            .size(1.0, 14.0)
                            .fill(c.line)
                            .done();
                    }
                    self.label(ui, tab, narrow, ink, close);
                });
            });
    }

    fn label(&self, ui: &mut View, tab: &Tab, narrow: bool, ink: Color, close: bool) {
        let c = self.c;
        if narrow {
            ui.stack().size(FILL, FILL).children(|ui| {
                ui.stack()
                    .size(16.0, 16.0)
                    .children(|ui| self.emblem(ui, tab));
                self.badge(ui, tab, true);
            });
            return;
        }
        ui.row()
            .size(FILL, FILL)
            .pad(Edges::new(10.0, 0.0, 6.0, 0.0))
            .gap(9.0)
            .children(|ui| {
                ui.stack()
                    .size(16.0, 16.0)
                    .children(|ui| self.emblem(ui, tab));
                ui.text(&tab.title, BODY, ink).w(FILL).done();
                self.badge(ui, tab, false);
                if close {
                    let active = tab.id == self.view.active;
                    let button = IconButton {
                        width: 20.0,
                        height: 20.0,
                        glyph: 12.0,
                        keys: if active { "Ctrl+W" } else { "" },
                        stop: false,
                        ..IconButton::new(Icon::Close, "Close tab", "close-tab")
                    };
                    button.show(ui, &c, id(tab.id).with(1), Msg::Close(tab.id));
                }
            });
    }

    fn mute_button(&self, ui: &mut View, tab: &Tab) {
        let (icon, label) = if tab.muted {
            (Icon::Muted, "Unmute tab")
        } else {
            (Icon::Sound, "Mute tab")
        };
        let button = IconButton {
            width: 20.0,
            height: 20.0,
            glyph: 13.0,
            ..IconButton::new(icon, label, "mute-tab")
        };
        let message = Msg::Do(Command::ToggleMute(tab.id));
        button.show(ui, &self.c, id(tab.id).with(3), message);
    }

    /// Mute and lifecycle marks. Shapes tell them apart, never colour alone.
    fn badge(&self, ui: &mut View, tab: &Tab, corner: bool) {
        let c = self.c;
        let mark = match tab.lifecycle {
            _ if tab.question.is_some() && tab.id != self.view.active => {
                Some((Icon::Info, "Asks something"))
            }
            _ if tab.capturing => Some((Icon::Camera, "Uses camera, microphone or screen")),
            _ if (tab.muted || tab.audible) && !corner => return self.mute_button(ui, tab),
            _ if tab.muted => Some((Icon::Muted, "Muted")),
            _ if tab.audible => Some((Icon::Sound, "Plays sound")),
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
            Page::Passwords => Icon::Key,
            Page::Error => Icon::Warning,
            Page::Web => {
                monogram(ui, &c, host(&tab.url), 16.0, ink);
                return;
            }
        };
        ui.icon(icon, 16.0, ink).done();
    }

    /// The tab list beside the page.
    pub fn sidebar(&mut self, ui: &mut View) {
        let (c, m) = (self.c, self.m);
        let width = self.side;
        let area = self.frame.toolbar;
        let window = ui.window();
        let left = self.view.settings.layout == Layout::Left;
        let height = window.h - area.bottom();
        let x = if left { 0.0 } else { window.w - width };
        let rail = width < 110.0;
        let inner = (width - 12.0).max(0.0);
        let count = self.view.tabs.len();
        let pinned = self.view.tabs.iter().filter(|t| t.pinned).count();
        let dragged = self.strip.drag.map(|d| d.id);
        let mut heads = self.heads(ui, &self.order(), dragged);
        let slots = Slots::sidebar(pinned, count, inner, m.row).with_groups(&mut heads);
        let head = m.row + 8.0;
        let foot = crate::sidebar::foot(&m, rail, self.frame.side.h);
        let view = (height - head - foot).max(0.0);
        self.strip.slots = slots.clone();
        self.strip.origin = point(x + 6.0, area.bottom() + head - ui.scroll_position(SCROLL));
        ui.column()
            .id(SIDEBAR)
            .pin(Point::default(), point(x, area.bottom()))
            .size(width, height)
            .clip()
            .children(|ui| {
                ui.row()
                    .h(head)
                    .pad(Edges::new(6.0, 0.0, 6.0, 8.0))
                    .children(|ui| self.new_tab_row(ui, rail));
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
                                    .pin(Point::default(), point(4.0, slots.lead.y - 5.0))
                                    .size(inner - 8.0, pixel)
                                    .fill(c.line)
                                    .done();
                            }
                            self.tabs(ui, Shape::Row, view, &heads);
                        });
                    });
                self.foot(ui, rail, slots.total() > view);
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
        let s = Slots::horizontal(2, 5, 100.0, 32.0, 0.0);
        assert_eq!(s.rect(1), rect(38.0, 0.0, 36.0, 32.0));
        assert_eq!(s.rect(2), rect(76.0, 0.0, 100.0, 32.0));
        assert_eq!(s.total(), 382.0);
        // A tab never leaves its own part of the strip.
        assert_eq!(s.nearest(point(0.0, 16.0), false, 2), 2);
        assert_eq!(s.nearest(point(1000.0, 16.0), true, 0), 1);
        assert_eq!(s.nearest(point(230.0, 16.0), false, 2), 3);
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
