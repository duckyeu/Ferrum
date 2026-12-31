//! A field, the sites the user goes to, and nothing else.
use crate::app::{Msg, PAGE, Shell};
use crate::omnibox::host;
use crate::tabs::monogram;
use crate::theme::{BODY, DISPLAY, radius};
use crate::widgets::View;
use ferrum_contract::{Command, Link, PageVisit, Snapshot};
use ferrum_core::navigation::clean_title;
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::geom::Edges;
use ferrum_ui::layout::{Align, FILL, Justify, X};
use ferrum_ui::win::system;
use std::collections::HashMap;

const TILES: usize = 8;
const GAP: f32 = 8.0;
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Bookmarks first, then the sites that were visited on most pages.
pub fn frequent(view: &Snapshot) -> Vec<Link> {
    let mut sites: Vec<Link> = Vec::new();
    let mut add = |link: Link| {
        if sites.len() < TILES && sites.iter().all(|s| host(&s.url) != host(&link.url)) {
            sites.push(link);
        }
    };
    for b in view.bookmarks.iter().take(TILES * 4) {
        add(Link {
            title: b.title.clone(),
            url: b.url.clone(),
        });
    }
    let mut visits: HashMap<&str, (usize, usize, &PageVisit)> = HashMap::new();
    for (age, link) in view.history.iter().map(|v| &**v).enumerate() {
        let entry = visits.entry(host(&link.url)).or_insert((0, age, link));
        entry.0 += 1;
        if link.url.len() < entry.2.url.len() {
            entry.2 = link;
        }
    }
    let mut visits: Vec<_> = visits.into_values().collect();
    visits.sort_by_key(|&(count, age, _)| (std::cmp::Reverse(count), age));
    for (_, _, link) in visits {
        add(Link {
            title: link.title.to_string(),
            url: link.url.to_string(),
        });
    }
    sites
}

impl Shell {
    pub fn new_tab_page(&mut self, ui: &mut View) {
        let c = self.c;
        let area = self.frame.content;
        let above = (area.h * 0.24).clamp(24.0, 230.0).round();
        let width = 640.0_f32.min(area.w - 48.0).max(200.0);
        ui.column()
            .id(PAGE)
            .size(FILL, FILL)
            .scroll_y()
            .align(Align::Center)
            .pad(Edges::new(0.0, above, 0.0, 32.0))
            .a11y(|a| {
                a.role = Role::Main;
                a.automation = Some("page");
            })
            .children(|ui| {
                ui.row()
                    .w(width)
                    .gap(10.0)
                    .pad(Edges::new(2.0, 0.0, 0.0, 18.0))
                    .children(|ui| {
                        if self.view.private {
                            ui.text("Private window", DISPLAY, c.text).done();
                            return;
                        }
                        let today = system::today();
                        let month = MONTHS[(today.month.max(1) - 1) % 12];
                        ui.text(DAYS[today.weekday % 7], DISPLAY, c.text).done();
                        let date = format!("{} {month}", today.day);
                        ui.text(&date, DISPLAY, c.faint).done();
                    });
                ui.row()
                    .w(width)
                    .children(|ui| self.address_box(ui, 48.0, true));
                if self.view.private {
                    ui.column()
                        .w(width)
                        .pad(Edges::new(2.0, 20.0, 2.0, 0.0))
                        .children(|ui| {
                            let text = "History, cookies and tabs from this window are gone when \
                                        you close it. Websites, your network and your employer can \
                                        still see what you do.";
                            ui.paragraph(text, BODY, c.soft).done();
                        });
                    return;
                }
                let sites = frequent(&self.view);
                if sites.is_empty() {
                    return;
                }
                let columns = ((width / 150.0) as usize).clamp(1, 4);
                let tile = (width - GAP * (columns - 1) as f32) / columns as f32;
                ui.column()
                    .w(width)
                    .gap(GAP)
                    .pad(Edges::new(0.0, 18.0, 0.0, 0.0))
                    .arrows(X)
                    .a11y(|a| {
                        a.role = Role::List;
                        a.label = Some("Frequent sites".into());
                        a.count = Some(sites.len());
                    })
                    .children(|ui| {
                        for (r, row) in sites.chunks(columns).enumerate() {
                            ui.row().gap(GAP).children(|ui| {
                                for (i, site) in row.iter().enumerate() {
                                    self.site(ui, r * columns + i, site, tile);
                                }
                            });
                        }
                    });
            });
    }

    fn site(&self, ui: &mut View, index: usize, link: &Link, width: f32) {
        let c = self.c;
        let id = Id::new("site").with(index as u64);
        let name = host(&link.url);
        let title = clean_title(&link.title);
        let label = if title.is_empty() { name } else { &title };
        let fill = ui.tint(id, c.group, c.hover.over(c.group), c.press.over(c.group));
        let known = self
            .view
            .tabs
            .iter()
            .find(|t| host(&t.url) == name && self.icons.contains_key(&t.id));
        ui.row()
            .id(id)
            .size(width, 40.0)
            .radius(radius::SURFACE)
            .border(1.0, c.line)
            .pad(Edges::xy(11.0, 0.0))
            .gap(10.0)
            .fill(fill)
            .justify(Justify::Start)
            .on_click(Msg::Do(Command::Submit(link.url.clone())))
            .hint(&format!("{label}\n{name}"))
            .stop(index == 0)
            .ring(-1.0)
            .a11y(|a| {
                a.role = Role::Link;
                a.label = Some(label.into());
                a.index = Some(index);
            })
            .children(|ui| {
                match known.and_then(|t| self.icons.get(&t.id)) {
                    Some((_, image)) => ui.image(image, 18.0).done(),
                    None => monogram(ui, &c, name, 18.0, c.soft),
                }
                let short = name.strip_prefix("www.").unwrap_or(name);
                let ink = if ui.hot(id) { c.text } else { c.soft };
                ui.text(short, BODY, ink).w(FILL).done();
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_are_unique_and_ordered_by_visits() {
        let link = |url: &str| ferrum_contract::Bookmark {
            title: url.into(),
            url: url.into(),
            folder: String::new(),
        };
        let view = Snapshot {
            bookmarks: vec![link("https://mark.test/a"), link("https://mark.test/b")].into(),
            history: [
                "https://once.test/",
                "https://often.test/x",
                "https://often.test/",
                "https://mark.test/c",
            ]
            .map(|url| {
                std::sync::Arc::new(PageVisit {
                    url: url.into(),
                    ..Default::default()
                })
            })
            .into(),
            ..Snapshot::default()
        };
        let urls: Vec<String> = frequent(&view).into_iter().map(|l| l.url).collect();
        assert_eq!(
            urls,
            [
                "https://mark.test/a",
                "https://often.test/",
                "https://once.test/"
            ]
        );
    }
}
