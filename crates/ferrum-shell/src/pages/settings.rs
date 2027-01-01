//! Settings. Every row changes something that works, and all of them can be found by
//! typing.
use crate::app::{Msg, SEARCH, Shell};
use crate::form::Subject;
use crate::theme::{BODY, HEADING, SMALL, accent_seed};
use crate::widgets::{View, button, search, segments, switch};
use ferrum_contract::{Accent, Layout, Motion, SearchEngine, Theme};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::geom::Edges;
use ferrum_ui::layout::{FILL, X};
use ferrum_ui::scene::Side;

pub enum Control {
    Segments(Vec<(&'static str, bool, Msg)>),
    Switch(bool, Msg),
    Accent,
    Button(&'static str, Msg),
    Text(String),
}

pub struct Row {
    pub section: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    /// More words that find this row.
    pub words: &'static str,
    pub control: Control,
}

const ACCENTS: [(Accent, &str); 5] = [
    (Accent::Blue, "Blue"),
    (Accent::Straw, "Straw"),
    (Accent::Bronze, "Bronze"),
    (Accent::Plum, "Plum"),
    (Accent::Graphite, "Graphite"),
];

const KEYS: [(&str, &str); 15] = [
    ("New tab", "Ctrl+T"),
    ("Close tab", "Ctrl+W"),
    ("Reopen closed tab", "Ctrl+Shift+T"),
    ("Next and previous tab", "Ctrl+Tab, Ctrl+Shift+Tab"),
    ("Go to a tab", "Ctrl+1 to Ctrl+9"),
    ("Address and search", "Ctrl+L or F6"),
    ("Back and forward", "Alt+Left, Alt+Right"),
    ("Reload", "Ctrl+R or F5"),
    ("Find on page", "Ctrl+F, then F3"),
    ("Bookmark this page", "Ctrl+D"),
    ("Zoom", "Ctrl++, Ctrl+−, Ctrl+0"),
    ("Switch between tab layouts", "Ctrl+Shift+A"),
    ("Private window", "Ctrl+Shift+N"),
    ("Clear browsing data", "Ctrl+Shift+Del"),
    ("Menu", "F10"),
];

impl Shell {
    pub fn settings_rows(&self) -> Vec<Row> {
        let s = self.view.settings;
        let mut rows = Vec::new();
        let mut row = |section, title, detail, words, control| {
            rows.push(Row {
                section,
                title,
                detail,
                words,
                control,
            });
        };
        let theme = |theme| (s.theme == theme, self.with_settings(|s| s.theme = theme));
        let pick = |label, (on, message)| (label, on, message);
        row(
            "Appearance",
            "Theme",
            if self.view.private {
                "Private windows are always dark."
            } else {
                "Follows Windows unless you choose one."
            },
            "color colour dark light mode",
            Control::Segments(vec![
                pick("System", theme(Theme::System)),
                pick("Light", theme(Theme::Light)),
                pick("Dark", theme(Theme::Dark)),
            ]),
        );
        row(
            "Appearance",
            "Accent",
            "Used for focus, progress and selections.",
            "color colour highlight",
            Control::Accent,
        );
        let density = |compact| {
            (
                s.compact == compact,
                self.with_settings(|s| s.compact = compact),
            )
        };
        row(
            "Appearance",
            "Density",
            "Compact leaves more room for pages.",
            "size compact comfortable spacing small",
            Control::Segments(vec![
                pick("Comfortable", density(false)),
                pick("Compact", density(true)),
            ]),
        );
        let motion = |motion| {
            (
                s.motion == motion,
                self.with_settings(|s| s.motion = motion),
            )
        };
        row(
            "Appearance",
            "Motion",
            "Reduced shows every change at once.",
            "animation reduced accessibility",
            Control::Segments(vec![
                pick("Follow Windows", motion(Motion::System)),
                pick("Reduced", motion(Motion::Reduced)),
            ]),
        );
        let layout = |layout| {
            (
                s.layout == layout,
                self.with_settings(|s| s.layout = layout),
            )
        };
        row(
            "Tabs",
            "Position",
            "Changes at once. Ctrl+Shift+A switches between top and side.",
            "layout vertical horizontal sidebar left right top",
            Control::Segments(vec![
                pick("Top", layout(Layout::Horizontal)),
                pick("Left", layout(Layout::Left)),
                pick("Right", layout(Layout::Right)),
            ]),
        );
        if s.layout != Layout::Horizontal {
            row(
                "Tabs",
                "Icons only",
                "Collapses the sidebar to one column of icons. Drag its edge to change the width.",
                "sidebar collapse narrow width resize",
                Control::Switch(
                    s.sidebar_collapsed,
                    self.with_settings(|s| s.sidebar_collapsed ^= true),
                ),
            );
        }
        row(
            "Tabs",
            "Restore tabs",
            "Opens the tabs of the last session. Pages load when you select them.",
            "startup session start launch",
            Control::Switch(
                s.restore_session,
                self.with_settings(|s| s.restore_session ^= true),
            ),
        );
        let engine = |engine| {
            (
                s.search == engine,
                self.with_settings(|s| s.search = engine),
            )
        };
        row(
            "Search",
            "Search engine",
            "Gets your query after you press Enter, never while you type.",
            "duckduckgo google bing address bar",
            Control::Segments(vec![
                pick("DuckDuckGo", engine(SearchEngine::DuckDuckGo)),
                pick("Google", engine(SearchEngine::Google)),
                pick("Bing", engine(SearchEngine::Bing)),
            ]),
        );
        row(
            "Privacy",
            "Browsing data",
            "History, cookies, stored site data and cached files.",
            "clear delete history cookies cache",
            Control::Button("Clear…", Msg::Form(Subject::ClearData)),
        );
        if !self.view.private {
            row(
                "Privacy",
                "Clear history on exit",
                "Forgets visited pages whenever Ferrum closes.",
                "delete browsing data close",
                Control::Switch(
                    s.clear_on_exit.history,
                    self.with_settings(|s| s.clear_on_exit.history ^= true),
                ),
            );
            row(
                "Privacy",
                "Clear cookies on exit",
                "Also removes other data of sites. You have to sign in again every time.",
                "delete browsing data close site storage",
                Control::Switch(
                    s.clear_on_exit.cookies,
                    self.with_settings(|s| s.clear_on_exit.cookies ^= true),
                ),
            );
            row(
                "Privacy",
                "Clear cached files on exit",
                "Frees disk space. Pages load more slowly the next time.",
                "delete browsing data close cache",
                Control::Switch(
                    s.clear_on_exit.cache,
                    self.with_settings(|s| s.clear_on_exit.cache ^= true),
                ),
            );
        }
        row(
            "Performance",
            "Hardware acceleration",
            if self.view.restart_required {
                "Changes when you restart Ferrum."
            } else {
                "Uses the graphics card for pages and video. Needs a restart."
            },
            "gpu graphics video restart",
            Control::Switch(
                s.hardware_acceleration,
                self.with_settings(|s| s.hardware_acceleration ^= true),
            ),
        );
        for (title, keys) in KEYS {
            row(
                "Keyboard",
                title,
                "",
                "shortcut key",
                Control::Text(keys.into()),
            );
        }
        row(
            "About",
            "Version",
            "An unsigned development build without automatic updates.",
            "ferrum about",
            Control::Text(env!("CARGO_PKG_VERSION").into()),
        );
        row(
            "About",
            "Profile",
            "",
            "user",
            Control::Text(if self.view.private {
                "Private, nothing is kept".into()
            } else {
                self.view.profile.clone()
            }),
        );
        rows
    }

    pub fn settings_page(&mut self, ui: &mut View) {
        let c = self.c;
        let words: Vec<String> = self
            .query
            .text()
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let rows: Vec<Row> = self
            .settings_rows()
            .into_iter()
            .filter(|r| {
                let text =
                    format!("{} {} {} {}", r.section, r.title, r.detail, r.words).to_lowercase();
                words.iter().all(|w| text.contains(w))
            })
            .collect();
        self.column(ui, 760.0, |shell, ui| {
            shell.page_title(ui, "Settings", "");
            ui.column()
                .pad(Edges::new(0.0, 14.0, 0.0, 4.0))
                .children(|ui| search(ui, &c, SEARCH, &shell.query, "Search settings"));
            if rows.is_empty() {
                ui.text("No setting matches your search.", BODY, c.soft)
                    .pad(Edges::xy(0.0, 16.0))
                    .a11y(|a| {
                        a.role = Role::Status;
                        a.live = true;
                    })
                    .done();
            }
            let mut section = "";
            for (i, row) in rows.iter().enumerate() {
                if row.section != section {
                    section = row.section;
                    ui.text(section, HEADING, c.text)
                        .id(Id::new(section))
                        .pad(Edges::new(0.0, 26.0, 0.0, 8.0))
                        .a11y(|a| {
                            a.role = Role::Heading;
                            a.level = Some(2);
                        })
                        .done();
                }
                let last = rows.get(i + 1).is_none_or(|r| r.section != section);
                shell.setting(ui, row, last);
            }
        });
    }

    fn setting(&self, ui: &mut View, row: &Row, last: bool) {
        let c = self.c;
        let id = Id::new("setting").with(Id::new(row.title).0);
        let text = matches!(row.control, Control::Text(_));
        ui.row()
            .min_h(if text { 36.0 } else { 58.0 })
            .gap(20.0)
            .pad(Edges::xy(0.0, if text { 4.0 } else { 9.0 }))
            .edge(Side::Top, c.line)
            .children(|ui| {
                ui.column().w(FILL).gap(1.0).children(|ui| {
                    ui.text(row.title, BODY, c.text).done();
                    if !row.detail.is_empty() {
                        ui.paragraph(row.detail, SMALL, c.soft).done();
                    }
                });
                match &row.control {
                    Control::Segments(options) => segments(ui, &c, id, row.title, options),
                    Control::Switch(on, message) => {
                        switch(ui, &c, id, row.title, *on, message.clone());
                    }
                    Control::Accent => self.accents(ui, id),
                    Control::Button(label, message) => {
                        button(ui, &c, id, label, false, message.clone());
                    }
                    Control::Text(text) => ui.text(text, BODY, c.soft).done(),
                }
            });
        if last {
            let pixel = ui.pixel();
            ui.row().h(pixel).fill(c.line).done();
        }
    }

    fn accents(&self, ui: &mut View, id: Id) {
        let c = self.c;
        ui.row()
            .arrows(X)
            .gap(6.0)
            .a11y(|a| {
                a.role = Role::RadioGroup;
                a.label = Some("Accent".into());
                a.count = Some(ACCENTS.len());
            })
            .children(|ui| {
                for (i, (accent, name)) in ACCENTS.into_iter().enumerate() {
                    let on = self.view.settings.accent == accent;
                    let id = id.with(i as u64 + 1);
                    let edge = if on {
                        c.text
                    } else if ui.hot(id) {
                        c.outline
                    } else {
                        Color::CLEAR
                    };
                    ui.stack()
                        .id(id)
                        .size(28.0, 28.0)
                        .radius(14.0)
                        .border(1.5, edge)
                        .on_click(self.with_settings(|s| s.accent = accent))
                        .hint(name)
                        .stop(on)
                        .ring(1.0)
                        .a11y(|a| {
                            a.role = Role::RadioButton;
                            a.label = Some(name.into());
                            a.toggled = Some(on);
                            a.index = Some(i);
                        })
                        .children(|ui| {
                            ui.row()
                                .size(18.0, 18.0)
                                .radius(9.0)
                                .fill(accent_seed(accent).readable_on(c.page, 3.0))
                                .done();
                        });
                }
            });
    }
}
