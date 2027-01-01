//! Downloads: what runs, what waits for a decision and what is done.
use crate::app::{Msg, PAGE, SEARCH, Shell};
use crate::theme::{BODY, SMALL};
use crate::widgets::{IconButton, View, button, search};
use ferrum_contract::{Command, Download, DownloadAction, DownloadState, Page};
use ferrum_core::files::{is_dangerous, split};
use ferrum_ui::Id;
use ferrum_ui::access::{Numeric, Role};
use ferrum_ui::geom::{Edges, Point, point};
use ferrum_ui::layout::{Align, FILL, Y};
use ferrum_ui::motion::SMOOTH;
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

const ROW: f32 = 60.0;
const HEAD: f32 = 34.0;

fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// State of a download in words.
pub fn describe(d: &Download) -> String {
    let amount = match d.total {
        Some(total) if d.is_active() => format!("{} of {}", size(d.received), size(total)),
        _ => size(d.received),
    };
    let from = if d.host.is_empty() {
        String::new()
    } else {
        format!(" from {}", d.host)
    };
    match &d.state {
        DownloadState::Running if d.speed > 0 => {
            format!("{amount}, about {}/s{from}", size(d.speed))
        }
        DownloadState::Running => format!("{amount}{from}"),
        DownloadState::Paused => format!("Paused, {amount}{from}"),
        DownloadState::Unconfirmed => {
            format!("Can harm your computer, {amount}{from}")
        }
        DownloadState::Done => format!("{amount}{from}"),
        DownloadState::Cancelled => "Cancelled".into(),
        DownloadState::Failed(reason) => format!("{reason}."),
    }
}

pub fn row(d: &Download) -> Id {
    Id::new("download").with(d.id.0)
}

impl Shell {
    pub fn downloads_page(&mut self, ui: &mut View) {
        let c = self.c;
        let list = self.view.downloads.clone();
        let query = self.query.text().to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let found: Vec<&Download> = list
            .iter()
            .filter(|d| {
                let text = format!("{} {}", d.name, d.host).to_lowercase();
                words.iter().all(|w| text.contains(w))
            })
            .collect();
        self.column(ui, 860.0, |shell, ui| {
            ui.row().h(HEAD).children(|ui| {
                shell.page_title(ui, "Downloads", "");
                ui.spacer().done();
                let ended = |d: &Download| !d.is_active() && d.state != DownloadState::Unconfirmed;
                if list.iter().any(ended) {
                    let clear = Msg::Do(Command::ClearDownloads);
                    button(
                        ui,
                        &c,
                        Id::new("downloads.clear"),
                        "Clear list",
                        false,
                        clear,
                    );
                }
            });
            ui.column()
                .pad(Edges::new(0.0, 14.0, 0.0, 14.0))
                .children(|ui| search(ui, &c, SEARCH, &shell.query, "Search downloads"));
            if found.is_empty() {
                let text = if !words.is_empty() {
                    "Nothing matches your search."
                } else if shell.view.private {
                    "Files you download appear here until you close this window."
                } else {
                    "Files you download appear here until you close Ferrum."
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
            let before = super::TOP + HEAD + 14.0 + 34.0 + 14.0;
            let rows = ui.visible_rows(PAGE, before, ROW, found.len());
            ui.column()
                .arrows(Y)
                .a11y(|a| {
                    a.role = Role::List;
                    a.label = Some("Downloads".into());
                    a.count = Some(found.len());
                    a.automation = Some("list");
                })
                .children(|ui| {
                    ui.row().h(rows.start as f32 * ROW).done();
                    for i in rows.clone() {
                        shell.download_row(ui, i, found[i]);
                    }
                    ui.row().h((found.len() - rows.end) as f32 * ROW).done();
                });
        });
    }

    fn download_row(&self, ui: &mut View, index: usize, d: &Download) {
        let c = self.c;
        let id = row(d);
        let act = |action| Msg::Do(Command::Download(d.id, action));
        let detail = describe(d);
        let (icon, ink) = match d.state {
            DownloadState::Unconfirmed | DownloadState::Failed(_) => (Icon::Warning, c.warn),
            DownloadState::Done => (Icon::Check, c.soft),
            DownloadState::Cancelled => (Icon::Close, c.faint),
            _ => (Icon::Download, c.accent),
        };
        ui.row()
            .id(id)
            .h(ROW)
            .gap(12.0)
            .pad(Edges::new(6.0, 0.0, 6.0, 0.0))
            .align(Align::Center)
            .edge(Side::Bottom, c.line)
            .a11y(|a| {
                a.role = Role::ListItem;
                a.label = Some(format!("{}, {detail}", d.name).into());
                a.index = Some(index);
            })
            .children(|ui| {
                ui.icon(icon, 16.0, ink).done();
                ui.column().w(FILL).gap(2.0).children(|ui| {
                    ui.row().children(|ui| {
                        // The extension is never the part that is cut.
                        let (stem, extension) = split(&d.name);
                        let least = ui.measure(extension, BODY).w;
                        let ink = if d.state == DownloadState::Cancelled {
                            c.faint
                        } else {
                            c.text
                        };
                        ui.text(stem, BODY, ink).done();
                        ui.text(extension, BODY, ink).min_w(least).done();
                    });
                    ui.text(&detail, SMALL, c.soft).done();
                });
                let small = |icon, label: &str, action, automation| {
                    let label = format!("{label} {}", d.name);
                    (icon, label, action, automation)
                };
                match d.state {
                    DownloadState::Unconfirmed => {
                        let (keep, discard) = (id.with(11), id.with(12));
                        button(
                            ui,
                            &c,
                            discard,
                            "Delete",
                            true,
                            act(DownloadAction::Discard),
                        );
                        button(
                            ui,
                            &c,
                            keep,
                            "Keep anyway",
                            false,
                            act(DownloadAction::Keep),
                        );
                        return;
                    }
                    DownloadState::Done => {
                        let open = act(DownloadAction::Open);
                        let label = if is_dangerous(&d.name) {
                            "Run…"
                        } else {
                            "Open"
                        };
                        button(ui, &c, id.with(13), label, false, open);
                    }
                    _ => {}
                }
                use DownloadAction as Act;
                let actions = match d.state {
                    DownloadState::Running => vec![
                        small(Icon::Pause, "Pause", Act::Pause, "download.pause"),
                        small(Icon::Close, "Cancel", Act::Cancel, "download.cancel"),
                    ],
                    DownloadState::Paused => vec![
                        small(Icon::Play, "Resume", Act::Resume, "download.resume"),
                        small(Icon::Close, "Cancel", Act::Cancel, "download.cancel"),
                    ],
                    DownloadState::Done => vec![
                        small(
                            Icon::Folder,
                            "Show in folder",
                            Act::ShowInFolder,
                            "download.folder",
                        ),
                        small(
                            Icon::Close,
                            "Remove from list",
                            Act::Remove,
                            "download.remove",
                        ),
                    ],
                    _ => {
                        let remove = small(
                            Icon::Close,
                            "Remove from list",
                            Act::Remove,
                            "download.remove",
                        );
                        let retry = small(Icon::Reload, "Retry", Act::Retry, "download.retry");
                        d.can_retry
                            .then_some(retry)
                            .into_iter()
                            .chain([remove])
                            .collect()
                    }
                };
                ui.row().gap(2.0).children(|ui| {
                    for (i, (icon, label, action, automation)) in actions.into_iter().enumerate() {
                        IconButton::new(icon, &label, automation).show(
                            ui,
                            &c,
                            id.with(i as u64 + 1),
                            act(action),
                        );
                    }
                });
                if let Some(part) = d.part().filter(|_| d.is_active()) {
                    let width = (self.frame.content.w - 48.0).clamp(200.0, 860.0);
                    let part = ui.animate(id, 0, part, SMOOTH);
                    ui.row()
                        .pin(point(0.0, 1.0), Point::default())
                        .size(width * part, 2.0)
                        .fill(c.accent)
                        .a11y(|a| {
                            a.role = Role::ProgressIndicator;
                            a.label = Some(format!("Progress of {}", d.name).into());
                            a.number = Some(Numeric {
                                value: f64::from(part) * 100.0,
                                min: 0.0,
                                max: 100.0,
                                step: 1.0,
                            });
                        })
                        .done();
                }
            });
    }

    /// Visible while something runs or ended without being looked at.
    pub fn downloads_button(&self, ui: &mut View) {
        let list = &self.view.downloads;
        if self.page() == Page::Downloads || list.iter().all(|d| d.seen) {
            return;
        }
        let c = self.c;
        let id = Id::new("downloads");
        let running: Vec<&Download> = list.iter().filter(|d| d.is_active()).collect();
        let waiting = list
            .iter()
            .filter(|d| d.state == DownloadState::Unconfirmed)
            .count();
        let label = if waiting > 0 {
            "Downloads, a file needs your decision".to_owned()
        } else if running.is_empty() {
            "Downloads, complete".to_owned()
        } else {
            format!("Downloads, {} running", running.len())
        };
        let icon = if waiting > 0 {
            Icon::Warning
        } else {
            Icon::Download
        };
        ui.stack().children(|ui| {
            IconButton {
                keys: "Ctrl+J",
                width: self.m.control + 4.0,
                height: self.m.control,
                ..IconButton::new(icon, &label, "downloads")
            }
            .show(ui, &c, id, Msg::Do(Command::Open(Page::Downloads)));
            let known: Option<f32> = running.iter().map(|d| d.part()).sum();
            if let Some(sum) = known.filter(|_| !running.is_empty()) {
                let room = self.m.control - 10.0;
                let part = ui.animate(id, 0, sum / running.len() as f32, SMOOTH);
                ui.row()
                    .pin(point(0.0, 1.0), point(7.0, -3.0))
                    .size(room * part, 2.0)
                    .fill(c.accent)
                    .done();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short_and_honest() {
        assert_eq!(size(999), "999 bytes");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(20 * 1024 * 1024), "20 MB");
        assert_eq!(size(1010 * 1024 * 1024), "1.0 GB");
        let mut d = Download {
            received: 1024,
            host: "files.test".into(),
            ..Download::default()
        };
        assert_eq!(describe(&d), "1.0 KB from files.test");
        d.total = Some(4096);
        d.speed = 2048;
        assert_eq!(
            describe(&d),
            "1.0 KB of 4.0 KB, about 2.0 KB/s from files.test"
        );
    }
}
