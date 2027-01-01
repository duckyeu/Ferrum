//! A small window with text fields and one action, for everything the user names or
//! types in: bookmarks, search engines, shortcuts and tab groups.
use crate::app::{Msg, Shell};
use crate::theme::{BODY, HEADING, SMALL, radius};
use crate::widgets::{View, button, field_style, switch};
use ferrum_contract::{Bookmark, ClearData, Command, Group, GroupColor, Link, TabId};
use ferrum_core::bangs;
use ferrum_core::navigation::{Intent, understand};
use ferrum_core::privacy::dns_server;
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::editor::Editor;
use ferrum_ui::element::{Cursor, Place};
use ferrum_ui::geom::{Edges, point, rect};
use ferrum_ui::layout::{FILL, Justify};
use ferrum_ui::runtime::{Cx, Key, vk};
use ferrum_ui::scene::Side;

pub const FORM: Id = Id::new("form");

/// Edits the selected bookmark, as it renames files elsewhere in Windows.
pub const F2: u32 = 0x71;

fn field(index: usize) -> Id {
    FORM.with(index as u64 + 10)
}

fn choice(index: usize) -> Id {
    FORM.with(index as u64 + 50)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Subject {
    /// The bookmark as it is now.
    Bookmark(Bookmark),
    ClearData,
    /// The present address of the user's own DNS server.
    Dns(String),
    /// The present address of the user's own search engine.
    Search(String),
    /// A shortcut on the new tab page that is changed, or a new one.
    Shortcut(Option<Link>),
    /// A group, or a new one that starts with a tab.
    Group(Option<TabId>, Group),
}

pub struct Choice {
    label: &'static str,
    detail: &'static str,
    on: bool,
}

pub struct Form {
    subject: Subject,
    fields: Vec<(&'static str, &'static str, Editor)>,
    choices: Vec<Choice>,
    problem: Option<&'static str>,
}

/// A complete web address from what people type.
fn address(text: &str) -> Option<String> {
    match understand(text)? {
        Intent::Address(url) => Some(url.into_string()),
        _ => None,
    }
}

impl Form {
    fn new(subject: Subject) -> Self {
        let mut fields = Vec::new();
        let mut choices = Vec::new();
        let mut add = |label, automation, text: &str| {
            let mut editor = Editor::default();
            editor.set(text);
            fields.push((label, automation, editor));
        };
        match &subject {
            Subject::Bookmark(b) => {
                add("Name", "form.name", &b.title);
                add("Address", "form.address", &b.url);
                add("Folder", "form.folder", &b.folder);
            }
            Subject::Dns(server) => add("Address", "form.address", server),
            Subject::Group(_, group) => add("Name", "form.name", &group.name),
            Subject::Search(template) => add("Address", "form.address", template),
            Subject::Shortcut(link) => {
                let link = link.clone().unwrap_or_default();
                add("Name", "form.name", &link.title);
                add("Address", "form.address", &link.url);
            }
            Subject::ClearData => {
                choices.extend(
                    [
                        ("History", "Visited pages and recently closed tabs."),
                        (
                            "Cookies and site data",
                            "Signs you out of most sites. Open pages can store new data.",
                        ),
                        ("Cached files", "Pages load more slowly the next time."),
                    ]
                    .map(|(label, detail)| Choice {
                        label,
                        detail,
                        on: true,
                    }),
                );
            }
        }
        Self {
            subject,
            fields,
            choices,
            problem: None,
        }
    }

    fn title(&self) -> &'static str {
        match self.subject {
            Subject::Bookmark(_) => "Edit bookmark",
            Subject::ClearData => "Clear browsing data",
            Subject::Search(_) => "Your search engine",
            Subject::Group(None, _) => "Name and colour",
            Subject::Group(Some(_), _) => "New group",
            Subject::Shortcut(None) => "Add shortcut",
            Subject::Shortcut(Some(_)) => "Edit shortcut",
            Subject::Dns(_) => "Your DNS server",
        }
    }

    pub fn paint(&mut self, color: GroupColor) {
        if let Subject::Group(_, group) = &mut self.subject {
            group.color = color;
        }
    }

    fn note(&self) -> &'static str {
        match self.subject {
            Subject::Search(_) => {
                "Open the search page of a site, search for a word and copy the address. \
                 Put %s in the place of the word."
            }
            _ => "",
        }
    }

    fn action(&self) -> &'static str {
        match self.subject {
            Subject::ClearData => "Clear",
            _ => "Save",
        }
    }

    fn text(&self, index: usize) -> &str {
        self.fields[index].2.text().trim()
    }

    fn command(&self) -> Result<Command, &'static str> {
        match &self.subject {
            Subject::Bookmark(old) => Ok(Command::EditBookmark {
                url: old.url.clone(),
                to: Bookmark {
                    title: self.text(0).into(),
                    url: address(self.text(1)).ok_or("Enter a web address.")?,
                    folder: self.text(2).into(),
                },
            }),
            Subject::Dns(_) => dns_server(self.text(0))
                .map(Command::SetDns)
                .ok_or("Enter an address that starts with https."),
            Subject::Group(Some(tab), group) => Ok(Command::NewGroup {
                tab: *tab,
                name: self.text(0).into(),
                color: group.color,
            }),
            Subject::Group(None, group) => Ok(Command::EditGroup(Group {
                name: self.text(0).into(),
                ..group.clone()
            })),
            Subject::Search(_) => bangs::custom(self.text(0))
                .map(Command::SetSearch)
                .ok_or("Enter a web address with %s behind the name of the server."),
            Subject::Shortcut(old) => {
                let url = address(self.text(1)).ok_or("Enter a web address.")?;
                Ok(Command::PinSite {
                    old: old.as_ref().map(|l| l.url.clone()),
                    site: Link {
                        title: self.text(0).into(),
                        url,
                    },
                })
            }
            Subject::ClearData => {
                let on = |i: usize| self.choices[i].on;
                let what = ClearData {
                    history: on(0),
                    cookies: on(1),
                    cache: on(2),
                };
                what.any()
                    .then_some(Command::Clear(what))
                    .ok_or("Choose what to clear.")
            }
        }
    }
}

impl Shell {
    pub fn open_form(&mut self, subject: Subject, cx: &mut Cx<Msg>) {
        let mut form = Form::new(subject);
        let first = if let Some((_, _, editor)) = form.fields.first_mut() {
            editor.select_all();
            field(0)
        } else {
            // Nothing happens by accident: the first key press only changes a choice.
            choice(0)
        };
        self.form = Some(form);
        self.address.close();
        cx.focus(first);
    }

    pub fn check(&mut self, index: usize) {
        if let Some(form) = &mut self.form
            && let Some(choice) = form.choices.get_mut(index)
        {
            choice.on ^= true;
            form.problem = None;
        }
    }

    /// Carries out the form, or closes it without a change.
    pub fn end_form(&mut self, save: bool, cx: &mut Cx<Msg>) {
        let Some(form) = &mut self.form else { return };
        if save {
            match form.command() {
                Ok(command) => {
                    self.form = None;
                    self.send(command);
                }
                Err(problem) => {
                    form.problem = Some(problem);
                    return;
                }
            }
        }
        self.form = None;
        self.focus_content(cx);
    }

    pub fn form_editor(&mut self, id: Id) -> Option<&mut Editor> {
        let fields = &mut self.form.as_mut()?.fields;
        let index = (0..fields.len()).find(|&i| field(i) == id)?;
        Some(&mut fields[index].2)
    }

    pub fn form_key(&mut self, key: Key, cx: &mut Cx<Msg>) -> bool {
        let focus = cx.focused();
        let editing = self.form_editor(focus).is_some();
        match key.code {
            vk::ESCAPE => self.end_form(false, cx),
            vk::RETURN if editing => self.end_form(true, cx),
            _ => return false,
        }
        true
    }

    pub fn form_layer(&mut self, ui: &mut View) {
        let Some(form) = &self.form else { return };
        let c = self.c;
        let window = ui.window();
        let width = 440.0_f32.min(window.w - 24.0);
        let place = Place::Popup {
            anchor: rect((window.w - width) / 2.0, window.h * 0.18, 0.0, 0.0),
            side: Side::Bottom,
            modal: true,
        };
        ui.layer(FORM, place, |ui| {
            ui.column()
                .w(width)
                .radius(radius::SURFACE)
                .fill(c.raised)
                .border(1.0, c.line)
                .shadow(c.popup_shadow())
                .pad(Edges::all(20.0))
                .gap(10.0)
                .a11y(|a| {
                    a.role = Role::Dialog;
                    a.label = Some(form.title().into());
                })
                .children(|ui| {
                    ui.text(form.title(), HEADING, c.text).done();
                    if !form.note().is_empty() {
                        ui.paragraph(form.note(), BODY, c.soft).done();
                    }
                    for (i, (label, automation, editor)) in form.fields.iter().enumerate() {
                        let id = field(i);
                        let focused = ui.focused(id) && ui.active();
                        ui.row().gap(12.0).children(|ui| {
                            ui.text(label, BODY, c.soft).w(72.0).done();
                            ui.row()
                                .id(id.with(1))
                                .h(32.0)
                                .w(FILL)
                                .radius(radius::CONTROL)
                                .fill(c.field)
                                .border(
                                    if focused { 1.5 } else { 1.0 },
                                    if focused { c.accent } else { c.line },
                                )
                                .pad(Edges::xy(10.0, 0.0))
                                .cursor(Cursor::Text)
                                .children(|ui| {
                                    ui.field(id, editor, field_style(&c, BODY), "")
                                        .a11y(|a| {
                                            a.label = Some((*label).into());
                                            a.automation = Some(automation);
                                        })
                                        .done();
                                });
                        });
                    }
                    if let Subject::Group(_, group) = &form.subject {
                        self.swatches(ui, group.color);
                    }
                    for (i, item) in form.choices.iter().enumerate() {
                        ui.row().min_h(40.0).gap(14.0).children(|ui| {
                            ui.column().w(FILL).gap(1.0).children(|ui| {
                                ui.text(item.label, BODY, c.text).done();
                                ui.paragraph(item.detail, SMALL, c.soft).done();
                            });
                            let check = Msg::Check(i);
                            switch(ui, &c, choice(i), item.label, item.on, check);
                        });
                    }
                    if let Some(problem) = form.problem {
                        ui.text(problem, SMALL, c.warn)
                            .a11y(|a| {
                                a.role = Role::Status;
                                a.live = true;
                            })
                            .done();
                    }
                    ui.row()
                        .pad(Edges::new(0.0, 8.0, 0.0, 0.0))
                        .gap(8.0)
                        .justify(Justify::End)
                        .children(|ui| {
                            let end = Msg::EndForm;
                            button(ui, &c, FORM.with(1), "Cancel", false, end(false));
                            button(ui, &c, FORM.with(2), form.action(), true, end(true));
                        });
                });
        });
        ui.ease_layer(point(0.0, 10.0));
    }
}
