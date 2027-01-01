//! What a new tab page offers: shortcuts of the user, the sites with most visits, and
//! bookmarks where there is still room.
use crate::navigation::host;
use ferrum_contract::{Bookmark, DAY, History, Link, Site};
use std::collections::HashMap;

pub const MAX_PINS: usize = 12;
/// More are only shown when they are pinned.
const SHOWN: usize = 8;
/// A visit counts half as much after this many days.
const HALF_LIFE: f32 = 14.0;
/// Visits from the time before they had a date.
const UNKNOWN_AGE: f32 = 60.0;

pub fn sites(pins: &[Link], history: &History, marks: &[Bookmark], today: i64) -> Vec<Site> {
    let mut list: Vec<Site> = pins
        .iter()
        .map(|pin| Site {
            title: pin.title.clone(),
            url: pin.url.clone(),
            pinned: true,
        })
        .collect();
    let mut pages: HashMap<&str, f32> = HashMap::new();
    let mut titles: HashMap<&str, &str> = HashMap::new();
    for visit in history.iter() {
        let age = if visit.time == 0 {
            UNKNOWN_AGE
        } else {
            (today - visit.time.div_euclid(DAY)).max(0) as f32
        };
        let weight = visit.visits as f32 * (-age / HALF_LIFE).exp2();
        *pages.entry(&visit.url).or_default() += weight;
        titles.entry(&visit.url).or_insert(&visit.title);
    }
    // The page people go to most stands for its site.
    let mut hosts: HashMap<&str, (f32, f32, &str)> = HashMap::new();
    for (url, weight) in pages {
        let Some(name) = host(url) else { continue };
        let site = hosts.entry(name).or_insert((0.0, 0.0, url));
        site.0 += weight;
        let shorter = url.len() < site.2.len() || (url.len() == site.2.len() && url < site.2);
        if weight > site.1 || (weight == site.1 && shorter) {
            (site.1, site.2) = (weight, url);
        }
    }
    for pin in pins {
        if let Some(name) = host(&pin.url) {
            hosts.remove(name);
        }
    }
    let mut hosts: Vec<_> = hosts.into_values().collect();
    hosts.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.2.cmp(b.2)));
    let room = SHOWN.saturating_sub(list.len());
    list.extend(hosts.into_iter().take(room).map(|(_, _, url)| Site {
        title: titles.get(url).copied().unwrap_or_default().to_owned(),
        url: url.to_owned(),
        pinned: false,
    }));
    for mark in marks {
        if list.len() >= SHOWN {
            break;
        }
        if list.iter().all(|s| host(&s.url) != host(&mark.url)) {
            list.push(Site {
                title: mark.title.clone(),
                url: mark.url.clone(),
                pinned: false,
            });
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::record;

    #[test]
    fn recent_visits_count_more_and_pins_come_first() {
        let today = 1000;
        let mut history = History::default();
        let mut visit = |url: &str, day: i64, times: usize| {
            for _ in 0..times {
                history = record(&history, url, &format!("Title of {url}"), day * DAY + 5);
            }
        };
        visit("https://old.test/", today - 100, 9);
        visit("https://news.test/story", today - 1, 1);
        visit("https://news.test/", today - 1, 3);
        visit("https://mail.test/inbox", today, 5);
        visit("https://pin.test/x", today, 50);
        let pins = [Link {
            title: "Mine".into(),
            url: "https://pin.test/".into(),
        }];
        let mark = |url: &str| Bookmark {
            title: "Mark".into(),
            url: url.into(),
            folder: String::new(),
        };
        let marks = [mark("https://old.test/b"), mark("https://mark.test/")];
        let list = sites(&pins, &history, &marks, today);
        let urls: Vec<&str> = list.iter().map(|s| s.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://pin.test/",
                "https://mail.test/inbox",
                "https://news.test/",
                "https://old.test/",
                "https://mark.test/",
            ]
        );
        assert!(list[0].pinned && !list[1].pinned);
        assert_eq!(list[2].title, "Title of https://news.test/");
    }

    #[test]
    fn the_list_is_short() {
        let mut history = History::default();
        for i in 0..30 {
            history = record(&history, &format!("https://s{i}.test/"), "", i);
        }
        assert_eq!(sites(&[], &history, &[], 0).len(), SHOWN);
    }
}
