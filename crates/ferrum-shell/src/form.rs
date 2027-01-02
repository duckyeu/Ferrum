//! A small window with text fields and one action, for everything the user names or
//! types in: bookmarks, search engines, shortcuts and tab groups.
use crate::app::{Msg, Shell};
use crate::theme::{BODY, HEADING, SMALL, radius};
use crate::widgets::{View, button, field_style, switch};
use ferrum_contract::{
    Bookmark, BrowserProfile, ClearData, Command, Group, GroupColor, Link, Login, Page,
    PasswordAction, TabId,
};
use ferrum_core::bangs;
use ferrum_core::navigation::{Intent, clean_title, understand};
use ferrum_core::privacy::dns_server;
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::editor::Editor;
use ferrum_ui::element::{Cursor, Place};
use ferrum_ui::geom::{Edges, point, rect};
use ferrum_ui::layout::{Align, FILL, Justify, Y};
use ferrum_ui::runtime::{Cx, Key, vk};
use ferrum_ui::scene::Side;
use std::borrow::Cow;
use std::sync::Arc;

pub const FORM: Id = Id::new("form");
const FILE: Id = FORM.with(3);
const PASSWORDS: Id = FORM.with(5);
const GENERATE: Id = FORM.with(6);
/// Where the field for a password is in its form.
const PASSWORD: usize = 2;

/// Edits the selected bookmark, as it renames files elsewhere in Windows.
pub const F2: u32 = 0x71;

fn field(index: usize) -> Id {
    FORM.with(index as u64 + 10)
}

fn choice(index: usize) -> Id {
    FORM.with(index as u64 + 50)
}

fn source(index: usize) -> Id {
    FORM.with(index as u64 + 100)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Subject {
    /// The other browsers on this computer and the selected one.
    Import(Arc<[BrowserProfile]>, usize),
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
    /// An account whose password is saved, or a new one.
    Login(Option<Login>),
    /// Asks before a file with passwords is chosen.
    ImportPasswords,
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
    problem: Option<Cow<'static, str>>,
    /// The host works on it. The number of requests that had ended before.
    sent: Option<u64>,
    /// The password is new and random.
    generated: bool,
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
            Subject::Login(login) => {
                let (site, name) = match login {
                    Some(login) => (login.site.as_str(), login.name.as_str()),
                    None => ("", ""),
                };
                add("Site", "form.address", site);
                add("User name", "form.name", name);
                add("Password", "form.password", "");
            }
            Subject::ImportPasswords => choices.push(Choice {
                label: "I will delete the file myself",
                detail: "It holds every password in clear text, and Ferrum leaves it where it is.",
                on: false,
            }),
            Subject::Import(found, _) => {
                if !found.is_empty() {
                    choices.extend(
                        [
                            ("Bookmarks", "With the folder each one is in."),
                            (
                                "History",
                                "The last visit of each page. Needs the browser closed.",
                            ),
                        ]
                        .map(|(label, detail)| Choice {
                            label,
                            detail,
                            on: false,
                        }),
                    );
                }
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
        if matches!(subject, Subject::Login(_)) {
            fields[PASSWORD].2.hide();
        }
        Self {
            subject,
            fields,
            choices,
            problem: None,
            sent: None,
            generated: false,
        }
    }

    fn title(&self) -> &'static str {
        match self.subject {
            Subject::Bookmark(_) => "Edit bookmark",
            Subject::ClearData => "Clear browsing data",
            Subject::Import(..) => "Import from another browser",
            Subject::Search(_) => "Your search engine",
            Subject::Group(None, _) => "Name and colour",
            Subject::Group(Some(_), _) => "New group",
            Subject::Shortcut(None) => "Add shortcut",
            Subject::Shortcut(Some(_)) => "Edit shortcut",
            Subject::Dns(_) => "Your DNS server",
            Subject::Login(None) => "Add account",
            Subject::Login(Some(_)) => "Edit account",
            Subject::ImportPasswords => "Import passwords",
        }
    }

    pub fn choose_source(&mut self, index: usize) {
        if let Subject::Import(found, now) = &mut self.subject
            && index < found.len()
        {
            *now = index;
            self.problem = None;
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
            Subject::Import(ref found, _) if found.is_empty() => {
                "Ferrum found no other browser on this computer. Most browsers can export \
                 their bookmarks as a file."
            }
            Subject::Import(..) => {
                "Ferrum reads only what you choose. Passwords and cookies stay where they are."
            }
            Subject::Login(_) if self.sent.is_some() => "Windows asks whether it is you…",
            Subject::Login(_) if self.generated => {
                "The field has a new random password. Save it before you use it at the site."
            }
            Subject::Login(Some(_)) => "An empty password field keeps the saved password.",
            Subject::ImportPasswords => {
                "Export your passwords in the other browser first: Brave, Chrome, Edge and \
                 Firefox offer it in their password settings, as a CSV file. Ferrum never \
                 reads the passwords of another browser by itself. Accounts that are already \
                 here stay as they are."
            }
            _ => "",
        }
    }

    fn action(&self) -> &'static str {
        match self.subject {
            Subject::ClearData => "Clear",
            Subject::Import(..) => "Import",
            Subject::ImportPasswords => "Choose file…",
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
            Subject::Import(found, index) => {
                let Some(browser) = found.get(*index) else {
                    return Err("There is nothing to import from.");
                };
                let (bookmarks, history) = (self.choices[0].on, self.choices[1].on);
                if !bookmarks && !history {
                    return Err("Choose what to import.");
                }
                if (bookmarks && !browser.bookmarks) || (history && !browser.history) {
                    return Err("This browser does not have everything you chose.");
                }
                Ok(Command::ImportFrom {
                    browser: *index,
                    bookmarks,
                    history,
                })
            }
            Subject::Login(login) => {
                let site = address(self.text(0)).ok_or("Enter the address of a site.")?;
                if !site.starts_with("https://") {
                    return Err("Passwords are only kept for sites with https.");
                }
                let name = self.text(1);
                if clean_title(name) != name {
                    return Err(
                        "This user name is too long or has characters that are not allowed.",
                    );
                }
                let password = self.fields[PASSWORD].2.text();
                if password.is_empty() && login.is_none() {
                    return Err("Enter a password or generate one.");
                }
                if password.len() > 4096 {
                    return Err("This password is too long.");
                }
                Ok(Command::Passwords(PasswordAction::Save {
                    id: login.as_ref().map(|l| l.id),
                    site,
                    name: name.into(),
                }))
            }
            Subject::ImportPasswords if self.choices[0].on => {
                Ok(Command::Passwords(PasswordAction::Import))
            }
            Subject::ImportPasswords => Err("Confirm first that you will delete the file."),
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
        } else if matches!(&form.subject, Subject::Import(found, _) if found.is_empty()) {
            FILE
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
        if save && form.sent.is_some() {
            return;
        }
        if save {
            match form.command() {
                Ok(command) if matches!(form.subject, Subject::Login(_)) => {
                    // The host takes the password from this form, which stays until it is
                    // saved, so nothing has to be typed again.
                    form.sent = Some(self.view.passwords.finished);
                    form.problem = None;
                    self.send(command);
                    return;
                }
                Ok(command) => {
                    self.form = None;
                    self.send(command);
                }
                Err(problem) => {
                    form.problem = Some(problem.into());
                    return;
                }
            }
        }
        self.form = None;
        self.focus_content(cx);
    }

    /// The form for an account. It stays when another window gets the keyboard, because
    /// that is where Windows asks, and where the user may look something up.
    pub fn login_form(&self) -> bool {
        self.form
            .as_ref()
            .is_some_and(|f| matches!(f.subject, Subject::Login(_)))
    }

    /// The password in the open form, for the host and nobody else.
    /// Whether closing the window would lose something that was typed into a form. Nothing
    /// of it leaves this function.
    pub fn has_typed_form(&self) -> bool {
        self.form.as_ref().is_some_and(|form| {
            let before = Form::new(form.subject.clone());
            let mut pairs = form.fields.iter().zip(&before.fields);
            pairs.any(|(now, old)| now.2.text() != old.2.text())
        })
    }

    pub fn typed_password<R>(&self, take: impl FnOnce(&str) -> R) -> Option<R> {
        let form = self.form.as_ref().filter(|_| self.login_form())?;
        Some(take(form.fields[PASSWORD].2.text()))
    }

    pub fn fill_password(&mut self, text: &str) {
        if self.login_form()
            && let Some(form) = &mut self.form
            && form.sent.is_none()
        {
            form.fields[PASSWORD].2.set(text);
            form.generated = true;
            form.problem = None;
        }
    }

    /// Closes the form of an account once it is saved, or says why it is not.
    pub fn follow_login(&mut self, cx: &mut Cx<Msg>) {
        let state = &self.view.passwords;
        let Some(form) = self
            .form
            .as_mut()
            .filter(|f| matches!(f.subject, Subject::Login(_)))
        else {
            return;
        };
        if self
            .view
            .selected()
            .is_none_or(|t| t.page != Page::Passwords)
        {
            self.form = None;
            return;
        }
        if form.sent.is_none_or(|before| before == state.finished) {
            return;
        }
        form.sent = None;
        match &state.note {
            Some(note) if !note.done => form.problem = Some(note.text.to_string().into()),
            _ => {
                self.form = None;
                self.focus_content(cx);
            }
        }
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
                    if let Subject::Import(found, now) = &form.subject {
                        self.sources(ui, found, *now);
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
                    if let Some(problem) = &form.problem {
                        ui.paragraph(problem, SMALL, c.warn)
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
                            let mut nothing = false;
                            if let Subject::Import(found, _) = &form.subject {
                                nothing = found.is_empty();
                                button(ui, &c, FILE, "From a file…", nothing, Msg::ImportFile);
                                let other = Msg::OtherPasswords;
                                button(ui, &c, PASSWORDS, "Passwords…", false, other);
                                ui.spacer().done();
                            }
                            if matches!(form.subject, Subject::Login(_)) && form.sent.is_none() {
                                let new = Msg::Do(Command::Passwords(PasswordAction::Generate));
                                button(ui, &c, GENERATE, "Generate", false, new);
                                ui.spacer().done();
                            }
                            button(ui, &c, FORM.with(1), "Cancel", false, end(false));
                            if !nothing && form.sent.is_none() {
                                button(ui, &c, FORM.with(2), form.action(), true, end(true));
                            }
                        });
                });
        });
        ui.ease_layer(point(0.0, 10.0));
    }

    fn sources(&self, ui: &mut View, found: &[BrowserProfile], now: usize) {
        let c = self.c;
        // A computer with many profiles still leaves room for the buttons.
        let height = (found.len() as f32 * 34.0).min(204.0);
        ui.column()
            .id(FORM.with(4))
            .h(height)
            .scroll_y()
            .arrows(Y)
            .a11y(|a| {
                a.role = Role::RadioGroup;
                a.label = Some("Browser".into());
                a.count = Some(found.len());
            })
            .children(|ui| {
                for (i, browser) in found.iter().enumerate() {
                    let id = source(i);
                    let on = i == now;
                    let rest = if on { c.hover } else { Color::CLEAR };
                    let fill = ui.tint(id, rest, c.hover, c.press);
                    ui.row()
                        .id(id)
                        .h(34.0)
                        .radius(radius::ROW)
                        .fill(fill)
                        .pad(Edges::xy(10.0, 0.0))
                        .gap(10.0)
                        .align(Align::Center)
                        .on_click(Msg::Source(i))
                        .stop(on)
                        .ring(-1.0)
                        .a11y(|a| {
                            a.role = Role::RadioButton;
                            a.label = Some(browser.name.to_string().into());
                            a.toggled = Some(on);
                            a.index = Some(i);
                        })
                        .children(|ui| {
                            let dot = if on { c.accent } else { Color::CLEAR };
                            let edge = if on { c.accent } else { c.outline };
                            ui.stack()
                                .size(14.0, 14.0)
                                .radius(7.0)
                                .border(1.5, edge)
                                .children(|ui| {
                                    ui.row().size(6.0, 6.0).radius(3.0).fill(dot).done();
                                });
                            ui.text(&browser.name, BODY, c.text).w(FILL).done();
                        });
                }
            });
    }
}
