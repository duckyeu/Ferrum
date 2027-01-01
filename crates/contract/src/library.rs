//! What a profile remembers about pages.
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const DAY: i64 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    /// Name of its folder. Empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
}

/// One page on one day. Visiting it again that day moves it up and counts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageVisit {
    pub url: Box<str>,
    pub title: Box<str>,
    /// Last visit, as seconds since 1970 on the clock at the place of the visit.
    /// Zero for entries of older profiles, which had no times.
    pub time: i64,
    pub visits: u32,
}

impl PageVisit {
    pub fn day(&self) -> i64 {
        self.time.div_euclid(DAY)
    }
}

/// Newest first. Entries are shared, so a new page does not copy the rest.
pub type History = Arc<[Arc<PageVisit>]>;

/// Days since 1970 of a date in the Gregorian calendar.
pub fn day_number(year: i64, month: i64, day: i64) -> i64 {
    // Years begin in March, so the leap day is the last one.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// Year, month and day of a day number.
pub fn date(day: i64) -> (i64, i64, i64) {
    let days = day + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days - era * 146_097;
    let years = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * years + years / 4 - years / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (years + era * 400 + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_day_numbers_agree() {
        assert_eq!(day_number(1970, 1, 1), 0);
        assert_eq!(day_number(2024, 2, 29), 19_782);
        assert_eq!(date(19_783), (2024, 3, 1));
        for day in (-200_000..200_000).step_by(37) {
            let (y, m, d) = date(day);
            assert_eq!(day_number(y, m, d), day);
            assert!((1..=12).contains(&m) && (1..=31).contains(&d));
        }
    }
}

/// A tab that was closed in this window.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClosedTab {
    pub id: u64,
    pub title: String,
    pub url: String,
}

/// A site on the new tab page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Site {
    pub title: String,
    pub url: String,
    pub pinned: bool,
}

/// A profile of another browser on this computer, without its place on the disk.
/// The commands name it by its index in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserProfile {
    pub name: Arc<str>,
    pub bookmarks: bool,
    pub history: bool,
}
