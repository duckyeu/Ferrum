//! Finds a tab among many: open ones, and those that were closed in this window.
use crate::app::{Msg, Shell};
use crate::filter;
use crate::omnibox::{host, readable};
use crate::tabs::monogram;
use crate::theme::{BODY, SMALL, radius};
use crate::widgets::{View, chip, field_style};
use ferrum_contract::{Command, Page, Snapshot, TabId};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::editor::Editor;
use ferrum_ui::element::Place;
use ferrum_ui::geom::{Edges, point, rect};
use ferrum_ui::layout::FILL;
use ferrum_ui::runtime::{Cx, Key, vk};
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

pub const TABS: Id = Id::new("tabs.search");
pub const FIELD: Id = Id::new("tabs.search.field");
const LIST: Id = Id::new("tabs.search.list");

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    Open(TabId),
    Closed(u64),
}

#[derive(Default)]
pub struct TabSearch {
    pub editor: Editor,
    chosen: usize,
}

/// Open tabs in their order, then closed ones, newest first.
pub fn find(view: &Snapshot, query: &str) -> Vec<Found> {
    let words = filter::words(query);
    let open = view
        .tabs
        .iter()
        .filter(|t| filter::all(&words, &[&t.title, &t.url]))
        .map(|t| Found::Open(t.id));
    let closed = view
        .closed
        .iter()
        .filter(|t| filter::all(&words, &[&t.title, &t.url]))
        .map(|t| Found::Closed(t.id));
    open.chain(closed).collect()
}

impl Shell {
    pub fn open_tab_search(&mut self, cx: &mut Cx<Msg>) {
        if self.tab_search.take().is_some() {
            return self.focus_content(cx);
        }
        self.address.close();
        let chosen = self
            .view
            .tabs
            .iter()
            .position(|t| t.id == self.view.active)
            .unwrap_or(0);
        self.tab_search = Some(TabSearch {
            chosen,
            ..Default::default()
        });
        cx.focus(FIELD);
        cx.reveal(LIST.with(chosen as u64));
    }

    pub fn close_tab_search(&mut self, cx: &mut Cx<Msg>) {
        if self.tab_search.take().is_some() {
            self.focus_content(cx);
        }
    }

    pub fn tab_search_edited(&mut self, cx: &mut Cx<Msg>) {
        if let Some(search) = &mut self.tab_search {
            search.chosen = 0;
            cx.reveal(LIST.with(0));
        }
    }

    pub fn choose_tab(&mut self, found: Found, cx: &mut Cx<Msg>) {
        self.tab_search = None;
        if self.question_waits() {
            self.focus_question(cx);
        }
        self.send(match found {
            Found::Open(id) => Command::Select(id),
            Found::Closed(id) => Command::ReopenClosed(id),
        });
    }

    pub fn tab_search_key(&mut self, key: Key, cx: &mut Cx<Msg>) -> bool {
        let Some(search) = &mut self.tab_search else {
            return false;
        };
        let list = find(&self.view, search.editor.text());
        match key.code {
            vk::ESCAPE => self.close_tab_search(cx),
            vk::UP | vk::DOWN if !list.is_empty() => {
                let step = if key.code == vk::DOWN {
                    1
                } else {
                    list.len() - 1
                };
                search.chosen = (search.chosen + step) % list.len();
                cx.reveal(LIST.with(search.chosen as u64));
            }
            vk::RETURN => {
                if let Some(&found) = list.get(search.chosen) {
                    self.choose_tab(found, cx);
                }
            }
            _ => return false,
        }
        true
    }

    pub fn tab_search_layer(&mut self, ui: &mut View) {
        let Some(search) = &self.tab_search else {
            return;
        };
        let list = find(&self.view, search.editor.text());
        let (c, m) = (self.c, self.m);
        let window = ui.window();
        let width = 520.0_f32.min(window.w - 24.0);
        let place = Place::Popup {
            anchor: rect((window.w - width) / 2.0, window.h * 0.12, 0.0, 0.0),
            side: Side::Bottom,
            modal: true,
        };
        let height = (window.h * 0.6).max(200.0);
        ui.layer(TABS, place, |ui| {
            ui.column()
                .w(width)
                .radius(radius::SURFACE)
                .fill(c.raised)
                .border(1.0, c.line)
                .shadow(c.popup_shadow())
                .pad(Edges::all(6.0))
                .gap(4.0)
                .a11y(|a| {
                    a.role = Role::Dialog;
                    a.label = Some("Search tabs".into());
                })
                .children(|ui| {
                    ui.row()
                        .h(36.0)
                        .pad(Edges::xy(10.0, 0.0))
                        .gap(10.0)
                        .children(|ui| {
                            ui.icon(Icon::Search, 16.0, c.faint).done();
                            ui.field(FIELD, &search.editor, field_style(&c, BODY), "Search tabs")
                                .a11y(|a| {
                                    a.label = Some("Search tabs".into());
                                    a.automation = Some("tabs.search");
                                })
                                .done();
                        });
                    if list.is_empty() {
                        ui.text("No tab matches.", BODY, c.soft)
                            .pad(Edges::xy(10.0, 8.0))
                            .a11y(|a| {
                                a.role = Role::Status;
                                a.live = true;
                            })
                            .done();
                        return;
                    }
                    ui.column()
                        .id(LIST)
                        .max_h(height)
                        .scroll_y()
                        .a11y(|a| {
                            a.role = Role::ListBox;
                            a.label = Some("Tabs".into());
                            a.count = Some(list.len());
                        })
                        .children(|ui| {
                            for (i, &found) in list.iter().enumerate() {
                                self.found_tab(ui, i, found, i == search.chosen, m.menu + 2.0);
                            }
                        });
                });
        });
        ui.ease_layer(point(0.0, -8.0));
    }

    fn found_tab(&self, ui: &mut View, index: usize, found: Found, chosen: bool, height: f32) {
        let c = self.c;
        let id = LIST.with(index as u64);
        let open = |id| self.view.tabs.iter().find(|t| t.id == id);
        let closed = |id| self.view.closed.iter().find(|t| t.id == id);
        let (title, url, tab) = match found {
            Found::Open(id) => match open(id) {
                Some(t) => (&t.title, &t.url, Some(t)),
                None => return,
            },
            Found::Closed(id) => match closed(id) {
                Some(t) => (&t.title, &t.url, None),
                None => return,
            },
        };
        let detail = readable(url).0;
        let note = if tab.is_none() {
            "Recently closed"
        } else if tab.is_some_and(|t| t.id == self.view.active) {
            "This tab"
        } else {
            ""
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
            .h(height)
            .radius(radius::CONTROL)
            .pad(Edges::xy(10.0, 0.0))
            .gap(10.0)
            .fill(fill)
            .on_click(Msg::FoundTab(found))
            .a11y(|a| {
                a.role = Role::ListBoxOption;
                a.label = Some(format!("{title}, {detail}").into());
                a.description = (!note.is_empty()).then(|| note.into());
                a.selected = Some(chosen);
                a.index = Some(index);
            })
            .children(|ui| {
                match tab.and_then(|t| self.icons.get(&t.id)) {
                    Some((_, image)) => ui.image(image, 16.0).done(),
                    None if tab.is_none() => ui.icon(Icon::Reopen, 16.0, c.soft).done(),
                    None if tab.is_some_and(|t| t.page != Page::Web) => {
                        ui.icon(Icon::Mark, 16.0, c.soft).done();
                    }
                    None => monogram(ui, &c, host(url), 16.0, c.soft),
                }
                ui.text(title, BODY, c.text).max_w(280.0).done();
                ui.text(detail, SMALL, c.faint).w(FILL).done();
                if !note.is_empty() {
                    chip(ui, &c, note, c.soft);
                }
            });
    }
}
