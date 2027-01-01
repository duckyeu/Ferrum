//! What the browser costs right now. Every figure says how it was obtained.
use crate::app::{Msg, Shell};
use crate::theme::{BODY, FIGURE, HEADING, SMALL, TINY};
use crate::widgets::{IconButton, View, button};
use ferrum_contract::{Command, Lifecycle, Page, Reading, Reason, Sample, Tab};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::geom::{Edges, Point, Rect, point, rect};
use ferrum_ui::layout::{Align, FILL, Justify};
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

const GRAPH: f32 = 132.0;

pub fn bytes(value: u64) -> String {
    let mb = value as f64 / (1024.0 * 1024.0);
    if mb >= 10_240.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

/// Value and origin of a reading.
fn read<T>(reading: &Reading<T>, show: impl Fn(&T) -> String) -> (String, &'static str) {
    match reading {
        Reading::Measured(v) => (show(v), "Measured"),
        Reading::Estimated(v) => (show(v), "Estimated"),
        Reading::Unavailable => ("—".into(), "Unavailable"),
    }
}

fn number(reading: &Reading<u64>) -> Option<f64> {
    match reading {
        Reading::Measured(v) | Reading::Estimated(v) => Some(*v as f64),
        Reading::Unavailable => None,
    }
}

fn share(reading: &Reading<f64>) -> Option<f64> {
    match reading {
        Reading::Measured(v) | Reading::Estimated(v) => Some(*v),
        Reading::Unavailable => None,
    }
}

/// The host name of a normalized web address, or nothing.
pub fn site(url: &str) -> &str {
    let Some((_, rest)) = url.split_once("://").filter(|_| url.starts_with("http")) else {
        return "";
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    // An IPv6 address has colons of its own, inside brackets that are not part of it.
    if let Some(number) = host.strip_prefix('[') {
        return number.split(']').next().unwrap_or("");
    }
    host.split(':').next().unwrap_or("")
}

fn state(tab: &Tab) -> &'static str {
    match (tab.lifecycle, tab.kept) {
        (Lifecycle::Active, _) => "In front",
        (Lifecycle::Discarded, _) => "Asleep, uses no memory",
        (Lifecycle::Restoring, _) => "Waking up",
        (_, Some(reason)) => match reason {
            Reason::Pinned => "Stays awake: pinned",
            Reason::Excluded => "Stays awake: on your list",
            Reason::Loading => "Loading",
            Reason::Audio => "Stays awake: sound",
            Reason::Capture => "Stays awake: camera, microphone or screen",
            Reason::Question => "Stays awake: a question waits",
            Reason::Transfer => "Stays awake: a transfer",
            Reason::DevTools => "Stays awake: developer tools",
            Reason::News => "Stays awake: new title in the background",
            Reason::Typed => "Stays open: something was typed",
            Reason::Unrepeatable => "Stays open: cannot be loaded again safely",
            Reason::Objected => "Stays open: the page asked for it",
        },
        (Lifecycle::Frozen, None) => "Frozen",
        _ => "In the background",
    }
}

/// The next round number above a value: 1, 2 or 5 times a power of ten.
pub fn ceiling(value: f64) -> f64 {
    if value <= 0.0 {
        return 1.0;
    }
    let base = 10f64.powf(value.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * base)
        .find(|&v| v >= value)
        .unwrap_or(value)
}

/// Points of a line, split where a reading was unavailable.
fn curve(
    samples: &[Sample],
    top: f64,
    area: Rect,
    value: fn(&Sample) -> Option<f64>,
) -> Vec<Vec<Point>> {
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
        return Vec::new();
    };
    let span = (last.elapsed_ms - first.elapsed_ms).max(1) as f64;
    let mut lines = vec![Vec::new()];
    for sample in samples {
        let Some(v) = value(sample) else {
            lines.push(Vec::new());
            continue;
        };
        let x = (sample.elapsed_ms - first.elapsed_ms) as f64 / span;
        let y = 1.0 - (v / top).clamp(0.0, 1.0);
        if let Some(line) = lines.last_mut() {
            line.push(point(
                area.x + area.w * x as f32,
                area.y + area.h * y as f32,
            ));
        }
    }
    lines.retain(|l| l.len() > 1);
    lines
}

impl Shell {
    pub fn performance_page(&mut self, ui: &mut View) {
        let c = self.c;
        let metrics = self.view.metrics.clone();
        self.column(ui, 860.0, |shell, ui| {
            shell.page_title(
                ui,
                "Performance",
                "All processes of this Ferrum window. Updated every two seconds.",
            );
            let figures = [
                (
                    "Processor",
                    read(&metrics.cpu_percent, |v| format!("{v:.1} %")),
                ),
                (
                    "Private memory",
                    read(&metrics.private_bytes, |v| bytes(*v)),
                ),
                (
                    "Working set",
                    read(&metrics.working_set_bytes, |v| bytes(*v)),
                ),
                ("Processes", read(&metrics.process_count, |v| v.to_string())),
            ];
            ui.row()
                .pad(Edges::new(0.0, 24.0, 0.0, 8.0))
                .children(|ui| {
                    for (i, (name, (value, origin))) in figures.iter().enumerate() {
                        let mut cell = ui
                            .column()
                            .w(FILL)
                            .pad(Edges::new(if i == 0 { 0.0 } else { 18.0 }, 2.0, 8.0, 2.0))
                            .a11y(|a| {
                                a.role = Role::Label;
                                a.label = Some(format!("{name}: {value}, {origin}").into());
                            });
                        if i > 0 {
                            cell = cell.edge(Side::Left, c.line);
                        }
                        cell.children(|ui| {
                            ui.text(name, SMALL, c.soft).done();
                            ui.text(value, FIGURE, c.text).done();
                            ui.text(origin, TINY, c.faint).done();
                        });
                    }
                });
            shell.tab_costs(ui);
            shell.graph(
                ui,
                "Private memory",
                &metrics.samples,
                |s| number(&s.private_bytes).map(|v| v / (1024.0 * 1024.0)),
                |v| format!("{v:.0} MB"),
            );
            shell.graph(
                ui,
                "Processor",
                &metrics.samples,
                |s| share(&s.cpu_percent),
                |v| format!("{v:.0} %"),
            );
            let count = |wanted: &[Lifecycle]| {
                let tabs = shell.view.tabs.iter();
                tabs.filter(|t| t.page == Page::Web && wanted.contains(&t.lifecycle))
                    .count()
                    .to_string()
            };
            let ms = |v: &u64| format!("{v} ms");
            let rows = [
                (
                    "Tabs with a loaded page",
                    (
                        count(&[
                            Lifecycle::Active,
                            Lifecycle::Background,
                            Lifecycle::Throttled,
                            Lifecycle::Frozen,
                            Lifecycle::Restoring,
                        ]),
                        "Counted",
                    ),
                ),
                ("Tabs asleep", (count(&[Lifecycle::Discarded]), "Counted")),
                ("Start to window", read(&metrics.startup_ms, ms)),
                ("Last tab restored in", read(&metrics.last_restore_ms, ms)),
                (
                    "Memory free in Windows",
                    read(&metrics.system_available_bytes, |v| bytes(*v)),
                ),
                (
                    "Memory installed",
                    read(&metrics.system_total_bytes, |v| bytes(*v)),
                ),
                (
                    "Power",
                    read(&metrics.on_battery, |b| {
                        if *b {
                            "Battery".into()
                        } else {
                            "Plugged in".into()
                        }
                    }),
                ),
            ];
            ui.text("Details", HEADING, c.text)
                .pad(Edges::new(0.0, 26.0, 0.0, 8.0))
                .a11y(|a| {
                    a.role = Role::Heading;
                    a.level = Some(2);
                })
                .done();
            for (name, (value, origin)) in rows {
                ui.row()
                    .h(34.0)
                    .edge(Side::Top, c.line)
                    .a11y(|a| {
                        a.role = Role::Label;
                        a.label = Some(format!("{name}: {value}, {origin}").into());
                    })
                    .children(|ui| {
                        ui.text(name, BODY, c.soft).w(FILL).done();
                        ui.text(&value, BODY, c.text).done();
                        ui.row().w(100.0).justify(Justify::End).children(|ui| {
                            ui.text(origin, SMALL, c.faint).done();
                        });
                    });
            }
        });
    }

    /// What each tab uses, with a way to do something about it.
    fn tab_costs(&self, ui: &mut View) {
        let c = self.c;
        ui.row()
            .pad(Edges::new(0.0, 20.0, 0.0, 8.0))
            .align(Align::Center)
            .children(|ui| {
                ui.text("Memory by tab", HEADING, c.text)
                    .w(FILL)
                    .a11y(|a| {
                        a.role = Role::Heading;
                        a.level = Some(2);
                    })
                    .done();
                let label = if self.view.freeing {
                    "Freeing memory…"
                } else {
                    "Free memory"
                };
                let id = Id::new("memory.free");
                button(ui, &c, id, label, false, Msg::Do(Command::FreeMemory));
            });
        if let Some(freed) = self.view.freed {
            let change = if freed.after < freed.before {
                format!("{} less than before", bytes(freed.before - freed.after))
            } else {
                "no less than before".into()
            };
            let text = format!(
                "Last time: {} before, {} after, {change}. Measured.",
                bytes(freed.before),
                bytes(freed.after)
            );
            ui.text(&text, SMALL, c.soft)
                .pad(Edges::new(0.0, 0.0, 0.0, 8.0))
                .done();
        }
        let total = number(&self.view.metrics.private_bytes);
        let pages = self.view.tabs.iter().filter(|t| t.page == Page::Web);
        let mut known = Some(0.0);
        for tab in pages {
            let used = number(&tab.cost.private_bytes);
            let live = tab.lifecycle != Lifecycle::Discarded;
            if live {
                known = known.zip(used).map(|(sum, v)| sum + v);
            }
            self.cost_row(ui, tab, total);
        }
        // Only what is left after every tab has a value belongs to nobody.
        let rest = total.zip(known).map(|(all, tabs)| (all - tabs).max(0.0));
        let (value, origin) = match rest {
            Some(v) => (bytes(v as u64), "Estimated"),
            None => ("—".into(), "Unavailable"),
        };
        let name = "Browser, graphics, network and spare processes";
        self.cost_line(ui, None, name, "", rest.zip(total), &value, origin);
    }

    fn cost_row(&self, ui: &mut View, tab: &Tab, total: Option<f64>) {
        let cost = &tab.cost;
        let (value, origin) = if tab.lifecycle == Lifecycle::Discarded {
            ("0 MB".into(), "Asleep")
        } else {
            read(&cost.private_bytes, |v| bytes(*v))
        };
        let mut about = state(tab).to_owned();
        if cost.shared {
            about.push_str(", shares a process");
        }
        if let Some(cpu) = share(&cost.cpu_percent).filter(|v| *v >= 0.05) {
            about.push_str(&format!(", processor {cpu:.1} %"));
        }
        let part = number(&cost.private_bytes).zip(total);
        self.cost_line(ui, Some(tab), &tab.title, &about, part, &value, origin);
    }

    #[allow(clippy::too_many_arguments)]
    fn cost_line(
        &self,
        ui: &mut View,
        tab: Option<&Tab>,
        name: &str,
        about: &str,
        part: Option<(f64, f64)>,
        value: &str,
        origin: &str,
    ) {
        let c = self.c;
        ui.row()
            .h(46.0)
            .gap(12.0)
            .edge(Side::Top, c.line)
            .align(Align::Center)
            .a11y(|a| {
                a.role = Role::Label;
                a.label = Some(format!("{name}: {value}, {origin}. {about}").into());
            })
            .children(|ui| {
                ui.column().w(FILL).children(|ui| {
                    ui.text(name, BODY, c.text).w(FILL).done();
                    if !about.is_empty() {
                        ui.text(about, SMALL, c.faint).w(FILL).done();
                    }
                });
                let full = part.map_or(0.0, |(v, all)| (v / all.max(1.0)).clamp(0.0, 1.0));
                ui.row()
                    .size(120.0, 4.0)
                    .radius(2.0)
                    .fill(c.line)
                    .children(|ui| {
                        ui.row()
                            .size(120.0 * full as f32, 4.0)
                            .radius(2.0)
                            .fill(c.accent)
                            .done();
                    });
                ui.column().w(84.0).align(Align::End).children(|ui| {
                    ui.text(value, BODY, c.text).done();
                    ui.text(origin, TINY, c.faint).done();
                });
                ui.row().size(30.0, 30.0).children(|ui| {
                    let Some(tab) = tab.filter(|t| {
                        matches!(t.lifecycle, Lifecycle::Background | Lifecycle::Frozen)
                            && !t.pinned
                            && !t.loading
                    }) else {
                        return;
                    };
                    let label = format!("Put {} to sleep…", tab.title);
                    let sleep = IconButton {
                        width: 30.0,
                        ..IconButton::new(Icon::Discarded, &label, "tab.sleep")
                    };
                    let id = Id::new("tab.sleep").with(tab.id.0);
                    sleep.show(ui, &c, id, Msg::Do(Command::Discard(tab.id)));
                });
            });
    }

    fn graph(
        &self,
        ui: &mut View,
        title: &str,
        samples: &[Sample],
        value: fn(&Sample) -> Option<f64>,
        label: fn(f64) -> String,
    ) {
        let c = self.c;
        let peak = samples.iter().filter_map(value).fold(0.0, f64::max);
        let top = ceiling(peak * 1.05);
        let span = match (samples.first(), samples.last()) {
            (Some(a), Some(b)) => (b.elapsed_ms - a.elapsed_ms) / 1000,
            _ => 0,
        };
        let ends = [label(top), label(0.0)].map(|t| ui.text_system().layout(&t, TINY, None));
        let text = ui.text_system().clone();
        let samples = samples.to_vec();
        ui.column()
            .pad(Edges::new(0.0, 20.0, 0.0, 0.0))
            .gap(6.0)
            .children(|ui| {
                ui.row().children(|ui| {
                    ui.text(title, HEADING, c.text)
                        .w(FILL)
                        .a11y(|a| {
                            a.role = Role::Heading;
                            a.level = Some(2);
                        })
                        .done();
                    if span > 0 {
                        ui.text(&format!("Last {span} seconds"), SMALL, c.faint)
                            .done();
                    }
                });
                ui.draw(move |canvas, r| {
                    let left = 56.0;
                    let area = rect(r.x + left, r.y + 7.0, r.w - left, r.h - 14.0);
                    for (i, end) in ends.iter().enumerate() {
                        let y = area.y + area.h * i as f32;
                        canvas.fill(rect(area.x, y, area.w, 1.0), 0.0, c.line);
                        canvas.text(end.clone(), point(r.x, y - 7.0), c.faint);
                    }
                    let middle = area.y + area.h / 2.0;
                    canvas.fill(rect(area.x, middle, area.w, 1.0), 0.0, c.line.fade(0.6));
                    let lines = curve(&samples, top, area, value);
                    if lines.is_empty() {
                        let wait = text.layout("Waiting for the second measurement", SMALL, None);
                        let at = point(area.center().x - wait.size.w / 2.0, middle - 24.0);
                        canvas.text(wait, at, c.faint);
                    }
                    for line in lines {
                        canvas.polyline(&line, 1.5, c.accent);
                    }
                })
                .size(FILL, GRAPH)
                .a11y(|a| {
                    a.role = Role::Image;
                    a.label = Some(format!("{title}, highest value {}", label(peak)).into());
                })
                .done();
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_end_at_round_numbers() {
        for (value, top) in [(0.0, 1.0), (3.0, 5.0), (130.0, 200.0), (640.0, 1000.0)] {
            assert_eq!(ceiling(value), top);
        }
    }

    #[test]
    fn a_missing_reading_interrupts_the_line() {
        let sample = |at: u64, v: Option<u64>| Sample {
            elapsed_ms: at,
            private_bytes: v.map_or(Reading::Unavailable, Reading::Measured),
            cpu_percent: Reading::Unavailable,
        };
        let samples = [
            sample(0, Some(1)),
            sample(1000, Some(2)),
            sample(2000, None),
            sample(3000, Some(4)),
            sample(4000, Some(4)),
        ];
        let lines = curve(&samples, 4.0, rect(0.0, 0.0, 100.0, 40.0), |s| {
            number(&s.private_bytes)
        });
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1][1], point(100.0, 0.0));
        assert!(curve(&[], 1.0, Rect::default(), |_| None).is_empty());
    }

    #[test]
    fn a_site_is_the_host_of_an_address() {
        for (url, name) in [
            ("https://a.test/x:1", "a.test"),
            ("http://127.0.0.1:8080/", "127.0.0.1"),
            ("http://[::1]:80/", "::1"),
            ("http://[::1]/", "::1"),
            ("ferrum://settings", ""),
            ("", ""),
        ] {
            assert_eq!(site(url), name);
        }
    }

    #[test]
    fn sizes_keep_useful_digits() {
        assert_eq!(bytes(300 * 1024 * 1024), "300 MB");
        assert_eq!(bytes(16 * 1024 * 1024 * 1024), "16.0 GB");
    }
}
