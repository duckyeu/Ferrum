//! Bookmarks: one line per page, so a lot of them fit on the screen.
use super::TOP;
use crate::app::{Msg, PAGE, SEARCH, Shell};
use crate::filter::Group;
use crate::form::Subject;
use crate::omnibox::{host, readable};
use crate::tabs::monogram;
use crate::theme::{BODY, SMALL, STRONG, radius};
use crate::widgets::{IconButton, View, button, search};
use ferrum_contract::{Bookmark, Command, Page};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::geom::Edges;
use ferrum_ui::layout::{Align, Len, Y};
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

pub const ROW: f32 = 38.0;
pub const HEAD: f32 = 34.0;

pub fn row(index: usize) -> Id {
    Id::new("link.row").with(index as u64)
}

impl Shell {
    /// The bookmark whose row has the focus.
    pub fn focused_bookmark(&mut self, focus: Id) -> Option<Bookmark> {
        if self.page() != Page::Bookmarks {
            return None;
        }
        let lines = self.shelf.lines(&self.view.bookmarks, self.query.text());
        lines.iter().enumerate().find_map(|(i, line)| match line {
            Group::Entry(b) if row(i) == focus => Some(self.view.bookmarks[*b].clone()),
            _ => None,
        })
    }

    pub fn library_page(&mut self, ui: &mut View) {
        let c = self.c;
        let list = self.view.bookmarks.clone();
        let lines = self.shelf.lines(&list, self.query.text());
        self.column(ui, 860.0, |shell, ui| {
            ui.row().h(HEAD).gap(8.0).children(|ui| {
                shell.page_title(ui, "Bookmarks", "");
                ui.spacer().done();
                if !shell.view.private {
                    let import = Msg::Do(Command::ImportBookmarks);
                    button(ui, &c, Id::new("import"), "Import…", false, import);
                }
                if !list.is_empty() {
                    let export = Msg::Do(Command::ExportBookmarks);
                    button(ui, &c, Id::new("export"), "Export…", false, export);
                }
            });
            let label = "Search bookmarks";
            ui.column()
                .pad(Edges::new(0.0, 14.0, 0.0, 14.0))
                .children(|ui| search(ui, &c, SEARCH, &shell.query, label));
            if lines.is_empty() {
                let text = if shell.query.text().trim().is_empty() {
                    "Press Ctrl+D on a page to keep it here."
                } else {
                    "Nothing matches your search."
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
                    a.label = Some(label.into());
                    a.count = Some(lines.len());
                    a.automation = Some("list");
                })
                .children(|ui| {
                    ui.row().h(rows.start as f32 * ROW).done();
                    for i in rows.clone() {
                        match lines[i] {
                            Group::Head(b) => shell.folder_row(ui, &list[b].folder),
                            Group::Entry(b) => shell.bookmark_row(ui, i, &list[b]),
                        }
                    }
                    ui.row().h((lines.len() - rows.end) as f32 * ROW).done();
                });
        });
    }

    /// Why a list is empty.
    pub fn nothing(&self, ui: &mut View, text: &str) {
        ui.text(text, BODY, self.c.soft)
            .pad(Edges::xy(0.0, 8.0))
            .a11y(|a| {
                a.role = Role::Status;
                a.live = true;
            })
            .done();
    }

    fn folder_row(&self, ui: &mut View, name: &str) {
        let c = self.c;
        ui.row()
            .h(ROW)
            .pad(Edges::new(10.0, 6.0, 6.0, 0.0))
            .edge(Side::Bottom, c.line)
            .align(Align::Center)
            .children(|ui| {
                ui.text(name, STRONG, c.text)
                    .w(Len::Grow(1.0))
                    .a11y(|a| {
                        a.role = Role::Heading;
                        a.level = Some(2);
                    })
                    .done();
            });
    }

    fn bookmark_row(&self, ui: &mut View, index: usize, link: &Bookmark) {
        let c = self.c;
        let id = row(index);
        let fill = ui.tint(id, Color::CLEAR, c.hover, c.press);
        let address = readable(&link.url).0;
        let title = if link.title.is_empty() {
            address
        } else {
            &link.title
        };
        let held = ui.held(id.with(1)) || ui.held(id.with(2));
        let shown = ui.hot(id) || ui.focused(id) || held;
        ui.row()
            .id(id)
            .h(ROW)
            .radius(radius::CONTROL)
            .pad(Edges::new(10.0, 0.0, 6.0, 0.0))
            .gap(12.0)
            .fill(fill)
            .edge(Side::Bottom, c.line)
            .align(Align::Center)
            .on_click(Msg::Do(Command::Submit(link.url.clone())))
            .stop(index <= 1)
            .ring(-1.0)
            .a11y(|a| {
                a.role = Role::ListItem;
                a.label = Some(format!("{title}, {address}").into());
                a.index = Some(index);
            })
            .children(|ui| {
                monogram(ui, &c, host(&link.url), 18.0, c.soft);
                ui.text(title, BODY, c.text).w(Len::Grow(5.0)).done();
                ui.text(address, SMALL, c.faint).w(Len::Grow(4.0)).done();
                ui.row().size(54.0, 26.0).gap(2.0).children(|ui| {
                    if !shown {
                        return;
                    }
                    let small = |icon, label, keys, automation| IconButton {
                        width: 26.0,
                        height: 26.0,
                        glyph: 14.0,
                        keys,
                        stop: false,
                        ..IconButton::new(icon, label, automation)
                    };
                    small(Icon::Edit, "Edit bookmark", "F2", "edit").show(
                        ui,
                        &c,
                        id.with(2),
                        Msg::Form(Subject::Bookmark(link.clone())),
                    );
                    small(Icon::Close, "Remove bookmark", "Delete", "remove").show(
                        ui,
                        &c,
                        id.with(1),
                        Msg::Do(Command::RemoveBookmark(link.url.clone())),
                    );
                });
            });
    }
}
