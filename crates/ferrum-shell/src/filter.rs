//! Search in lists of pages. Twenty thousand entries are searched on every key, so
//! nothing here allocates per entry.
use ferrum_contract::{Bookmark, History, Login, PageVisit};
use ferrum_core::navigation::bare_host;
use std::sync::Arc;

pub fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// Whether a text contains a word in lower case, ignoring the case of the text.
pub fn contains(text: &str, word: &str) -> bool {
    let (text_bytes, word_bytes) = (text.as_bytes(), word.as_bytes());
    let Some(&first) = word_bytes.first() else {
        return true;
    };
    if !word.is_ascii() {
        return text.to_lowercase().contains(word);
    }
    let Some(last) = text_bytes.len().checked_sub(word_bytes.len()) else {
        return false;
    };
    let (low, high) = (first, first.to_ascii_uppercase());
    (0..=last).any(|i| {
        (text_bytes[i] == low || text_bytes[i] == high)
            && text_bytes[i..i + word_bytes.len()].eq_ignore_ascii_case(word_bytes)
    })
}

/// Every word appears in one of the texts.
pub fn all(words: &[String], texts: &[&str]) -> bool {
    words
        .iter()
        .all(|w| texts.iter().any(|text| contains(text, w)))
}

/// A line of a list with headings. Both name an entry of the list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Group {
    /// The heading of the group this entry begins.
    Head(usize),
    Entry(usize),
}

/// The lines of a page with a long list. They are only found again after a change.
pub struct Lines<T> {
    list: Option<Arc<[T]>>,
    query: String,
    lines: Arc<[Group]>,
}

impl<T> Default for Lines<T> {
    fn default() -> Self {
        Self {
            list: None,
            query: String::new(),
            lines: Arc::default(),
        }
    }
}

impl<T> Lines<T> {
    fn update(&mut self, list: &Arc<[T]>, query: &str, find: impl FnOnce(&[String]) -> Vec<Group>) {
        let same = self.list.as_ref().is_some_and(|l| Arc::ptr_eq(l, list));
        if !same || self.query != query {
            self.list = Some(list.clone());
            self.query = query.to_owned();
            self.lines = find(&words(query)).into();
        }
    }

    /// Gives the memory back when the page is left.
    pub fn forget(&mut self) {
        if self.list.is_some() {
            *self = Self::default();
        }
    }
}

impl Lines<Arc<PageVisit>> {
    /// Visits under a heading for each day.
    pub fn lines(&mut self, history: &History, query: &str) -> Arc<[Group]> {
        self.update(history, query, |words| {
            let mut day = None;
            let mut lines = Vec::new();
            for (i, visit) in history.iter().enumerate() {
                if all(words, &[&visit.title, &visit.url]) {
                    if day.replace(visit.day()) != Some(visit.day()) {
                        lines.push(Group::Head(i));
                    }
                    lines.push(Group::Entry(i));
                }
            }
            lines
        });
        self.lines.clone()
    }
}

impl Lines<Bookmark> {
    /// Bookmarks without a folder, then those of each folder under its name.
    pub fn lines(&mut self, list: &Arc<[Bookmark]>, query: &str) -> Arc<[Group]> {
        self.update(list, query, |words| {
            let mut found: Vec<usize> = (0..list.len())
                .filter(|&i| all(words, &[&list[i].title, &list[i].url, &list[i].folder]))
                .collect();
            found.sort_by_cached_key(|&i| (list[i].folder.to_lowercase(), &list[i].folder));
            let mut folder = "";
            let mut lines = Vec::new();
            for i in found {
                if list[i].folder != folder {
                    folder = &list[i].folder;
                    lines.push(Group::Head(i));
                }
                lines.push(Group::Entry(i));
            }
            lines
        });
        self.lines.clone()
    }
}

impl Lines<Login> {
    /// Accounts by the name of their site. There are no headings.
    pub fn lines(&mut self, list: &Arc<[Login]>, query: &str) -> Arc<[Group]> {
        self.update(list, query, |words| {
            let mut found: Vec<usize> = (0..list.len())
                .filter(|&i| all(words, &[&list[i].site, &list[i].name]))
                .collect();
            let site = |i: usize| bare_host(crate::omnibox::host(&list[i].site));
            found.sort_by(|&a, &b| {
                (site(a), &list[a].site, &list[a].name).cmp(&(
                    site(b),
                    &list[b].site,
                    &list[b].name,
                ))
            });
            found.into_iter().map(Group::Entry).collect()
        });
        self.lines.clone()
    }
}

const WEEKDAYS: [&str; 7] = [
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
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

pub fn day_name(day: i64, today: i64) -> String {
    if day == 0 {
        // Older profiles kept no times.
        return "Earlier".into();
    }
    let (year, month, date) = ferrum_contract::date(day);
    let weekday = WEEKDAYS[day.rem_euclid(7) as usize];
    let month = MONTHS[month as usize - 1];
    let date = format!("{weekday}, {date} {month} {year}");
    match today - day {
        0 => format!("Today, {date}"),
        1 => format!("Yesterday, {date}"),
        _ => date,
    }
}

pub fn time_of(visit: &PageVisit) -> String {
    if visit.time == 0 {
        return String::new();
    }
    let minutes = visit.time.rem_euclid(ferrum_contract::DAY) / 60;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_match_in_any_case_and_script() {
        assert!(contains("Iron OXIDE", "oxide"));
        assert!(contains("ŻÓŁW", "żółw") && !contains("Iron", "żółw"));
        assert!(contains("aab", "ab") && !contains("a", "ab") && contains("", ""));
        let all = |q: &str| all(&words(q), &["Iron oxide", "https://a.test/rust"]);
        assert!(all("RUST iron") && all("") && !all("copper rust"));
    }

    #[test]
    fn history_is_grouped_by_day() {
        let visit = |url: &str, time| {
            Arc::new(PageVisit {
                url: url.into(),
                time,
                visits: 1,
                ..Default::default()
            })
        };
        let day = 20_000 * ferrum_contract::DAY;
        let history: History = [visit("a", day + 9), visit("b", day), visit("ab", day - 1)].into();
        let mut days = Lines::<Arc<PageVisit>>::default();
        use Group::*;
        let all = [Head(0), Entry(0), Entry(1), Head(2), Entry(2)];
        assert_eq!(*days.lines(&history, ""), all);
        assert_eq!(
            *days.lines(&history, "b"),
            [Head(1), Entry(1), Head(2), Entry(2)]
        );
        assert_eq!(
            day_name(20_818, 20_818),
            "Today, Thursday, 31 December 2026"
        );
        assert_eq!(day_name(20_816, 20_818), "Tuesday, 29 December 2026");
        assert_eq!(day_name(0, 20_818), "Earlier");
        let at = visit("a", day + 3600 * 14 + 65);
        assert_eq!(time_of(&at), "14:01");
    }

    #[test]
    fn bookmarks_are_grouped_by_folder() {
        let mark = |url: &str, folder: &str| Bookmark {
            url: url.into(),
            folder: folder.into(),
            ..Default::default()
        };
        let list: Arc<[Bookmark]> = [
            mark("a", "Work"),
            mark("b", ""),
            mark("c", "home"),
            mark("d", "Work"),
        ]
        .into();
        let mut shelf = Lines::<Bookmark>::default();
        use Group::*;
        assert_eq!(
            *shelf.lines(&list, ""),
            [Entry(1), Head(2), Entry(2), Head(0), Entry(0), Entry(3)]
        );
        assert_eq!(*shelf.lines(&list, "work d"), [Head(3), Entry(3)]);
    }
}
