//! Visited pages, day by day. One line per page, so a lot of them fit on the screen.
use super::TOP;
use super::library::{HEAD, ROW, row};
use crate::app::{Msg, PAGE, SEARCH, Shell};
use crate::filter::{Group, day_name, time_of};
use crate::menu::Dialog;
use crate::omnibox::{host, readable};
use crate::tabs::monogram;
use crate::theme::{BODY, SMALL, STRONG, radius};
use crate::widgets::{IconButton, View, button, search};
use ferrum_contract::{Command, Page, PageVisit};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::geom::Edges;
use ferrum_ui::layout::{Align, Len, Y};
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

pub fn remove(visit: &PageVisit) -> Command {
    Command::RemoveVisit {
        url: visit.url.to_string(),
        day: visit.day(),
    }
}

impl Shell {
    /// The page whose row has the focus.
    pub fn focused_visit(&mut self, focus: Id) -> Option<Command> {
        if self.page() != Page::History {
            return None;
        }
        let lines = self.days.lines(&self.view.history, self.query.text());
        lines.iter().enumerate().find_map(|(i, line)| match line {
            Group::Entry(v) if row(i) == focus => Some(remove(&self.view.history[*v])),
            _ => None,
        })
    }

    pub fn history_page(&mut self, ui: &mut View) {
        let c = self.c;
        let history = self.view.history.clone();
        let lines = self.days.lines(&history, self.query.text());
        self.column(ui, 860.0, |shell, ui| {
            ui.row().h(HEAD).children(|ui| {
                shell.page_title(ui, "History", "");
                ui.spacer().done();
                if !history.is_empty() {
                    button(
                        ui,
                        &c,
                        Id::new("history.clear"),
                        "Clear history…",
                        false,
                        Msg::Ask(Dialog::ClearHistory),
                    );
                }
            });
            ui.column()
                .pad(Edges::new(0.0, 14.0, 0.0, 14.0))
                .children(|ui| search(ui, &c, SEARCH, &shell.query, "Search history"));
            if lines.is_empty() {
                let text = if !shell.query.text().trim().is_empty() {
                    "Nothing matches your search."
                } else if shell.view.private {
                    "This window keeps no history."
                } else {
                    "Pages you visit appear here."
                };
                shell.nothing(ui, text);
                return;
            }
            let before = TOP + HEAD + 14.0 + 34.0 + 14.0;
            let rows = ui.visible_rows(PAGE, before, ROW, lines.len());
            ui.column()
                .arrows(Y)
                .a11y(|a| {
                    a.role = Role::List;
                    a.label = Some("Search history".into());
                    a.count = Some(lines.len());
                    a.automation = Some("list");
                })
                .children(|ui| {
                    ui.row().h(rows.start as f32 * ROW).done();
                    for i in rows.clone() {
                        match lines[i] {
                            Group::Head(v) => shell.day_row(ui, i, history[v].day()),
                            Group::Entry(v) => shell.visit_row(ui, i, &history[v]),
                        }
                    }
                    ui.row().h((lines.len() - rows.end) as f32 * ROW).done();
                });
        });
    }

    fn day_row(&self, ui: &mut View, index: usize, day: i64) {
        let c = self.c;
        let name = day_name(day, self.view.today);
        ui.row()
            .h(ROW)
            .pad(Edges::new(10.0, 6.0, 6.0, 0.0))
            .edge(Side::Bottom, c.line)
            .align(Align::Center)
            .children(|ui| {
                ui.text(&name, STRONG, c.text)
                    .w(Len::Grow(1.0))
                    .a11y(|a| {
                        a.role = Role::Heading;
                        a.level = Some(2);
                    })
                    .done();
                let button = IconButton {
                    width: 26.0,
                    height: 26.0,
                    glyph: 14.0,
                    ..IconButton::new(Icon::Trash, "", "remove-day")
                };
                let label = format!("Remove this day: {name}");
                IconButton {
                    label: &label,
                    ..button
                }
                .show(ui, &c, row(index).with(1), Msg::Ask(Dialog::RemoveDay(day)));
            });
    }

    fn visit_row(&self, ui: &mut View, index: usize, visit: &PageVisit) {
        let c = self.c;
        let id = row(index);
        let fill = ui.tint(id, Color::CLEAR, c.hover, c.press);
        let address = readable(&visit.url).0;
        let title = if visit.title.is_empty() {
            address
        } else {
            &visit.title
        };
        let time = time_of(visit);
        let shown = ui.hot(id) || ui.focused(id) || ui.held(id.with(1));
        ui.row()
            .id(id)
            .h(ROW)
            .radius(radius::CONTROL)
            .pad(Edges::new(10.0, 0.0, 6.0, 0.0))
            .gap(12.0)
            .fill(fill)
            .edge(Side::Bottom, c.line)
            .align(Align::Center)
            .on_click(Msg::Do(Command::Submit(visit.url.to_string())))
            .stop(index <= 1)
            .ring(-1.0)
            .a11y(|a| {
                a.role = Role::ListItem;
                a.label = Some(format!("{title}, {address}").into());
                a.index = Some(index);
                a.description = (!time.is_empty()).then(|| time.as_str().into());
            })
            .children(|ui| {
                ui.text(&time, SMALL, c.faint).w(36.0).done();
                monogram(ui, &c, host(&visit.url), 18.0, c.soft);
                ui.text(title, BODY, c.text).w(Len::Grow(5.0)).done();
                ui.text(address, SMALL, c.faint).w(Len::Grow(4.0)).done();
                ui.row().size(26.0, 26.0).children(|ui| {
                    if shown {
                        let button = IconButton {
                            width: 26.0,
                            height: 26.0,
                            glyph: 14.0,
                            keys: "Delete",
                            stop: false,
                            ..IconButton::new(Icon::Close, "Remove from history", "remove")
                        };
                        button.show(ui, &c, id.with(1), Msg::Do(remove(visit)));
                    }
                });
            });
    }
}
