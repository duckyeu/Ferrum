//! What surrounds the tabs of the sidebar: the button above them, and below them the
//! number of tabs, their memory and the way to Ferrum's own pages.
use crate::app::{Msg, Shell};
use crate::pages::bytes;
use crate::theme::{BODY, Metrics, SMALL, TINY, radius};
use crate::widgets::{IconButton, View};
use ferrum_contract::{Command, Layout, Page, Reading};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::geom::Edges;
use ferrum_ui::layout::{Align, FILL};
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

/// Pages with a button of their own: page, icon, name and keys.
const PLACES: &[(Page, Icon, &str, &str)] = &[
    (Page::History, Icon::History, "History", "Ctrl+H"),
    (Page::Bookmarks, Icon::Bookmark, "Bookmarks", "Ctrl+Shift+O"),
    (Page::Downloads, Icon::Download, "Downloads", "Ctrl+J"),
    (Page::Performance, Icon::Gauge, "Performance", ""),
    (Page::Settings, Icon::Settings, "Settings", "Ctrl+,"),
];

const BUTTON: f32 = 32.0;

/// Buttons a rail of this height has room for. The last one always stays.
fn stacked(height: f32) -> usize {
    ((height * 0.4 / BUTTON) as usize).clamp(1, PLACES.len())
}

/// Height of the part below the tabs.
pub fn foot(m: &Metrics, rail: bool, height: f32) -> f32 {
    let buttons = if rail { stacked(height) } else { 1 };
    let tally = if rail { 8.0 } else { 30.0 };
    buttons as f32 * BUTTON + tally + m.gap
}

impl Shell {
    pub fn new_tab_row(&self, ui: &mut View, rail: bool) {
        let c = self.c;
        let id = Id::new("plus");
        let ink = if ui.hot(id) { c.soft } else { c.faint };
        let fill = ui.tint(id, Color::CLEAR, c.hover, c.press);
        let mut row = ui
            .row()
            .id(id)
            .size(FILL, self.m.row)
            .radius(radius::ROW)
            .pad(Edges::xy(10.0, 0.0))
            .gap(9.0)
            .fill(fill)
            .border(1.0, c.line)
            .on_click(Msg::Do(Command::NewTab))
            .stop(true)
            .ring(-1.0)
            .a11y(|a| {
                a.role = Role::Button;
                a.label = Some("New tab".into());
                a.shortcut = Some("Ctrl+T");
                a.automation = Some("new-tab");
            });
        if rail {
            row = row.hint("New tab  (Ctrl+T)");
        }
        row.children(|ui| {
            ui.icon(Icon::Plus, 16.0, c.accent).done();
            if !rail {
                ui.text("New tab", BODY, c.text).w(FILL).done();
                ui.text("Ctrl+T", TINY, ink).done();
            }
        });
    }

    /// Below the tabs. `more` tells that tabs continue behind it.
    pub fn foot(&self, ui: &mut View, rail: bool, more: bool) {
        let line = if more { self.c.line } else { Color::CLEAR };
        let gap = self.m.gap;
        if rail {
            let count = stacked(self.frame.side.h);
            ui.column()
                .pad(Edges::new(0.0, 8.0, 0.0, gap))
                .edge(Side::Top, line)
                .align(Align::Center)
                .children(|ui| {
                    for place in &PLACES[PLACES.len() - count..] {
                        self.place_button(ui, place);
                    }
                });
            return;
        }
        ui.column()
            .pad(Edges::new(6.0, 4.0, 6.0, gap))
            .edge(Side::Top, line)
            .children(|ui| {
                ui.row()
                    .h(26.0)
                    .pad(Edges::xy(10.0, 0.0))
                    .children(|ui| self.tally(ui));
                ui.row().h(BUTTON).gap(2.0).children(|ui| {
                    for place in PLACES {
                        self.place_button(ui, place);
                    }
                });
            });
    }

    fn place_button(&self, ui: &mut View, place: &(Page, Icon, &str, &'static str)) {
        let &(page, icon, label, keys) = place;
        let button = IconButton {
            keys,
            width: 34.0,
            height: BUTTON - 2.0,
            on: self.page() == page,
            ..IconButton::new(icon, label, "place")
        };
        let id = Id::new("place").with(Id::new(label).0);
        ui.stack()
            .size(34.0, BUTTON)
            .children(|ui| button.show(ui, &self.c, id, Msg::Do(Command::Open(page))));
    }

    /// "8 tabs · 412 MB". Without a reading there is only the number of tabs.
    fn tally(&self, ui: &mut View) {
        let c = self.c;
        let count = self.view.tabs.len();
        let tabs = format!("{count} {}", if count == 1 { "tab" } else { "tabs" });
        let (memory, how) = match &self.view.metrics.private_bytes {
            Reading::Measured(v) => (bytes(*v), "Measured"),
            Reading::Estimated(v) => (format!("about {}", bytes(*v)), "Estimated"),
            Reading::Unavailable => {
                ui.text(&tabs, SMALL, c.faint).done();
                return;
            }
        };
        ui.text(&format!("{tabs}  ·  {memory}"), SMALL, c.faint)
            .id(Id::new("tally"))
            .hint(&format!(
                "{memory}\n{how} private memory of all Ferrum processes"
            ))
            .a11y(|a| a.automation = Some("tally"))
            .done();
    }

    /// Shows only the icons of the sidebar, or their titles as well.
    pub fn sidebar_toggle(&self, ui: &mut View) {
        let settings = self.view.settings;
        let icon = if settings.layout == Layout::Left {
            Icon::TabsLeft
        } else {
            Icon::TabsRight
        };
        let label = if settings.sidebar_collapsed {
            "Expand sidebar"
        } else {
            "Collapse sidebar"
        };
        let button = IconButton {
            width: self.m.control + 4.0,
            height: self.m.control,
            ..IconButton::new(icon, label, "sidebar.toggle")
        };
        let message = self.with_settings(|s| s.sidebar_collapsed ^= true);
        button.show(ui, &self.c, Id::new("collapse"), message);
    }
}
