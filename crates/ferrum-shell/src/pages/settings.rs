//! Settings. Every row changes something that works, and all of them can be found by
//! typing.
use crate::app::{Msg, PAGE, SEARCH, Shell};
use crate::form::Subject;
use crate::theme::{BODY, HEADING, SMALL, accent_seed, hue_color, radius};
use crate::widgets::{View, button, search, segments, switch};
use ferrum_contract::{
    Accent, Command, Layout, MemoryProfile, Motion, Page, SearchEngine, SecureDns, Theme,
};
use ferrum_ui::Id;
use ferrum_ui::access::{Numeric, Role};
use ferrum_ui::color::Color;
use ferrum_ui::geom::{Edges, point, rect};
use ferrum_ui::layout::{FILL, X};

pub enum Control {
    Segments(Vec<(&'static str, bool, Msg)>),
    Switch(bool, Msg),
    Accent,
    Hue,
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

/// Room for the names of the sections on both sides of the settings.
const INDEX: f32 = 160.0;
const HUE: f32 = 220.0;

const ACCENTS: [(Accent, &str); 5] = [
    (Accent::Blue, "Blue"),
    (Accent::Straw, "Straw"),
    (Accent::Bronze, "Bronze"),
    (Accent::Plum, "Plum"),
    (Accent::Graphite, "Graphite"),
];

const KEYS: [(&str, &str); 17] = [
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
    ("Downloads", "Ctrl+J"),
    ("Zoom", "Ctrl++, Ctrl+−, Ctrl+0"),
    ("Search tabs", "Ctrl+Shift+A"),
    ("Switch between tab layouts", "Ctrl+Shift+,"),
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
        row(
            "Appearance",
            "Custom accent",
            "Drag to any hue. Ferrum keeps text readable on it.",
            "color colour highlight hue",
            Control::Hue,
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
            "Changes at once. Ctrl+Shift+, switches between top and side.",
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
        let own = Msg::Form(Subject::Search(self.view.search_template.to_string()));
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
                (
                    "Your own",
                    s.search == SearchEngine::Custom,
                    if self.view.search_template.is_empty() {
                        own.clone()
                    } else {
                        self.with_settings(|s| s.search = SearchEngine::Custom)
                    },
                ),
            ]),
        );
        row(
            "Search",
            "Your own search engine",
            "Any site with a search page. Words such as !w or !gh search one site directly.",
            "custom template address bang shortcut",
            Control::Button("Edit…", own),
        );
        row(
            "Downloads",
            "Ask where to save",
            "Otherwise files go to your Downloads folder and never replace others.",
            "download folder location file save as",
            Control::Switch(
                s.ask_download,
                self.with_settings(|s| s.ask_download ^= true),
            ),
        );
        row(
            "Privacy",
            "Block trackers",
            "Uses a small list of well-known trackers. It is not an ad blocker. The shield in the address field turns it off for a site.",
            "tracking protection shield advertising",
            Control::Switch(
                s.block_trackers,
                self.with_settings(|s| s.block_trackers ^= true),
            ),
        );
        row(
            "Privacy",
            "Block third-party cookies",
            "Embedded parts of other sites cannot recognize you by cookies.",
            "tracking cross-site",
            Control::Switch(
                s.block_third_party_cookies,
                self.with_settings(|s| s.block_third_party_cookies ^= true),
            ),
        );
        row(
            "Privacy",
            "Encrypted connections first",
            "Typed addresses use HTTPS. Ferrum asks before it opens a site without it.",
            "https http secure only",
            Control::Switch(s.https_first, self.with_settings(|s| s.https_first ^= true)),
        );
        row(
            "Privacy",
            "Ask sites not to sell data",
            if self.view.restart_required {
                "Changes when you restart Ferrum."
            } else {
                "Sends the Global Privacy Control signal. Sites decide if they respect it. Needs a restart."
            },
            "gpc global privacy control do not track",
            Control::Switch(
                s.privacy_signal,
                self.with_settings(|s| s.privacy_signal ^= true),
            ),
        );
        let dns = |dns| {
            (
                s.secure_dns == dns,
                self.with_settings(|s| s.secure_dns = dns),
            )
        };
        let server = Msg::Form(Subject::Dns(self.view.dns_template.to_string()));
        row(
            "Privacy",
            "Secure DNS",
            match s.secure_dns {
                SecureDns::Off => "Your network can see the names of the sites you visit.",
                SecureDns::Automatic => "Encrypts lookups if the DNS server of your network can.",
                SecureDns::Custom => "All lookups go to your server. Without it no site opens.",
                _ => "All lookups go to this provider. Without it no site opens.",
            },
            "dns over https doh cloudflare quad9 provider lookup",
            Control::Segments(vec![
                pick("Off", dns(SecureDns::Off)),
                pick("Automatic", dns(SecureDns::Automatic)),
                pick("Cloudflare", dns(SecureDns::Cloudflare)),
                pick("Quad9", dns(SecureDns::Quad9)),
                ("Your own", s.secure_dns == SecureDns::Custom, server),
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
                "Saved passwords",
                "Encrypted for your Windows account. Windows asks whether it is you.",
                "password login account vault import",
                Control::Button("Open", Msg::Do(Command::Open(Page::Passwords))),
            );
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
        let rest = |memory| {
            (
                s.memory == memory,
                self.with_settings(|s| s.memory = memory),
            )
        };
        row(
            "Performance",
            "Sleeping tabs",
            match s.memory {
                MemoryProfile::Disabled => "Pages in the background keep running.",
                MemoryProfile::Conservative => {
                    "Freezes unused pages after 10 minutes. Closes them only when memory runs out."
                }
                MemoryProfile::Balanced => {
                    "Freezes unused pages after 5 minutes and closes them after 2 hours, or when memory runs out."
                }
                MemoryProfile::Aggressive => {
                    "Freezes unused pages after a minute and closes them after 15 minutes."
                }
            },
            "memory ram sleep discard freeze background unload saver",
            Control::Segments(vec![
                pick("Off", rest(MemoryProfile::Disabled)),
                pick("Careful", rest(MemoryProfile::Conservative)),
                pick("Balanced", rest(MemoryProfile::Balanced)),
                pick("Strong", rest(MemoryProfile::Aggressive)),
            ]),
        );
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
        // Wide pages also list the sections beside the settings.
        let index = self.frame.content.w >= 1088.0;
        let margin = if index { INDEX } else { 0.0 };
        self.column(ui, 720.0 + margin * 2.0, |shell, ui| {
            if index {
                shell.sections(ui, &rows);
            }
            ui.column()
                .pad(Edges::xy(margin, 0.0))
                .children(|ui| shell.settings_list(ui, &rows));
        });
    }

    /// The names of all sections. They stay in place while the settings scroll.
    fn sections(&self, ui: &mut View, rows: &[Row]) {
        let c = self.c;
        let top = ui.scroll_position(PAGE) + 48.0;
        ui.column()
            .pin(point(0.0, 0.0), point(0.0, top))
            .w(INDEX - 28.0)
            .gap(1.0)
            .children(|ui| {
                let mut last = "";
                for row in rows.iter().filter(|r| {
                    let new = r.section != last;
                    last = r.section;
                    new
                }) {
                    let id = Id::new("section").with(Id::new(row.section).0);
                    let fill = ui.tint(id, Color::CLEAR, c.hover, c.press);
                    let ink = if ui.hot(id) { c.text } else { c.soft };
                    ui.row()
                        .id(id)
                        .h(28.0)
                        .radius(radius::CONTROL)
                        .pad(Edges::xy(10.0, 0.0))
                        .fill(fill)
                        .on_click(Msg::Section(Id::new(row.section)))
                        .stop(true)
                        .ring(-1.0)
                        .a11y(|a| {
                            a.role = Role::Link;
                            a.label = Some(format!("Go to {}", row.section).into());
                        })
                        .children(|ui| ui.text(row.section, BODY, ink).w(FILL).done());
                }
            });
    }

    fn settings_list(&self, ui: &mut View, rows: &[Row]) {
        let c = self.c;
        self.page_title(ui, "Settings", "");
        ui.column()
            .pad(Edges::new(0.0, 14.0, 0.0, 0.0))
            .children(|ui| search(ui, &c, SEARCH, &self.query, "Search settings"));
        if rows.is_empty() {
            ui.text("No setting matches your search.", BODY, c.soft)
                .pad(Edges::xy(0.0, 16.0))
                .a11y(|a| {
                    a.role = Role::Status;
                    a.live = true;
                })
                .done();
        }
        for group in rows.chunk_by(|a, b| a.section == b.section) {
            let section = group[0].section;
            ui.text(section, HEADING, c.text)
                .id(Id::new(section))
                .pad(Edges::new(2.0, 26.0, 0.0, 9.0))
                .a11y(|a| {
                    a.role = Role::Heading;
                    a.level = Some(2);
                })
                .done();
            ui.column()
                .radius(radius::SURFACE)
                .fill(c.group)
                .border(1.0, c.line)
                .children(|ui| {
                    for (i, row) in group.iter().enumerate() {
                        self.setting(ui, row, i == 0);
                    }
                });
        }
    }

    fn setting(&self, ui: &mut View, row: &Row, first: bool) {
        let c = self.c;
        let id = Id::new("setting").with(Id::new(row.title).0);
        let text = matches!(row.control, Control::Text(_));
        ui.row()
            .min_h(if text { 36.0 } else { 56.0 })
            .gap(20.0)
            .pad(Edges::xy(14.0, if text { 4.0 } else { 9.0 }))
            .children(|ui| {
                if !first {
                    // Inside the border of the group, in line with the text.
                    let pixel = ui.pixel();
                    let width = self.group_width() - 28.0;
                    ui.row()
                        .pin(point(0.0, 0.0), point(14.0, 0.0))
                        .size(width, pixel)
                        .fill(c.line)
                        .done();
                }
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
                    Control::Hue => self.hue(ui, id),
                    Control::Button(label, message) => {
                        button(ui, &c, id, label, false, message.clone());
                    }
                    Control::Text(text) => ui.text(text, BODY, c.soft).done(),
                }
            });
    }

    fn hue(&self, ui: &mut View, id: Id) {
        let c = self.c;
        let accent = self.view.settings.accent;
        let hue = accent_seed(accent).hue();
        let custom = matches!(accent, Accent::Custom(_));
        let id = id.with(1);
        ui.stack()
            .id(id)
            .size(HUE, 24.0)
            .on_press(Msg::PressHue(id))
            .on_drag(0.0, move |drag| Msg::DragHue(id, drag))
            .on_adjust(Msg::Hue)
            .stop(true)
            .ring(1.0)
            .radius(radius::CONTROL)
            .a11y(|a| {
                a.role = Role::Slider;
                a.label = Some("Hue of the accent".into());
                a.number = Some(Numeric {
                    value: f64::from(hue),
                    min: 0.0,
                    max: 360.0,
                    step: 5.0,
                });
            })
            .children(|ui| {
                let page = c.group;
                ui.draw(move |canvas, r| {
                    // Every part reaches to the end, so no seams show between them.
                    const PARTS: usize = 44;
                    let bar = rect(r.x, r.center().y - 4.0, r.w, 8.0);
                    let part = bar.w / PARTS as f32;
                    for i in 0..PARTS {
                        let color = hue_color((i as f32 + 0.5) * 360.0 / PARTS as f32);
                        let color = page.mix(color, if custom { 1.0 } else { 0.7 });
                        let x = bar.x + i as f32 * part;
                        canvas.fill(rect(x, bar.y, bar.right() - x, bar.h), 0.0, color);
                    }
                    for (x, y, dx, dy) in [
                        (bar.x, bar.y, 4.0, 4.0),
                        (bar.right(), bar.y, -4.0, 4.0),
                        (bar.x, bar.bottom(), 4.0, -4.0),
                        (bar.right(), bar.bottom(), -4.0, -4.0),
                    ] {
                        canvas.corner(point(x, y), dx, dy, page);
                    }
                    if custom {
                        let x = bar.x + bar.w * hue / 360.0;
                        let x = x.clamp(bar.x + 7.0, bar.right() - 7.0);
                        let knob = rect(x - 8.0, r.center().y - 8.0, 16.0, 16.0);
                        canvas.fill(knob, 8.0, page);
                        canvas.fill(knob.grow(-2.0), 6.0, c.accent);
                    }
                })
                .size(FILL, FILL)
                .done();
            });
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
                                .fill(accent_seed(accent).readable_on(c.group, 3.0))
                                .done();
                        });
                }
            });
    }
}
