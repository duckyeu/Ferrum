//! Accounts with saved passwords. A password only comes here when it was asked for and
//! Windows confirmed the user. It is drawn, never read out, and goes away by itself.
use super::TOP;
use super::library::{HEAD, ROW, row};
use crate::app::{Msg, PAGE, SEARCH, Shell};
use crate::filter::Group;
use crate::form::Subject;
use crate::menu::{Dialog, Item, Menu};
use crate::omnibox::{host, readable};
use crate::tabs::monogram;
use crate::theme::{BODY, SMALL, STRONG, radius};
use crate::widgets::{IconButton, View, button, search};
use ferrum_contract::{Command, Login, Logins, Page, PasswordAction};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::geom::Edges;
use ferrum_ui::layout::{Align, FILL, Len, Y};
use ferrum_ui::runtime::Cx;
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;
use ferrum_ui::text::{Family, TextLayout, TextStyle};
use std::rc::Rc;
use std::time::Duration;

/// How long a password stays visible.
pub const VISIBLE: Duration = Duration::from_secs(20);
pub const HIDE: Id = Id::new("password.hide");
const SECRET: TextStyle = TextStyle::new(Family::Mono, 16.0, 400, 24.0);
const WIDTH: f32 = 860.0;

/// The password on the screen. Its text is wiped when this goes away.
pub struct Shown {
    serial: u64,
    site: String,
    name: String,
    text: Rc<TextLayout>,
}

pub fn act(action: PasswordAction) -> Msg {
    Msg::Do(Command::Passwords(action))
}

impl Shell {
    fn secret_width(&self) -> f32 {
        WIDTH.min((self.frame.content.w - 48.0).max(200.0)) - 32.0
    }

    /// Shows a password, if the page with its account is still in front.
    pub fn show_password(&mut self, id: u64, text: &str, cx: &mut Cx<Msg>) {
        let Some(login) = self.login(id).filter(|_| self.page() == Page::Passwords) else {
            return;
        };
        self.secrets += 1;
        let shown = Shown {
            serial: self.secrets,
            site: login.site,
            name: login.name,
            text: cx.secret(text, SECRET, self.secret_width()),
        };
        self.late = None;
        cx.send_after(VISIBLE, Msg::HidePassword(shown.serial));
        if cx.active() {
            self.reveal(shown, cx);
        } else {
            // The question of Windows is still closing, or the user went to another
            // program. Without a focus the window says when the keyboard is back.
            self.shown = None;
            self.late = Some(shown);
            cx.blur();
        }
    }

    fn reveal(&mut self, shown: Shown, cx: &mut Cx<Msg>) {
        self.shown = Some(shown);
        cx.scroll_to(PAGE, 0.0);
        cx.focus(HIDE);
    }

    /// Shows what had to wait for the keyboard, if its time is not over.
    pub fn show_late_password(&mut self, cx: &mut Cx<Msg>) -> bool {
        let Some(shown) = self.late.take() else {
            return false;
        };
        self.reveal(shown, cx);
        self.fit_password(cx);
        true
    }

    /// Nothing means that whatever is visible has to go.
    pub fn hide_password(&mut self, serial: Option<u64>, cx: &mut Cx<Msg>) {
        self.late
            .take_if(|late| serial.is_none_or(|s| s == late.serial));
        let Some(shown) = &self.shown else { return };
        if serial.is_none_or(|s| s == shown.serial) {
            self.shown = None;
            if cx.focused() == HIDE {
                cx.focus(SEARCH);
            }
        }
    }

    /// The window has another size, so the lines break at other places.
    pub fn fit_password(&mut self, cx: &Cx<Msg>) {
        let width = self.secret_width();
        for shown in self.shown.iter_mut().chain(&mut self.late) {
            shown.text = cx.secret(shown.text.text(), SECRET, width);
        }
    }

    fn login(&self, id: u64) -> Option<Login> {
        match &self.view.passwords.list {
            Logins::Open(list) => list.iter().find(|l| l.id == id).cloned(),
            _ => None,
        }
    }

    /// The account whose row has the focus, unless Windows is still asking about another.
    pub fn focused_login(&mut self, focus: Id) -> Option<Login> {
        let Logins::Open(list) = self.view.passwords.list.clone() else {
            return None;
        };
        if self.page() != Page::Passwords || self.view.passwords.waiting {
            return None;
        }
        let lines = self.accounts.lines(&list, self.query.text());
        lines.iter().enumerate().find_map(|(i, line)| match line {
            Group::Entry(l) if row(i) == focus => Some(list[*l].clone()),
            _ => None,
        })
    }

    pub fn login_menu(&self, id: u64, cx: &Cx<Msg>) -> Option<Menu> {
        let login = self.login(id)?;
        let free = !self.view.passwords.waiting;
        let items = vec![
            Item::new(
                Icon::Eye,
                "Show password",
                "",
                act(PasswordAction::Show(id)),
            )
            .enabled(free),
            Item::new(
                Icon::Copy,
                "Copy password",
                "Ctrl+C",
                act(PasswordAction::Copy(id)),
            )
            .enabled(free),
            Item::new(
                Icon::Edit,
                "Edit account…",
                "F2",
                Msg::Form(Subject::Login(Some(login))),
            )
            .enabled(free),
            Item::new(
                Icon::Trash,
                "Delete account…",
                "Delete",
                Msg::Ask(Dialog::DeleteLogin(id)),
            )
            .enabled(free),
        ];
        Some(Menu {
            label: "Account",
            items,
            anchor: self.menu_anchor(cx, cx.focused()),
            side: Side::Bottom,
            origin: Id::NONE,
        })
    }

    /// Names the account that a dialog is about.
    pub fn login_named(&self, id: u64) -> Option<String> {
        let login = self.login(id)?;
        let site = readable(&login.site).0;
        Some(if login.name.is_empty() {
            site.to_owned()
        } else {
            format!("{} at {site}", login.name)
        })
    }

    pub fn passwords_page(&mut self, ui: &mut View) {
        let c = self.c;
        let state = self.view.passwords.clone();
        let private = self.view.private;
        self.column(ui, WIDTH, |shell, ui| {
            let list = match &state.list {
                Logins::Open(list) => Some(list),
                _ => None,
            };
            ui.row().h(HEAD).gap(8.0).children(|ui| {
                shell.page_title(ui, "Passwords", "");
                ui.spacer().done();
                if list.is_some() && !state.waiting {
                    let import = Msg::Form(Subject::ImportPasswords);
                    button(ui, &c, Id::new("import"), "Import…", false, import);
                    let add = Msg::Form(Subject::Login(None));
                    button(ui, &c, Id::new("password.add"), "Add…", false, add);
                }
            });
            if private {
                ui.row().h(14.0).done();
                shell.nothing(ui, "Saved passwords are not available in a private window.");
                return;
            }
            ui.column()
                .pad(Edges::new(0.0, 14.0, 0.0, 14.0))
                .children(|ui| search(ui, &c, SEARCH, &shell.query, "Search passwords"));
            let mut before = TOP + HEAD + 14.0 + 34.0 + 14.0;
            if state.waiting {
                shell.password_note(ui, "Windows asks whether it is you…", false);
                before += NOTE;
            } else if let Some(note) = &state.note {
                shell.password_note(ui, &note.text, !note.done);
                before += NOTE;
            }
            if let Some(shown) = &shell.shown {
                before += shell.password_card(ui, shown);
            }
            let list = match &state.list {
                Logins::Open(list) => list,
                Logins::Failed(text) => {
                    shell.nothing(ui, text);
                    ui.row().pad(Edges::new(0.0, 8.0, 0.0, 0.0)).children(|ui| {
                        let again = act(PasswordAction::Open);
                        button(ui, &c, Id::new("password.again"), "Try again", false, again);
                    });
                    return;
                }
                Logins::Closed | Logins::Opening => {
                    shell.nothing(ui, "Opening…");
                    return;
                }
            };
            let lines = shell.accounts.lines(list, shell.query.text());
            if lines.is_empty() {
                let text = if shell.query.text().trim().is_empty() {
                    "No passwords are saved yet. Add one, or import a file from another browser."
                } else {
                    "Nothing matches your search."
                };
                shell.nothing(ui, text);
                return;
            }
            let rows = ui.visible_rows(PAGE, before, ROW, lines.len());
            ui.column()
                .arrows(Y)
                .a11y(|a| {
                    a.role = Role::List;
                    a.label = Some("Accounts".into());
                    a.count = Some(lines.len());
                    a.automation = Some("list");
                })
                .children(|ui| {
                    ui.row().h(rows.start as f32 * ROW).done();
                    for i in rows.clone() {
                        if let Group::Entry(l) = lines[i] {
                            shell.login_row(ui, i, &list[l], !state.waiting);
                        }
                    }
                    ui.row().h((lines.len() - rows.end) as f32 * ROW).done();
                });
        });
    }

    fn password_note(&self, ui: &mut View, text: &str, warn: bool) {
        let c = self.c;
        ui.row()
            .h(NOTE)
            .pad(Edges::new(0.0, 0.0, 0.0, 14.0))
            .align(Align::Center)
            .children(|ui| {
                ui.paragraph(text, BODY, if warn { c.warn } else { c.soft })
                    .w(FILL)
                    .a11y(|a| {
                        a.role = Role::Status;
                        a.live = true;
                        a.automation = Some("password.note");
                    })
                    .done();
            });
    }

    /// Returns the height it takes.
    fn password_card(&self, ui: &mut View, shown: &Shown) -> f32 {
        const AROUND: f32 = 14.0 + 30.0 + 8.0 + 14.0;
        const BELOW: f32 = 14.0;
        let c = self.c;
        let height = AROUND + shown.text.size.h;
        let site = readable(&shown.site).0;
        ui.column()
            .h(height)
            .w(FILL)
            .radius(radius::SURFACE)
            .border(1.0, c.accent)
            .pad(Edges::xy(16.0, 14.0))
            .gap(8.0)
            .a11y(|a| {
                a.role = Role::Group;
                a.label = Some("Password".into());
                a.automation = Some("password.card");
            })
            .children(|ui| {
                ui.row().h(30.0).gap(12.0).children(|ui| {
                    ui.text(site, STRONG, c.text).done();
                    ui.text(&shown.name, BODY, c.soft).w(FILL).done();
                    ui.text("Hides after 20 seconds", SMALL, c.soft).done();
                    let hide = Msg::HidePassword(shown.serial);
                    button(ui, &c, HIDE, "Hide", false, hide);
                });
                // Every program of the user can ask for what is read out.
                ui.secret(
                    &shown.text,
                    c.text,
                    "The password is visible on the screen. It is not read out.",
                )
                .done();
            });
        ui.row().h(BELOW).done();
        height + BELOW
    }

    fn login_row(&self, ui: &mut View, index: usize, login: &Login, free: bool) {
        let c = self.c;
        let id = row(index);
        let fill = ui.tint(id, Color::CLEAR, c.hover, c.press);
        let site = readable(&login.site).0;
        let name = if login.name.is_empty() {
            "No user name"
        } else {
            &login.name
        };
        let held = (1..=4).any(|i| ui.held(id.with(i)));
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
            .on_click(Msg::LoginMenu(login.id))
            .on_menu(Msg::LoginMenu(login.id))
            .stop(index == 0)
            .ring(-1.0)
            .a11y(|a| {
                a.role = Role::ListItem;
                a.label = Some(format!("{site}, {name}").into());
                a.index = Some(index);
            })
            .children(|ui| {
                monogram(ui, &c, host(&login.site), 18.0, c.soft);
                ui.text(site, BODY, c.text).w(Len::Grow(5.0)).done();
                ui.text(name, SMALL, c.soft).w(Len::Grow(4.0)).done();
                ui.row().size(110.0, 26.0).gap(2.0).children(|ui| {
                    if !shown {
                        return;
                    }
                    let small = |icon, label, keys, automation| IconButton {
                        width: 26.0,
                        height: 26.0,
                        glyph: 14.0,
                        keys,
                        stop: false,
                        enabled: free,
                        ..IconButton::new(icon, label, automation)
                    };
                    small(Icon::Eye, "Show password", "", "show").show(
                        ui,
                        &c,
                        id.with(1),
                        act(PasswordAction::Show(login.id)),
                    );
                    small(Icon::Copy, "Copy password", "Ctrl+C", "copy").show(
                        ui,
                        &c,
                        id.with(2),
                        act(PasswordAction::Copy(login.id)),
                    );
                    small(Icon::Edit, "Edit account", "F2", "edit").show(
                        ui,
                        &c,
                        id.with(3),
                        Msg::Form(Subject::Login(Some(login.clone()))),
                    );
                    small(Icon::Trash, "Delete account", "Delete", "remove").show(
                        ui,
                        &c,
                        id.with(4),
                        Msg::Ask(Dialog::DeleteLogin(login.id)),
                    );
                });
            });
    }
}

/// Room for two lines of text and the space below.
const NOTE: f32 = 50.0;
