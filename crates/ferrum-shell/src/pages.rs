//! Trusted pages are native views, with no HTML, script bridge or URL dispatcher.
use crate::{layout::LayoutContext, scene::*};
use ferrum_contract::{
    Command, Layout, Lifecycle, Page, Reading, SearchEngine, Settings, Tab, Theme,
};

fn button(
    ctx: &LayoutContext<'_>,
    s: &mut Scene,
    r: Rect,
    label: &str,
    action: Command,
    active: bool,
) {
    let c = ctx.colors;
    let color = if active { c.accent } else { c.ink };
    s.fill(
        r,
        if active {
            c.tint
        } else if ctx.over(r) {
            c.hover
        } else {
            c.field
        },
        6.0,
    );
    if !active {
        s.outline(r, c.line, 6.0);
    }
    s.centered(
        r.inset(6, 0),
        label,
        color,
        if active { Font::Strong } else { Font::Body },
    );
    s.target(r, Action::Send(action), label);
}

pub(crate) fn draw(ctx: &LayoutContext<'_>, s: &mut Scene, tab: &Tab) {
    let r = s.content;
    let width = (r.w - 54).clamp(240, 788);
    let col = rect(r.x + (r.w - width) / 2, r.y + 22, width, r.h - 40);
    let c = ctx.colors;
    match tab.page {
        Page::Web => {}
        Page::NewTab => new_tab(ctx, s, r),
        Page::Error => {
            let y = r.y + (r.h / 3).max(28);
            s.text(
                rect(col.x, y, col.w, 42),
                "Page unavailable",
                c.ink,
                Font::Title,
            );
            s.text(
                rect(col.x, y + 44, col.w, 29),
                tab.error
                    .as_deref()
                    .unwrap_or("This page could not be loaded."),
                c.muted,
                Font::Body,
            );
            button(
                ctx,
                s,
                rect(col.x, y + 94, 90, 32),
                "Retry",
                Command::Reload,
                true,
            );
            if tab.can_go_back {
                button(
                    ctx,
                    s,
                    rect(col.x + 100, y + 94, 90, 32),
                    "Go back",
                    Command::Back,
                    false,
                );
            }
        }
        Page::Settings => settings(ctx, s, col),
        Page::Performance => performance(ctx, s, col),
        Page::Bookmarks | Page::History => links(ctx, s, col, tab.page),
    }
}

fn new_tab(ctx: &LayoutContext<'_>, s: &mut Scene, r: Rect) {
    let c = ctx.colors;
    let width = (r.w - 60).clamp(260, 574);
    let x = r.x + (r.w - width) / 2;
    let y = r.y + (r.h * 35 / 100).max(76);
    let cx = r.x + r.w / 2;
    // The F is drawn as three strokes so it stays sharp at fractional DPI.
    let mx = cx - 93;
    let my = y - 59;
    s.line((mx, my + 32), (mx, my), c.accent, 5.0);
    s.line((mx - 2, my), (mx + 25, my), c.accent, 5.0);
    s.line((mx + 5, my + 14), (mx + 19, my + 14), c.accent, 4.0);
    s.text(
        rect(mx + 38, my - 14, 168, 56),
        "Ferrum",
        c.ink,
        Font::Brand,
    );
    let search = rect(x, y, width, 50);
    s.fill(search, c.field, 10.0);
    s.outline(
        search,
        if ctx.input.edit_focus == Some(Action::Search) {
            c.accent
        } else {
            c.line
        },
        10.0,
    );
    s.centered(rect(x + 5, y, 43, 50), "\u{e721}", c.muted, Font::Icon);
    s.search = Some(rect(x + 48, y + 15, width - 67, 21));
    s.target(search, Action::Search, "Search or enter an address");
    if ctx.view.private {
        s.centered(
            rect(x, y + 64, width, 28),
            "Private window",
            c.accent,
            Font::Strong,
        );
        s.centered(
            rect(x, y + 90, width, 24),
            "History and tabs in this window are temporary.",
            c.muted,
            Font::Body,
        );
    } else {
        let count = ctx.view.bookmarks.len().min(4);
        let mut row_y = y + 74;
        if count > 0 {
            s.text(
                rect(x + 2, row_y, width, 22),
                "Bookmarks",
                c.muted,
                Font::Label,
            );
            row_y += 26;
        }
        for item in ctx.view.bookmarks.iter().take(count) {
            if row_y + 36 > r.y + r.h {
                break;
            }
            let row = rect(x, row_y, width, 34);
            if ctx.over(row) {
                s.fill(row, c.hover, 6.0);
            }
            s.centered(rect(x, row_y, 34, 34), "\u{e734}", c.muted, Font::MiniIcon);
            s.text(
                rect(x + 36, row_y, width - 44, 34),
                &item.title,
                c.ink,
                Font::Body,
            );
            s.target(
                row,
                Action::Send(Command::Submit(item.url.clone())),
                &item.title,
            );
            row_y += 36;
        }
    }
}

fn search_row(ctx: &LayoutContext<'_>, s: &mut Scene, r: Rect, label: &str) {
    let c = ctx.colors;
    s.fill(r, c.field, 7.0);
    s.outline(
        r,
        if ctx.input.edit_focus == Some(Action::Search) {
            c.accent
        } else {
            c.line
        },
        7.0,
    );
    s.centered(rect(r.x + 1, r.y, 34, r.h), "\u{e721}", c.muted, Font::Icon);
    s.search = Some(rect(r.x + 35, r.y + (r.h - 20) / 2, r.w - 45, 20));
    s.target(r, Action::Search, label);
}

fn links(ctx: &LayoutContext<'_>, s: &mut Scene, col: Rect, page: Page) {
    let c = ctx.colors;
    let history = page == Page::History;
    let items = if history {
        &ctx.view.history
    } else {
        &ctx.view.bookmarks
    };
    s.text(
        rect(col.x, col.y, col.w, 44),
        if history { "History" } else { "Bookmarks" },
        c.ink,
        Font::Title,
    );
    if history && !items.is_empty() {
        button(
            ctx,
            s,
            rect(col.x + col.w - 108, col.y + 5, 108, 32),
            "Clear history",
            Command::ClearHistory,
            false,
        );
    }
    search_row(
        ctx,
        s,
        rect(col.x, col.y + 56, col.w, 36),
        "Search this list",
    );
    let filter = ctx.input.filter.to_lowercase();
    let matches: Vec<_> = items
        .iter()
        .filter(|item| {
            filter.is_empty()
                || item.title.to_lowercase().contains(&filter)
                || item.url.to_lowercase().contains(&filter)
        })
        .collect();
    let row_height = 58;
    let capacity = ((col.h - 105) / row_height).max(1) as usize;
    s.scroll_limit = matches.len().saturating_sub(capacity) as i32;
    let offset = ctx.input.page_offset.clamp(0, s.scroll_limit) as usize;
    let y = col.y + 109;
    if matches.is_empty() {
        let text = if !filter.is_empty() {
            "No matches"
        } else if history {
            if ctx.view.private {
                "This window does not keep history."
            } else {
                "No pages visited yet."
            }
        } else {
            "Use Ctrl+D to bookmark a page."
        };
        s.text(rect(col.x, y, col.w, 36), text, c.muted, Font::Body);
    }
    for (i, item) in matches.iter().skip(offset).take(capacity).enumerate() {
        let row = rect(col.x, y + i as i32 * row_height, col.w, row_height);
        let width = row.w - if history { 20 } else { 60 };
        if ctx.over(row) {
            s.fill(row, c.hover, 5.0);
        }
        s.text(
            rect(row.x + 10, row.y + 5, width, 24),
            &item.title,
            c.ink,
            Font::Strong,
        );
        s.text(
            rect(row.x + 10, row.y + 28, width, 23),
            &item.url,
            c.muted,
            Font::Small,
        );
        s.fill(rect(row.x, row.y + row.h - 1, row.w, 1), c.line, 0.0);
        s.target(
            row,
            Action::Send(Command::Submit(item.url.clone())),
            &item.title,
        );
        if !history {
            ctx.button(
                s,
                rect(row.x + row.w - 40, row.y + 13, 32, 32),
                "\u{e8bb}",
                "Remove bookmark",
                Some(Action::Send(Command::RemoveBookmark(item.url.clone()))),
            );
        }
    }
}

fn settings(ctx: &LayoutContext<'_>, s: &mut Scene, col: Rect) {
    let c = ctx.colors;
    let cfg = ctx.view.settings;
    s.text(
        rect(col.x, col.y, col.w, 44),
        "Settings",
        c.ink,
        Font::Title,
    );
    let who = if ctx.view.private {
        "Private  ·  changes are temporary"
    } else {
        ctx.view.profile.as_str()
    };
    s.text(rect(col.x, col.y + 43, col.w, 22), who, c.muted, Font::Body);
    search_row(
        ctx,
        s,
        rect(col.x, col.y + 78, col.w, 36),
        "Search settings",
    );
    let mut groups = vec![
        (
            "Theme",
            vec![
                (
                    "System",
                    Settings {
                        theme: Theme::System,
                        ..cfg
                    },
                ),
                (
                    "Light",
                    Settings {
                        theme: Theme::Light,
                        ..cfg
                    },
                ),
                (
                    "Dark",
                    Settings {
                        theme: Theme::Dark,
                        ..cfg
                    },
                ),
            ],
        ),
        (
            "Tab position",
            vec![
                (
                    "Top",
                    Settings {
                        layout: Layout::Horizontal,
                        ..cfg
                    },
                ),
                (
                    "Left",
                    Settings {
                        layout: Layout::Left,
                        ..cfg
                    },
                ),
                (
                    "Right",
                    Settings {
                        layout: Layout::Right,
                        ..cfg
                    },
                ),
            ],
        ),
        (
            "Density",
            vec![
                (
                    "Comfortable",
                    Settings {
                        compact: false,
                        ..cfg
                    },
                ),
                (
                    "Compact",
                    Settings {
                        compact: true,
                        ..cfg
                    },
                ),
            ],
        ),
        (
            "Search engine",
            vec![
                (
                    "DuckDuckGo",
                    Settings {
                        search: SearchEngine::DuckDuckGo,
                        ..cfg
                    },
                ),
                (
                    "Google",
                    Settings {
                        search: SearchEngine::Google,
                        ..cfg
                    },
                ),
                (
                    "Bing",
                    Settings {
                        search: SearchEngine::Bing,
                        ..cfg
                    },
                ),
            ],
        ),
    ];
    if !ctx.view.private {
        groups.push((
            "On startup",
            vec![
                (
                    "Restore tabs",
                    Settings {
                        restore_session: true,
                        ..cfg
                    },
                ),
                (
                    "New tab",
                    Settings {
                        restore_session: false,
                        ..cfg
                    },
                ),
            ],
        ));
        groups.push((
            "Hardware acceleration · restart",
            vec![
                (
                    "On",
                    Settings {
                        hardware_acceleration: true,
                        ..cfg
                    },
                ),
                (
                    "Off",
                    Settings {
                        hardware_acceleration: false,
                        ..cfg
                    },
                ),
            ],
        ));
    }
    let search = ctx.input.filter.to_lowercase();
    groups.retain(|(label, choices)| {
        label.to_lowercase().contains(&search)
            || choices
                .iter()
                .any(|(label, _)| label.to_lowercase().contains(&search))
    });
    let stacked = col.w < 570;
    let height = if stacked { 76 } else { 55 };
    let start = col.y + 129;
    let capacity = ((col.h - 130) / height).max(1) as usize;
    s.scroll_limit = (groups.len() + 1).saturating_sub(capacity) as i32;
    let first = ctx.input.page_offset.clamp(0, s.scroll_limit) as usize;
    for (i, (label, options)) in groups.iter().skip(first).take(capacity).enumerate() {
        let y = start + i as i32 * height;
        let width = if stacked { col.w } else { col.w / 2 + 40 };
        let split = col.x + col.w - width;
        s.text(
            rect(
                col.x,
                y,
                if stacked { col.w } else { col.w - width - 5 },
                if stacked { 30 } else { height },
            ),
            *label,
            c.ink,
            Font::Strong,
        );
        let step = (width + 5) / options.len() as i32;
        for (j, (title, settings)) in options.iter().enumerate() {
            button(
                ctx,
                s,
                rect(
                    split + j as i32 * step,
                    y + if stacked { 32 } else { 11 },
                    step - 5,
                    32,
                ),
                title,
                Command::SetSettings(*settings),
                cfg == *settings,
            );
        }
        s.fill(rect(col.x, y + height - 1, col.w, 1), c.line, 0.0);
    }
    let displayed = groups.len().saturating_sub(first);
    if groups.is_empty() {
        s.text(
            rect(col.x, start, col.w, 34),
            "No matching settings",
            c.muted,
            Font::Body,
        );
    } else if displayed < capacity {
        let y = start + displayed as i32 * height + 12;
        button(
            ctx,
            s,
            rect(col.x, y, 135, 32),
            "Restore defaults",
            Command::SetSettings(Settings::default()),
            false,
        );
        if ctx.view.restart_required {
            s.text(
                rect(col.x + 146, y, col.w - 150, 32),
                "Restart Ferrum to apply graphics changes.",
                c.accent,
                Font::Body,
            );
        }
    }
}

fn reading<T>(value: &Reading<T>, format: impl Fn(&T) -> String) -> String {
    match value {
        Reading::Unavailable => "Unavailable".into(),
        Reading::Estimated(value) => format!("Est. {}", format(value)),
        Reading::Measured(value) => format(value),
    }
}

fn bytes(value: &u64) -> String {
    format!("{:.1} MiB", *value as f64 / 1048576.0)
}

fn performance(ctx: &LayoutContext<'_>, s: &mut Scene, col: Rect) {
    let c = ctx.colors;
    let m = &ctx.view.metrics;
    let tabs = &ctx.view.tabs;
    let y = col.y;
    s.text(rect(col.x, y, col.w, 45), "Performance", c.ink, Font::Title);
    s.text(
        rect(col.x, y + 43, col.w, 25),
        "Live measurements for this browser process tree",
        c.muted,
        Font::Body,
    );
    let chart = rect(col.x, y + 84, col.w, 88);
    s.fill(chart, c.field, 6.0);
    s.outline(chart, c.line, 6.0);
    let values = &m.samples;
    let max = values
        .iter()
        .filter_map(|v| {
            if let Reading::Measured(n) = v.private_bytes {
                Some(n)
            } else {
                None
            }
        })
        .max()
        .unwrap_or(1)
        .max(1);
    let start = values.first().map_or(0, |v| v.elapsed_ms);
    let span = values
        .last()
        .map_or(1, |v| v.elapsed_ms.saturating_sub(start))
        .max(1);
    let mut prior = None;
    for sample in values {
        if let Reading::Measured(n) = sample.private_bytes {
            let point = (
                chart.x
                    + 10
                    + ((chart.w - 20) as f64 * sample.elapsed_ms.saturating_sub(start) as f64
                        / span as f64) as i32,
                chart.y + chart.h - 8 - ((chart.h - 35) as f64 * n as f64 / max as f64) as i32,
            );
            if let Some(from) = prior {
                s.line(from, point, c.accent, 1.8);
            }
            prior = Some(point);
        } else {
            prior = None;
        }
    }
    s.text(
        rect(chart.x + 10, chart.y + 3, chart.w - 20, 21),
        "Private commit",
        c.muted,
        Font::Small,
    );
    let count = |state| tabs.iter().filter(|tab| tab.lifecycle == state).count();
    let rows = [
        ("Private commit", reading(&m.private_bytes, bytes)),
        ("CPU", reading(&m.cpu_percent, |v| format!("{v:.1}%"))),
        ("Processes", reading(&m.process_count, u32::to_string)),
        (
            "Working set including shared pages",
            reading(&m.working_set_bytes, bytes),
        ),
        (
            "Available system memory",
            reading(&m.system_available_bytes, bytes),
        ),
        (
            "Power source",
            reading(&m.on_battery, |v| {
                if *v { "Battery".into() } else { "AC".into() }
            }),
        ),
        (
            "Active / background",
            format!(
                "{} / {}",
                count(Lifecycle::Active),
                count(Lifecycle::Background)
            ),
        ),
        (
            "Frozen / discarded",
            format!(
                "{} / {}",
                count(Lifecycle::Frozen),
                count(Lifecycle::Discarded)
            ),
        ),
        (
            "Window startup",
            reading(&m.startup_ms, |v| format!("{v} ms")),
        ),
        (
            "Last tab restore",
            reading(&m.last_restore_ms, |v| format!("{v} ms")),
        ),
    ];
    let columns = if col.w < 555 { 1 } else { 3 };
    let first_row = 190;
    let height = if columns == 1 { 56 } else { 75 };
    let capacity = ((col.h - first_row) / height).max(1) as usize;
    s.scroll_limit = rows.len().div_ceil(columns).saturating_sub(capacity) as i32;
    let offset = ctx.input.page_offset.clamp(0, s.scroll_limit) as usize * columns;
    let step = col.w / columns as i32;
    for (i, (label, value)) in rows
        .iter()
        .skip(offset)
        .take(capacity * columns)
        .enumerate()
    {
        let x = col.x + (i % columns) as i32 * step;
        let y = col.y + first_row + (i / columns) as i32 * height;
        s.text(rect(x, y, step - 7, 20), *label, c.muted, Font::Small);
        s.text(rect(x, y + 20, step - 7, 32), value, c.ink, Font::Value);
    }
}
