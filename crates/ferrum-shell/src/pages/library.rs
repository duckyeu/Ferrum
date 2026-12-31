//! History and bookmarks: one line per page, so a lot of them fit on the screen.
use super::TOP;
use crate::app::{Msg, PAGE, SEARCH, Shell};
use crate::menu::Dialog;
use crate::omnibox::{host, readable};
use crate::tabs::monogram;
use crate::theme::{BODY, SMALL};
use crate::widgets::{IconButton, View, button, search};
use ferrum_contract::{Command, Link, Page};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::geom::Edges;
use ferrum_ui::layout::{Align, Len, Y};
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

const ROW: f32 = 38.0;
const HEAD: f32 = 34.0;

/// Entries that contain every word of the query.
pub fn matching<'a>(links: &'a [Link], query: &str) -> Vec<&'a Link> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    links
        .iter()
        .filter(|link| {
            let text = format!("{} {}", link.title, link.url).to_lowercase();
            words.iter().all(|w| text.contains(w))
        })
        .collect()
}

pub fn row(index: usize) -> Id {
    Id::new("link.row").with(index as u64)
}

impl Shell {
    /// The bookmark whose row has the focus.
    pub fn focused_bookmark(&self, focus: Id) -> Option<String> {
        if self.page() != Page::Bookmarks {
            return None;
        }
        let found = matching(&self.view.bookmarks, self.query.text());
        let link = found
            .into_iter()
            .enumerate()
            .find(|&(i, _)| row(i) == focus)?;
        Some(link.1.url.clone())
    }

    pub fn library_page(&mut self, ui: &mut View) {
        let c = self.c;
        let history = self.page() == Page::History;
        let links = if history {
            self.view.history.clone()
        } else {
            self.view.bookmarks.clone()
        };
        let query = self.query.text().to_owned();
        self.column(ui, 860.0, |shell, ui| {
            ui.row().h(HEAD).children(|ui| {
                shell.page_title(ui, if history { "History" } else { "Bookmarks" }, "");
                ui.spacer().done();
                if history && !links.is_empty() {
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
            let label = if history {
                "Search history"
            } else {
                "Search bookmarks"
            };
            ui.column()
                .pad(Edges::new(0.0, 14.0, 0.0, 14.0))
                .children(|ui| search(ui, &c, SEARCH, &shell.query, label));
            let found = matching(&links, &query);
            if found.is_empty() {
                let text = if !query.trim().is_empty() {
                    "Nothing matches your search."
                } else if history && shell.view.private {
                    "This window keeps no history."
                } else if history {
                    "Pages you visit appear here."
                } else {
                    "Press Ctrl+D on a page to keep it here."
                };
                ui.text(text, BODY, c.soft)
                    .pad(Edges::xy(0.0, 8.0))
                    .a11y(|a| {
                        a.role = Role::Status;
                        a.live = true;
                    })
                    .done();
                return;
            }
            let before = TOP + HEAD + 14.0 + 34.0 + 14.0;
            let rows = ui.visible_rows(PAGE, before, ROW, found.len());
            ui.column()
                .arrows(Y)
                .a11y(|a| {
                    a.role = Role::List;
                    a.label = Some(label.into());
                    a.count = Some(found.len());
                    a.automation = Some("list");
                })
                .children(|ui| {
                    ui.row().h(rows.start as f32 * ROW).done();
                    for i in rows.clone() {
                        shell.link_row(ui, i, found[i], history);
                    }
                    ui.row().h((found.len() - rows.end) as f32 * ROW).done();
                });
        });
    }

    fn link_row(&self, ui: &mut View, index: usize, link: &Link, history: bool) {
        let c = self.c;
        let id = row(index);
        let fill = ui.tint(id, Color::CLEAR, c.hover, c.press);
        let address = readable(&link.url).0;
        let title = if link.title.is_empty() {
            address
        } else {
            &link.title
        };
        let shown = ui.hot(id) || ui.focused(id) || ui.held(id.with(1));
        ui.row()
            .id(id)
            .h(ROW)
            .radius(5.0)
            .pad(Edges::new(10.0, 0.0, 6.0, 0.0))
            .gap(12.0)
            .fill(fill)
            .edge(Side::Bottom, c.line)
            .align(Align::Center)
            .on_click(Msg::Do(Command::Submit(link.url.clone())))
            .stop(index == 0)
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
                ui.row().size(26.0, 26.0).children(|ui| {
                    if shown && !history {
                        let remove = IconButton {
                            width: 26.0,
                            height: 26.0,
                            glyph: 14.0,
                            keys: "Delete",
                            stop: false,
                            ..IconButton::new(Icon::Close, "Remove bookmark", "remove")
                        };
                        remove.show(
                            ui,
                            &c,
                            id.with(1),
                            Msg::Do(Command::RemoveBookmark(link.url.clone())),
                        );
                    }
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_by_all_words_in_title_or_address() {
        let links = [
            Link {
                title: "Iron oxide".into(),
                url: "https://a.test/rust".into(),
            },
            Link {
                title: "Copper".into(),
                url: "https://b.test/".into(),
            },
        ];
        assert_eq!(matching(&links, "").len(), 2);
        assert_eq!(matching(&links, "RUST iron").len(), 1);
        assert_eq!(matching(&links, "copper rust").len(), 0);
    }
}
