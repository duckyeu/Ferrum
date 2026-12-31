//! What the browser costs right now. Every figure says how it was obtained.
use crate::app::Shell;
use crate::theme::{BODY, FIGURE, HEADING, SMALL, TINY};
use crate::widgets::View;
use ferrum_contract::{Lifecycle, Page, Reading, Sample};
use ferrum_ui::access::Role;
use ferrum_ui::geom::{Edges, Point, Rect, point, rect};
use ferrum_ui::layout::{FILL, Justify};
use ferrum_ui::scene::Side;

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
    fn sizes_keep_useful_digits() {
        assert_eq!(bytes(300 * 1024 * 1024), "300 MB");
        assert_eq!(bytes(16 * 1024 * 1024 * 1024), "16.0 GB");
    }
}
