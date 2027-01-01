//! Groups of tabs: their names among the tabs, their menu and their colours.
use crate::app::{Msg, Shell};
use crate::form::Subject;
use crate::menu::{Item, Menu};
use crate::theme::{BODY, Palette, SMALL, TINY, hue_color, radius};
use crate::widgets::View;
use ferrum_contract::{Command, Group, GroupColor, GroupId, Layout, Tab, TabId};
use ferrum_core::groups::landing;
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::geom::{Edges, Point, Rect, point};
use ferrum_ui::layout::{Align, FILL, X};
use ferrum_ui::motion::SMOOTH;
use ferrum_ui::runtime::Cx;
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;
use std::rc::Rc;

/// Names longer than this end in dots.
const WIDEST: f32 = 120.0;
/// A tab menu offers this many groups.
const OFFERED: usize = 8;

pub fn id(group: GroupId) -> Id {
    Id::new("group").with(group.0)
}

/// The name of a group and the places of its tabs in the order on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub group: Group,
    pub first: usize,
    pub count: usize,
    /// Size along the strip or the sidebar.
    pub length: f32,
    /// Start of the name.
    pub at: f32,
}

/// Where a place of the order is, along the strip or the sidebar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub start: f32,
    pub size: f32,
    pub hidden: bool,
    /// Hidden places next to the outside of their group.
    pub first: bool,
    pub last: bool,
}

/// Places names and tabs one after another. The last cell is the end of everything.
pub fn cells(heads: &mut [Head], pinned: usize, count: usize, size: f32, gap: f32) -> Rc<[Cell]> {
    if heads.is_empty() {
        return Rc::default();
    }
    let mut at = 0.0;
    let mut list = Vec::with_capacity(count - pinned + 1);
    for place in pinned..=count {
        if let Some(head) = heads.iter_mut().find(|h| h.first == place) {
            head.at = at;
            at += head.length + gap;
        }
        let inside = |h: &&Head| (h.first..h.first + h.count).contains(&place);
        let shut = heads.iter().find(inside).filter(|h| h.group.collapsed);
        list.push(match shut {
            Some(h) => Cell {
                start: h.at,
                size: h.length,
                hidden: true,
                first: place == h.first,
                last: place + 1 == h.first + h.count,
            },
            None => Cell {
                start: at,
                size,
                hidden: false,
                first: false,
                last: false,
            },
        });
        if shut.is_none() {
            at += size + gap;
        }
    }
    list.into()
}

fn color(c: &Palette, color: GroupColor) -> Color {
    let seed = match color {
        GroupColor::Blue => hue_color(255.0),
        GroupColor::Green => hue_color(150.0),
        GroupColor::Yellow => hue_color(95.0),
        GroupColor::Orange => hue_color(55.0),
        GroupColor::Red => hue_color(20.0),
        GroupColor::Purple => hue_color(310.0),
        GroupColor::Grey => c.soft,
    };
    seed.readable_on(c.raised, 3.0)
}

fn color_name(color: GroupColor) -> &'static str {
    match color {
        GroupColor::Blue => "Blue",
        GroupColor::Green => "Green",
        GroupColor::Yellow => "Yellow",
        GroupColor::Orange => "Orange",
        GroupColor::Red => "Red",
        GroupColor::Purple => "Purple",
        GroupColor::Grey => "Grey",
    }
}

/// What people can call a group, also without a name.
fn title(group: &Group) -> String {
    if group.name.is_empty() {
        format!("{} group", color_name(group.color))
    } else {
        group.name.clone()
    }
}

impl Shell {
    /// Names of groups in the order on screen. The dragged tab has its new group already.
    pub fn heads(&self, ui: &View, order: &[usize], dragged: Option<TabId>) -> Vec<Head> {
        let mut heads: Vec<Head> = Vec::new();
        if self.view.groups.is_empty() {
            return heads;
        }
        let rail = self.side < 110.0;
        for (place, &index) in order.iter().enumerate() {
            let tab = &self.view.tabs[index];
            let member = if dragged == Some(tab.id) {
                self.lands_in(tab, place)
            } else {
                tab.group
            };
            let Some(id) = member else { continue };
            if let Some(head) = heads.iter_mut().find(|h| h.group.id == id) {
                head.count += 1;
            } else if let Some(group) = self.view.groups.iter().find(|g| g.id == id) {
                let text = ui.measure(&group.name, SMALL).w.min(WIDEST);
                let count = if group.collapsed { 18.0 } else { 0.0 };
                let length = match self.view.settings.layout {
                    Layout::Horizontal if group.name.is_empty() => 26.0 + count,
                    Layout::Horizontal => text + 18.0 + count,
                    _ if rail => 22.0,
                    _ => 28.0,
                };
                heads.push(Head {
                    group: group.clone(),
                    first: place,
                    count: 1,
                    length: length.ceil(),
                    at: 0.0,
                });
            }
        }
        heads
    }

    pub fn lands_in(&self, tab: &Tab, to: usize) -> Option<GroupId> {
        if tab.pinned {
            return None;
        }
        let others = self.view.tabs.iter().filter(|t| t.id != tab.id);
        landing(others, to, tab.group)
    }

    /// Names, and a line along the tabs of every open group. `lead` is where the tabs
    /// that are not pinned begin.
    pub fn group_heads(&self, ui: &mut View, heads: &[Head], lead: Point, seen: &[(usize, Rect)]) {
        let c = self.c;
        let vertical = self.vertical();
        for head in heads {
            let ink = color(&c, head.group.color);
            let id = id(head.group.id);
            let along = if vertical { lead.y } else { lead.x } + head.at;
            let along = if self.strip.ready {
                ui.animate(id, 0, along, SMOOTH)
            } else {
                ui.place(id, 0, along)
            };
            let (inset, tall) = self.strip.line();
            let width = (self.side - 12.0).max(0.0);
            let at = if vertical {
                point(0.0, along)
            } else {
                point(along, 0.0)
            };
            let members = head.first..head.first + head.count;
            let members = seen.iter().filter(|(place, _)| members.contains(place));
            let end = members
                .map(|(_, r)| if vertical { r.bottom() } else { r.right() })
                .fold(along + head.length, f32::max);
            if !head.group.collapsed {
                let (start, size) = if vertical {
                    (
                        point(0.0, along + head.length + 2.0),
                        (2.0, end - along - head.length - 4.0),
                    )
                } else {
                    (
                        point(along + 4.0, inset + tall - 2.0),
                        (end - along - 8.0, 2.0),
                    )
                };
                ui.row()
                    .pin(Point::default(), start)
                    .size(size.0.max(0.0), size.1.max(0.0))
                    .radius(1.0)
                    .fill(ink)
                    .raise(true)
                    .done();
            }
            let size = if vertical {
                (width, head.length)
            } else {
                (head.length, inset + tall)
            };
            self.group_head(ui, head, at, size, inset, ink);
        }
    }

    fn group_head(
        &self,
        ui: &mut View,
        head: &Head,
        at: Point,
        size: (f32, f32),
        inset: f32,
        ink: Color,
    ) {
        let c = self.c;
        let group = &head.group;
        let id = id(group.id);
        let vertical = self.vertical();
        let rail = vertical && self.side < 110.0;
        let name = title(group);
        let tabs = if head.count == 1 { "tab" } else { "tabs" };
        let fill = ui.tint(id, ink.fade(0.18), ink.fade(0.28), ink.fade(0.36));
        let ring = if ui.focus_visible(id) {
            (2.0, c.accent)
        } else {
            (0.0, Color::CLEAR)
        };
        let to = Group {
            collapsed: !group.collapsed,
            ..group.clone()
        };
        let pad = if vertical { 2.0 } else { 5.0 };
        ui.stack()
            .id(id)
            .pin(Point::default(), at)
            .size(size.0, size.1)
            .on_click(Msg::Do(Command::EditGroup(to)))
            .on_menu(Msg::GroupMenu(group.id))
            .stop(false)
            .hint(&format!("{name}\n{} {tabs}", head.count))
            .a11y(|a| {
                a.role = Role::Button;
                a.label = Some(format!("Group {name}, {} {tabs}", head.count).into());
                a.expanded = Some(!group.collapsed);
                a.automation = Some("tab-group");
            })
            .children(|ui| {
                let top = if vertical { pad } else { inset + pad };
                ui.row()
                    .pin(Point::default(), point(0.0, top))
                    .size(size.0, (size.1 - top - pad).max(0.0))
                    .radius(radius::CONTROL)
                    .pad(Edges::xy(if rail { 0.0 } else { 9.0 }, 0.0))
                    .gap(6.0)
                    .fill(fill)
                    .border(ring.0, ring.1)
                    .children(|ui| {
                        let count = head.count.to_string();
                        if rail {
                            ui.stack()
                                .size(FILL, FILL)
                                .children(|ui| ui.text(&count, TINY, c.text).done());
                            return;
                        }
                        if group.name.is_empty() && !vertical {
                            ui.row().size(8.0, 8.0).radius(4.0).fill(ink).done();
                        } else {
                            let text =
                                ui.text(if vertical { &name } else { &group.name }, SMALL, c.text);
                            if vertical {
                                text.w(FILL)
                            } else {
                                text.max_w(WIDEST)
                            }
                            .done();
                        }
                        if group.collapsed {
                            ui.text(&count, TINY, c.soft).done();
                        }
                        if vertical {
                            let icon = if group.collapsed {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            };
                            ui.icon(icon, 12.0, c.soft).done();
                        }
                    });
            });
    }

    pub fn group_menu(&self, group: GroupId, cx: &Cx<Msg>) -> Option<Menu> {
        let now = self.view.groups.iter().find(|g| g.id == group)?;
        let send = |command| Msg::Do(command);
        let inside = |t: &&Tab| t.group == Some(group);
        let members: Rc<[TabId]> = self.view.tabs.iter().filter(inside).map(|t| t.id).collect();
        let first = self.view.tabs.iter().position(|t| inside(&t))?;
        let before = first
            .checked_sub(1)
            .is_some_and(|i| !self.view.tabs[i].pinned);
        let after = first + members.len() < self.view.tabs.len();
        let (icon, label) = if now.collapsed {
            (Icon::ChevronRight, "Show tabs")
        } else {
            (Icon::ChevronDown, "Hide tabs")
        };
        let toggled = Group {
            collapsed: !now.collapsed,
            ..now.clone()
        };
        let mut items = vec![
            Item::new(icon, label, "", send(Command::EditGroup(toggled))),
            Item::new(
                Icon::Edit,
                "Name and colour…",
                "",
                Msg::Form(Subject::Group(None, now.clone())),
            ),
        ];
        let (back, on) = if self.vertical() {
            (
                (Icon::ChevronUp, "Move group up"),
                (Icon::ChevronDown, "Move group down"),
            )
        } else {
            (
                (Icon::Back, "Move group left"),
                (Icon::Forward, "Move group right"),
            )
        };
        for (possible, (icon, label), forward) in [(before, back, false), (after, on, true)] {
            if possible {
                let command = Command::MoveGroup { id: group, forward };
                items.push(Item::new(icon, label, "", send(command)));
            }
        }
        items.push(Item::Line);
        items.push(Item::plain("Ungroup tabs", send(Command::Ungroup(group))));
        let label = if members.len() == 1 {
            "Close 1 tab".to_owned()
        } else {
            format!("Close {} tabs", members.len())
        };
        items.push(Item::new(Icon::Close, label, "", Msg::CloseMany(members)));
        Some(Menu {
            label: "Group menu",
            items,
            anchor: self.menu_anchor(cx, id(group)),
            side: Side::Bottom,
            origin: Id::NONE,
        })
    }

    /// Entries of the menu of a tab.
    pub fn group_items(&self, tab: &Tab, items: &mut Vec<Item>) {
        if tab.pinned {
            return;
        }
        let new = Group {
            id: GroupId(0),
            name: String::new(),
            color: GroupColor::ALL[self.view.groups.len() % GroupColor::ALL.len()],
            collapsed: false,
        };
        let form = Msg::Form(Subject::Group(Some(tab.id), new));
        items.push(Item::new(Icon::Folder, "Add to new group…", "", form));
        let others = self.view.groups.iter().filter(|g| tab.group != Some(g.id));
        for group in others.take(OFFERED) {
            let command = Command::SetGroup(tab.id, Some(group.id));
            items.push(Item::plain(
                format!("Add to “{}”", title(group)),
                Msg::Do(command),
            ));
        }
        if tab.group.is_some() {
            let command = Command::SetGroup(tab.id, None);
            items.push(Item::plain("Remove from group", Msg::Do(command)));
        }
    }

    /// The colours to choose from in the form of a group.
    pub fn swatches(&self, ui: &mut View, now: GroupColor) {
        let c = self.c;
        ui.row()
            .arrows(X)
            .align(Align::Center)
            .gap(4.0)
            .a11y(|a| {
                a.role = Role::RadioGroup;
                a.label = Some("Colour".into());
                a.count = Some(GroupColor::ALL.len());
            })
            .children(|ui| {
                ui.text("Colour", BODY, c.soft).w(80.0).done();
                for (i, choice) in GroupColor::ALL.into_iter().enumerate() {
                    let id = Id::new("swatch").with(i as u64);
                    let on = choice == now;
                    let edge = if on {
                        c.text
                    } else if ui.hot(id) {
                        c.outline
                    } else {
                        Color::CLEAR
                    };
                    ui.stack()
                        .id(id)
                        .size(28.0, 28.0)
                        .radius(14.0)
                        .border(1.5, edge)
                        .on_click(Msg::GroupColor(choice))
                        .hint(color_name(choice))
                        .stop(on)
                        .ring(1.0)
                        .a11y(|a| {
                            a.role = Role::RadioButton;
                            a.label = Some(color_name(choice).into());
                            a.toggled = Some(on);
                            a.index = Some(i);
                        })
                        .children(|ui| {
                            ui.row()
                                .size(18.0, 18.0)
                                .radius(9.0)
                                .fill(color(&c, choice))
                                .done();
                        });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(first: usize, count: usize, collapsed: bool) -> Head {
        Head {
            group: Group {
                id: GroupId(first as u64),
                name: String::new(),
                color: GroupColor::Blue,
                collapsed,
            },
            first,
            count,
            length: 30.0,
            at: 0.0,
        }
    }

    #[test]
    fn names_take_room_and_collapsed_tabs_take_none() {
        let mut heads = [head(1, 2, true), head(4, 1, false)];
        // One pinned tab, two hidden ones, a free one and a group of one.
        let list = cells(&mut heads, 1, 5, 100.0, 2.0);
        let starts: Vec<f32> = list.iter().map(|c| c.start).collect();
        assert_eq!(starts, [0.0, 0.0, 32.0, 166.0, 268.0]);
        assert_eq!(heads[1].at, 134.0);
        assert!(list[0].hidden && list[0].first && !list[0].last);
        assert!(list[1].hidden && list[1].last && !list[2].hidden);
        assert!(cells(&mut [], 1, 5, 100.0, 2.0).is_empty());
    }
}
