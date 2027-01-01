//! Questions of the page in front, in a panel above it. The browser stays usable, and
//! the panel always names the site, because its text may come from the page.
use crate::app::{Msg, Shell};
use crate::theme::{BODY, SMALL, STRONG, radius};
use crate::widgets::{IconButton, View, button, field_style};
use ferrum_contract::{Answer, Asked, Command, Permission, Question, Secret, Snapshot};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::editor::Editor;
use ferrum_ui::element::{Cursor, Place};
use ferrum_ui::geom::{Edges, point, rect};
use ferrum_ui::layout::{FILL, Justify};
use ferrum_ui::runtime::{Cx, Key, vk};
use ferrum_ui::shape::Icon;
use std::sync::Arc;
use std::time::Duration;

const QUESTION: Id = Id::new("question");
const FIRST: Id = Id::new("question.first");
const SECOND: Id = Id::new("question.second");
/// The default answer.
const MAIN: Id = QUESTION.with(1);

const WIDTH: f32 = 400.0;
const PAD: f32 = 16.0;
const GAP: f32 = 10.0;
const LINE: f32 = 24.0;
const FIELD: f32 = 32.0;
const BUTTON: f32 = 30.0;

/// A page could show a request just before a click that was meant for something else.
const PAUSE: Duration = Duration::from_millis(500);

/// What the user typed for the question that is shown.
#[derive(Default)]
pub struct Reply {
    id: u64,
    first: Editor,
    second: Editor,
    /// The choices of a permission count.
    ready: bool,
}

/// What a page wants, after "wants to".
fn wish(permission: Permission) -> (Icon, &'static str) {
    match permission {
        Permission::Camera => (Icon::Camera, "Use your camera"),
        Permission::Microphone => (Icon::Microphone, "Use your microphone"),
        Permission::Location => (Icon::Location, "Know where you are"),
        Permission::Notifications => (Icon::Bell, "Show notifications"),
        Permission::Clipboard => (Icon::Copy, "Read what you copied"),
        Permission::Downloads => (Icon::Download, "Download several files"),
        Permission::LocalNetwork => (Icon::Globe, "Reach devices in your network"),
        Permission::ThisComputer => (Icon::Chip, "Reach programs on this computer"),
        Permission::Midi => (Icon::Sound, "Control your MIDI devices"),
        Permission::Fonts => (Icon::Edit, "See which fonts you have"),
        Permission::Screens => (Icon::Window, "See and use all your screens"),
        Permission::Idle => (Icon::History, "Know when you are away"),
        Permission::Screen => (Icon::Window, "See everything on your screen"),
    }
}

/// Name of a permission in a list.
pub fn name(permission: Permission) -> (Icon, &'static str) {
    let text = match permission {
        Permission::Camera => "Camera",
        Permission::Microphone => "Microphone",
        Permission::Location => "Location",
        Permission::Notifications => "Notifications",
        Permission::Clipboard => "Clipboard",
        Permission::Downloads => "Several downloads",
        Permission::LocalNetwork => "Devices in your network",
        Permission::ThisComputer => "Programs on this computer",
        Permission::Midi => "MIDI devices",
        Permission::Fonts => "Installed fonts",
        Permission::Screens => "All screens",
        Permission::Idle => "Knowing when you are away",
        Permission::Screen => "Screen",
    };
    (wish(permission).0, text)
}

fn bare(site: &str) -> &str {
    site.split_once("://").map_or(site, |(_, rest)| rest)
}

fn title(q: &Question) -> String {
    let site = bare(&q.site);
    match &q.kind {
        Asked::Permissions { .. } => format!("{site} wants to"),
        Asked::Alert { .. } | Asked::Confirm { .. } | Asked::Prompt { .. } => {
            format!("{site} says")
        }
        Asked::Leave => format!("Leave {site}?"),
        Asked::Login { proxy: true, .. } => format!("The proxy {site} asks you to sign in"),
        Asked::Login { .. } => format!("{site} asks you to sign in"),
    }
}

fn body(q: &Question) -> &str {
    match &q.kind {
        Asked::Permissions { .. } => "",
        Asked::Alert { text, .. } | Asked::Confirm { text, .. } | Asked::Prompt { text, .. } => {
            text
        }
        Asked::Leave => "Changes you made may not be saved.",
        Asked::Login {
            encrypted: false, ..
        } => "The connection is not encrypted, so others could read your password.",
        Asked::Login { .. } => "",
    }
}

fn asks_again(q: &Question) -> bool {
    matches!(
        q.kind,
        Asked::Alert { again: true, .. }
            | Asked::Confirm { again: true, .. }
            | Asked::Prompt { again: true, .. }
    )
}

impl Shell {
    fn question(&self) -> Option<&Arc<Question>> {
        self.selected()?.question.as_ref()
    }

    /// Runs after every change of the browser.
    pub fn follow_question(&mut self, old: &Snapshot, cx: &mut Cx<Msg>) {
        let Some(question) = self.question().cloned() else {
            if old.selected().is_some_and(|t| t.question.is_some()) {
                self.reply = Reply::default();
            }
            return;
        };
        if self.reply.id == question.id {
            return;
        }
        self.reply = Reply {
            id: question.id,
            ..Default::default()
        };
        self.reply.second.hide();
        if !question.holds_page() {
            // It waits beside the page and takes nothing from the keyboard.
            cx.send_after(PAUSE, Msg::QuestionReady(question.id));
            return;
        }
        if let Asked::Prompt { preset, .. } = &question.kind {
            self.reply.first.set(preset);
            self.reply.first.select_all();
        }
        // An address that is being typed is not interrupted, and what is open gives the
        // keyboard to the question when it closes.
        let typing = cx.focused() == crate::app::ADDRESS && self.address.changed;
        if !typing && !self.is_covered() {
            self.focus_question(cx);
        }
    }

    pub fn focus_question(&mut self, cx: &mut Cx<Msg>) {
        let typed = self
            .question()
            .is_some_and(|q| matches!(q.kind, Asked::Prompt { .. } | Asked::Login { .. }));
        cx.focus(if typed { FIRST } else { MAIN });
    }

    /// A message holds up the page, so it has the keyboard.
    pub fn question_waits(&self) -> bool {
        self.question().is_some_and(|q| q.holds_page())
    }

    pub fn question_ready(&mut self, id: u64) {
        self.reply.ready |= self.reply.id == id;
    }

    /// The answer with everything that was typed.
    fn consent(&self, question: &Question) -> Answer {
        match &question.kind {
            Asked::Permissions { .. } => Answer::No,
            Asked::Prompt { .. } => Answer::Text(self.reply.first.text().into()),
            Asked::Login { .. } => Answer::Login {
                name: self.reply.first.text().into(),
                password: Secret(self.reply.second.text().into()),
            },
            _ => Answer::Yes,
        }
    }

    pub fn reply(&mut self, answer: Option<Answer>) {
        let Some(question) = self.question().cloned() else {
            return;
        };
        let permission = matches!(question.kind, Asked::Permissions { .. });
        if permission && !self.reply.ready && answer != Some(Answer::No) {
            return;
        }
        let answer = answer.unwrap_or_else(|| self.consent(&question));
        self.reply = Reply {
            id: question.id,
            ..Default::default()
        };
        self.send(Command::Answer(question.id, answer));
    }

    pub fn question_editor(&mut self, id: Id) -> Option<&mut Editor> {
        match id {
            FIRST => Some(&mut self.reply.first),
            SECOND => Some(&mut self.reply.second),
            _ => None,
        }
    }

    pub fn question_key(&mut self, key: Key, cx: &mut Cx<Msg>) -> bool {
        let focus = cx.focused();
        let inside = focus == FIRST || focus == SECOND || (1..8).any(|i| QUESTION.with(i) == focus);
        if !inside || self.question().is_none() {
            return false;
        }
        match key.code {
            vk::ESCAPE => self.reply(Some(Answer::No)),
            vk::RETURN if focus == FIRST || focus == SECOND => self.reply(None),
            _ => return false,
        }
        true
    }

    pub fn question_layer(&mut self, ui: &mut View) {
        let Some(question) = self.question().cloned() else {
            return;
        };
        let (c, area) = (self.c, self.frame.content);
        let width = WIDTH.min(area.w - 16.0).max(200.0);
        let inner = width - PAD * 2.0;
        let (title, body) = (title(&question), body(&question));
        let tall = |ui: &View, text: &str, style, width: f32| {
            let layout = ui.text_system().layout(text, style, Some(width));
            layout.size.h.ceil()
        };
        let permission = matches!(question.kind, Asked::Permissions { .. });
        let heading = inner - if permission { 28.0 } else { 0.0 };
        let wants = match &question.kind {
            Asked::Permissions { wants, .. } => wants.as_slice(),
            _ => &[],
        };
        let fields: &[(Id, &str, &str)] = match question.kind {
            Asked::Prompt { .. } => &[(FIRST, "Answer", "question.text")],
            Asked::Login { .. } => &[
                (FIRST, "Name", "question.name"),
                (SECOND, "Password", "question.password"),
            ],
            _ => &[],
        };
        let mut height = PAD * 2.0 + tall(ui, &title, STRONG, heading) + GAP + BUTTON + 4.0;
        if !body.is_empty() {
            height += tall(ui, body, BODY, inner) + GAP;
        }
        height += wants.len() as f32 * LINE + if wants.is_empty() { 0.0 } else { GAP };
        height += fields.len() as f32 * (FIELD + GAP);
        let height = height.min((area.h - 16.0).max(80.0));
        // A permission hangs below the address, a message is in the middle.
        let x = if permission {
            12.0_f32.min((area.w - width) / 2.0)
        } else {
            (area.w - width) / 2.0
        };
        let at = rect((area.x + x).round(), area.y + 8.0, width, height);
        let layer = QUESTION.with(question.id + 100);
        ui.layer(layer, Place::Panel(at, radius::SURFACE), |ui| {
            // As in the find bar: the edge continues into the corners that Windows cuts.
            let edge = c.raised.mix(c.text, 0.18);
            ui.row().size(FILL, FILL).fill(edge).children(|ui| {
                ui.column()
                    .size(FILL, FILL)
                    .radius(radius::SURFACE)
                    .fill(c.raised)
                    .border(1.0, c.outline)
                    .pad(Edges::all(PAD))
                    .gap(GAP)
                    .clip()
                    .a11y(|a| {
                        a.role = Role::AlertDialog;
                        a.label = Some(title.as_str().into());
                        a.description = (!body.is_empty()).then(|| body.into());
                        a.automation = Some("question");
                    })
                    .children(|ui| {
                        ui.row().children(|ui| {
                            ui.paragraph(&title, STRONG, c.text).w(FILL).done();
                            if permission {
                                let close = IconButton {
                                    width: 24.0,
                                    height: 18.0,
                                    glyph: 12.0,
                                    ..IconButton::new(Icon::Close, "Not now", "question.close")
                                };
                                close.show(ui, &c, QUESTION.with(5), Msg::Reply(Some(Answer::No)));
                            }
                        });
                        if !body.is_empty() {
                            ui.paragraph(body, BODY, c.text).w(FILL).done();
                        }
                        if !wants.is_empty() {
                            ui.column().children(|ui| {
                                for want in wants {
                                    let (icon, text) = wish(*want);
                                    ui.row().h(LINE).gap(10.0).children(|ui| {
                                        ui.icon(icon, 16.0, c.soft).done();
                                        ui.text(text, BODY, c.text).w(FILL).done();
                                    });
                                }
                            });
                        }
                        for (id, label, automation) in fields {
                            let editor = if *id == FIRST {
                                &self.reply.first
                            } else {
                                &self.reply.second
                            };
                            let focused = ui.focused(*id) && ui.active();
                            ui.row()
                                .id(id.with(1))
                                .h(FIELD)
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
                                    ui.field(*id, editor, field_style(&c, BODY), label)
                                        .a11y(|a| {
                                            a.label = Some((*label).into());
                                            a.automation = Some(automation);
                                        })
                                        .done();
                                });
                        }
                        ui.spacer().done();
                        self.answers(ui, &question);
                    });
            });
        });
        ui.ease_layer(point(0.0, -10.0));
    }

    fn answers(&self, ui: &mut View, question: &Question) {
        let c = self.c;
        let say = |answer| Msg::Reply(Some(answer));
        ui.row().gap(8.0).justify(Justify::End).children(|ui| {
            if let Asked::Permissions { keep, .. } = question.kind {
                // The same look for each, so that nothing is suggested.
                let choices: &[(&str, Answer)] = match (keep, self.view.private) {
                    (true, false) => &[
                        ("Block", Answer::Block),
                        ("Allow this time", Answer::AllowOnce),
                        ("Always allow", Answer::AllowAlways),
                    ],
                    // Nothing is remembered after a private window.
                    (true, true) => &[
                        ("Block", Answer::Block),
                        ("Allow this time", Answer::AllowOnce),
                    ],
                    (false, _) => &[
                        ("Don't allow", Answer::No),
                        ("Allow this time", Answer::AllowOnce),
                    ],
                };
                for (i, (label, answer)) in choices.iter().enumerate() {
                    let id = QUESTION.with(i as u64 + 1);
                    button(ui, &c, id, label, false, say(answer.clone()));
                }
                return;
            }
            if asks_again(question) {
                let id = QUESTION.with(3);
                let fill = ui.tint(id, ferrum_ui::color::Color::CLEAR, c.hover, c.press);
                ui.stack()
                    .id(id)
                    .h(BUTTON)
                    .pad(Edges::xy(8.0, 0.0))
                    .radius(radius::ROW)
                    .fill(fill)
                    .on_click(say(Answer::Silence))
                    .stop(true)
                    .ring(2.0)
                    .a11y(|a| a.role = Role::Button)
                    .children(|ui| ui.text("No more messages", SMALL, c.soft).done());
                ui.spacer().done();
            }
            let (no, yes) = match question.kind {
                Asked::Alert { .. } => (None, "OK"),
                Asked::Leave => (Some("Stay"), "Leave"),
                Asked::Login { .. } => (Some("Cancel"), "Sign in"),
                _ => (Some("Cancel"), "OK"),
            };
            let leave = question.kind == Asked::Leave;
            if let Some(no) = no {
                // Staying is the default, as it loses nothing.
                let id = if leave { MAIN } else { QUESTION.with(2) };
                button(ui, &c, id, no, leave, say(Answer::No));
            }
            let id = if leave { QUESTION.with(2) } else { MAIN };
            button(ui, &c, id, yes, !leave, Msg::Reply(None));
        });
    }
}
