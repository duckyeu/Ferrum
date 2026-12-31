//! Build a native display list in DIPs. Text and every hit region use the
//! same geometry. Large tab collections only allocate their visible range.
use crate::{pages, scene::*};
use ferrum_contract::{Command, Layout, Lifecycle, Page, Security, Snapshot, Tab, TabId};

#[derive(Default)]
pub(crate) struct Interaction {
    pub hover: Option<(i32, i32)>,
    pub first_tab: usize,
    pub reveal_active: bool,
    pub keyboard: Option<usize>,
    pub page_offset: i32,
    pub filter: String,
    pub edit_focus: Option<Action>,
    pub drag: Option<TabId>,
}

pub(crate) struct LayoutContext<'a> {
    pub view: &'a Snapshot,
    pub input: &'a Interaction,
    pub colors: Palette,
    pub width: i32,
    pub height: i32,
}

impl LayoutContext<'_> {
    pub fn over(&self, r: Rect) -> bool {
        self.input.hover.is_some_and(|(x, y)| r.hit(x, y))
    }

    pub fn button(&self, s: &mut Scene, r: Rect, icon: &str, label: &str, action: Option<Action>) {
        let c = self.colors;
        let mut ink = c.faint;
        if let Some(action) = action {
            if self.over(r) {
                s.fill(r, c.hover, 6.0);
            }
            ink = c.ink;
            s.target(r, action, label);
        }
        s.centered(r, icon, ink, Font::Icon);
    }

    pub fn build(&self) -> Scene {
        let (w, h) = (self.width, self.height);
        let mut s = Scene::default();
        let c = self.colors;
        let prefs = self.view.settings;
        let Some(active) = self.view.selected() else {
            return s;
        };
        let row_height = if prefs.compact { 33 } else { 39 };
        let bar_height = if prefs.compact { 40 } else { 48 };
        let vertical = prefs.layout != Layout::Horizontal;
        let side = if !vertical {
            0
        } else if prefs.sidebar_collapsed {
            52
        } else {
            i32::from(prefs.sidebar_width).clamp(160, (w - 360).max(160))
        };
        let top = if vertical { 0 } else { row_height + 3 };
        let x = if prefs.layout == Layout::Left {
            side
        } else {
            0
        };
        let page_top = top + bar_height + if self.view.status.is_some() { 30 } else { 0 };
        s.content = rect(x, page_top, w - side, h - page_top);
        s.fill(rect(0, 0, w, h), c.page, 0.0);
        if vertical {
            let origin = if prefs.layout == Layout::Left {
                0
            } else {
                w - side
            };
            self.vertical(&mut s, origin, side, row_height);
        } else {
            self.horizontal(&mut s, top);
        }
        self.toolbar(&mut s, rect(x, top, w - side, bar_height), active);
        if let Some(status) = &self.view.status {
            s.fill(rect(x, page_top - 30, w - side, 30), c.tint, 0.0);
            s.text(
                rect(x + 14, page_top - 30, w - side - 28, 30),
                status,
                c.ink,
                Font::Body,
            );
        }
        if active.page != Page::Web {
            pages::draw(self, &mut s, active);
        }
        if let Some(index) = self.input.keyboard
            && let Some(hit) = s.hits.get(index)
        {
            s.outline(hit.rect.inset(1, 1), c.accent, 5.0);
        }
        s
    }

    fn toolbar(&self, s: &mut Scene, r: Rect, tab: &Tab) {
        let c = self.colors;
        let size = r.h - 12;
        let y = r.y + 6;
        let btn = |x| rect(x, y, size, size);
        let x = r.x + 8;
        let right = r.x + r.w - 8;
        s.fill(r, c.bar, 0.0);
        s.fill(rect(r.x, r.y + r.h - 1, r.w, 1), c.line, 0.0);
        self.button(
            s,
            btn(x),
            "\u{e72b}",
            "Back",
            tab.can_go_back.then_some(Action::Send(Command::Back)),
        );
        self.button(
            s,
            btn(x + size),
            "\u{e72a}",
            "Forward",
            tab.can_go_forward.then_some(Action::Send(Command::Forward)),
        );
        let (icon, label, action) = if tab.loading {
            ("\u{e711}", "Stop", Command::Stop)
        } else {
            ("\u{e72c}", "Reload", Command::Reload)
        };
        self.button(
            s,
            btn(x + size * 2),
            icon,
            label,
            (matches!(tab.page, Page::Web | Page::Error) && !tab.url.is_empty())
                .then_some(Action::Send(action)),
        );
        let menu = right - size;
        self.button(s, btn(menu), "\u{e712}", "Ferrum menu", Some(Action::Menu));
        let mut end = menu - 6;
        if r.w >= 570 {
            end -= size;
            self.button(
                s,
                btn(end),
                "\u{e916}",
                "Performance",
                Some(Action::Send(Command::Open(Page::Performance))),
            );
            end -= 5;
        }
        let start = x + size * 3 + 7;
        let field = rect(start, y, end - start, size);
        s.fill(field, c.field, 8.0);
        s.outline(
            field,
            if self.input.edit_focus == Some(Action::Address) {
                c.accent
            } else {
                c.line
            },
            8.0,
        );
        let (status, ink) = match tab.security {
            Security::Failed => ("\u{e7ba}", c.danger),
            Security::Http => ("\u{e946}", c.muted),
            Security::Https => ("\u{e72e}", c.muted),
            Security::Internal => ("\u{e721}", c.muted),
        };
        s.centered(rect(start + 2, y, 32, size), status, ink, Font::Icon);
        s.target(field, Action::Address, "Address and search");
        let mut edit_end = end - 10;
        if tab.page == Page::Web && field.w > 140 {
            let star = rect(end - size + 1, y + 2, size - 4, size - 4);
            let mark = if tab.bookmarked {
                "\u{e735}"
            } else {
                "\u{e734}"
            };
            self.button(
                s,
                star,
                mark,
                if tab.bookmarked {
                    "Remove bookmark"
                } else {
                    "Bookmark this page"
                },
                (!tab.loading).then_some(Action::Send(Command::ToggleBookmark)),
            );
            edit_end = star.x - 3;
            if tab.zoom_percent != 100 && field.w > 280 {
                let zoom = rect(edit_end - 51, y + 4, 50, size - 8);
                s.fill(zoom, c.hover, 5.0);
                s.centered(zoom, format!("{}%", tab.zoom_percent), c.ink, Font::Small);
                s.target(zoom, Action::Send(Command::ZoomReset), "Reset zoom");
                edit_end = zoom.x - 5;
            }
        }
        s.address = rect(
            start + 35,
            y + (size - 20) / 2,
            (edit_end - start - 35).max(30),
            20,
        );
        if tab.loading && tab.progress > 0.0 {
            s.fill(
                rect(r.x, r.y + r.h - 2, (r.w as f32 * tab.progress) as i32, 2),
                c.accent,
                0.0,
            );
        }
    }

    fn visible(&self, count: usize) -> (usize, usize) {
        let len = self.view.tabs.len();
        let count = count.max(1);
        let mut first = self.input.first_tab.min(len.saturating_sub(count));
        if self.input.reveal_active
            && let Some(i) = self.view.tabs.iter().position(|t| t.id == self.view.active)
        {
            if i < first {
                first = i;
            }
            if i >= first + count {
                first = i + 1 - count;
            }
        }
        (first, (first + count).min(len))
    }

    fn horizontal(&self, s: &mut Scene, height: i32) {
        let c = self.colors;
        let w = self.width;
        let small = height - 9;
        let count = self.view.tabs.len();
        s.strip = rect(0, 0, w, height);
        s.fill(s.strip, c.panel, 0.0);
        self.button(
            s,
            rect(6, 5, small, small),
            "\u{e90c}",
            "Use vertical tabs",
            Some(Action::Send(Command::ToggleLayout)),
        );
        let mut x = small + 13;
        let space = (w - x - small - 13).max(1);
        let pinned = self.view.tabs.partition_point(|t| t.pinned) as i32;
        let normal = count as i32 - pinned;
        let overflow = normal * 120 + pinned * 46 > space;
        let usable = if overflow { space - 60 } else { space };
        let capacity = if overflow {
            (usable / 120).max(1) as usize
        } else {
            count
        };
        let (first, end) = self.visible(capacity);
        s.start = first;
        s.end = end;
        if overflow {
            self.button(
                s,
                rect(x, 5, 27, small),
                "\u{e96f}",
                "Scroll tabs left",
                (first > 0).then_some(Action::ScrollTabs(-1)),
            );
            x += 30;
        }
        let shown_pins = self.view.tabs[first..end]
            .iter()
            .take_while(|t| t.pinned)
            .count() as i32;
        let width = ((usable - shown_pins * 46)
            / (i32::try_from(end - first).unwrap_or(1) - shown_pins).max(1))
        .clamp(88, 230);
        for tab in &self.view.tabs[first..end] {
            let tab_width = if tab.pinned { 46 } else { width };
            self.tab(s, rect(x, 4, tab_width - 3, height - 6), tab, tab.pinned);
            x += tab_width;
        }
        if overflow {
            x = w - small - 40;
            self.button(
                s,
                rect(x, 5, 27, small),
                "\u{e970}",
                "Scroll tabs right",
                (end < count).then_some(Action::ScrollTabs(1)),
            );
            x += 30;
        }
        self.button(
            s,
            rect(x + 2, 5, small, small),
            "\u{e710}",
            "New tab",
            Some(Action::Send(Command::NewTab)),
        );
    }

    fn vertical(&self, s: &mut Scene, x: i32, width: i32, row: i32) {
        let c = self.colors;
        let height = self.height;
        let prefs = self.view.settings;
        let collapsed = prefs.sidebar_collapsed;
        let right = prefs.layout == Layout::Right;
        let edge = if right { x } else { x + width - 1 };
        s.strip = rect(x, 0, width, height);
        s.fill(s.strip, c.panel, 0.0);
        s.fill(rect(edge, 0, 1, height), c.line, 0.0);
        self.button(
            s,
            rect(x + 8, 7, 36, 32),
            if right { "\u{e90d}" } else { "\u{e90c}" },
            if collapsed {
                "Expand sidebar"
            } else {
                "Collapse sidebar"
            },
            Some(Action::Send(Command::SetSettings(
                ferrum_contract::Settings {
                    sidebar_collapsed: !collapsed,
                    ..prefs
                },
            ))),
        );
        if !collapsed {
            let title = if self.view.private {
                "Private".to_owned()
            } else {
                format!("Tabs  ·  {}", self.view.tabs.len())
            };
            s.text(rect(x + 48, 7, width - 92, 32), title, c.muted, Font::Label);
            self.button(
                s,
                rect(x + width - 42, 7, 32, 32),
                "\u{e90e}",
                "Use horizontal tabs",
                Some(Action::Send(Command::ToggleLayout)),
            );
        }
        let (first, end) = self.visible(((height - 110) / row).max(1) as usize);
        s.start = first;
        s.end = end;
        let mut y = 49;
        for tab in &self.view.tabs[first..end] {
            self.tab(s, rect(x + 7, y, width - 14, row - 3), tab, collapsed);
            y += row;
        }
        let add = rect(x + 7, y + 3, width - 14, row - 3);
        if self.over(add) {
            s.fill(add, c.hover, 6.0);
        }
        s.centered(
            rect(x + 8, y + 3, 36, row - 3),
            "\u{e710}",
            c.ink,
            Font::Icon,
        );
        if !collapsed {
            s.text(
                rect(x + 44, y + 3, width - 54, row - 3),
                "New tab",
                c.ink,
                Font::Body,
            );
        }
        s.target(add, Action::Send(Command::NewTab), "New tab");
        if end - first < self.view.tabs.len() {
            let y = height - 23;
            let half = (width - 4) / 2;
            self.button(
                s,
                rect(x + 2, y, half, 22),
                "\u{e96d}",
                "Scroll up",
                (first > 0).then_some(Action::ScrollTabs(-1)),
            );
            self.button(
                s,
                rect(x + 2 + half, y, half, 22),
                "\u{e96e}",
                "Scroll down",
                (end < self.view.tabs.len()).then_some(Action::ScrollTabs(1)),
            );
        }
        if !collapsed {
            s.target(
                rect(edge - 2, 0, 5, height),
                Action::Resize,
                "Resize tab sidebar",
            );
        }
    }

    fn tab(&self, s: &mut Scene, r: Rect, tab: &Tab, icon_only: bool) {
        let c = self.colors;
        let selected = tab.id == self.view.active;
        let hover = self.over(r);
        if selected || hover {
            s.fill(r, if selected { c.bar } else { c.hover }, 7.0);
        }
        if selected {
            if self.view.settings.layout == Layout::Horizontal {
                s.fill(rect(r.x + 9, r.y + r.h - 2, r.w - 18, 2), c.accent, 1.0);
            } else {
                s.fill(rect(r.x + 1, r.y + 8, 3, r.h - 16), c.accent, 1.5);
            }
        }
        let color = if selected { c.ink } else { c.muted };
        let left = if icon_only {
            r
        } else {
            rect(r.x + 2, r.y, 34, r.h)
        };
        let sleep = matches!(tab.lifecycle, Lifecycle::Discarded | Lifecycle::Frozen);
        let symbol = if sleep {
            "\u{e8be}"
        } else if tab.muted {
            "\u{e74f}"
        } else if tab.pinned {
            "\u{e840}"
        } else {
            match tab.page {
                Page::NewTab => "\u{e80f}",
                Page::Bookmarks => "\u{e734}",
                Page::History => "\u{e81c}",
                Page::Performance => "\u{e916}",
                Page::Settings => "\u{e713}",
                Page::Error => "\u{e7ba}",
                Page::Web => "",
            }
        };
        if symbol.is_empty() {
            let letter = tab
                .title
                .chars()
                .find(|c| c.is_alphanumeric())
                .unwrap_or('·');
            let badge = rect(
                left.x + (left.w - 19) / 2,
                left.y + (left.h - 19) / 2,
                19,
                19,
            );
            s.fill(badge, if selected { c.tint } else { c.field }, 5.0);
            s.centered(
                badge,
                letter.to_uppercase().collect::<String>(),
                if selected { c.accent } else { color },
                Font::Label,
            );
        } else {
            s.centered(
                left,
                symbol,
                if sleep { c.accent } else { color },
                Font::Icon,
            );
        }
        let title = if sleep {
            format!("{} · {:?}", tab.title, tab.lifecycle)
        } else {
            tab.title.clone()
        };
        s.target(r, Action::Tab(tab.id), title);
        if !icon_only {
            let close = rect(r.x + r.w - 27, r.y + (r.h - 22) / 2, 22, 22);
            let show_close = selected || hover || self.view.settings.layout == Layout::Horizontal;
            s.text(
                rect(r.x + 35, r.y, r.w - if show_close { 64 } else { 44 }, r.h),
                &tab.title,
                color,
                if selected { Font::Strong } else { Font::Body },
            );
            if show_close {
                if self.over(close) {
                    s.fill(close, c.hover, 4.0);
                }
                s.centered(close, "\u{e8bb}", color, Font::MiniIcon);
                s.target(close, Action::Send(Command::CloseTab(tab.id)), "Close tab");
            }
        }
        if self.input.drag.is_some_and(|id| id != tab.id) && hover {
            s.outline(r, c.accent, 6.0);
        }
    }
}
