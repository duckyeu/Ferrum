//! Browser-process library import. Discovery checks fixed local names only.
//! Read selected categories on a worker and merge only after confirming the
//! original profile and consent still exist. Nothing here writes a profile.
mod chromium;
mod database;
mod discover;
mod merge;
#[cfg(test)]
mod tests;

pub use discover::{Browser, Source, detect};
use ferrum_contract::{Bookmark, PageVisit};
pub use merge::{Merged, Report, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Bookmarks,
    History,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub bookmarks: bool,
    pub history: bool,
}

/// Do not include an OS error, a database message, a path or a URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    Unavailable,
    InUse,
    UnsafePath,
    TooLarge,
    InvalidData,
    Unsupported,
}

#[derive(Default)]
pub struct Batch<T> {
    pub items: Vec<T>,
    pub skipped: usize,
    /// Reached the safety limit before all rows could be read.
    pub truncated: bool,
}

pub type Outcome<T> = Option<Result<Batch<T>, Issue>>;

#[derive(Default)]
pub struct Import {
    pub bookmarks: Outcome<Bookmark>,
    pub history: Outcome<PageVisit>,
}

impl Source {
    /// A caller must bind this selection to the explicit, current import action.
    /// A missing selection performs no IO. One failed category need not lose another.
    pub fn read(&self, selection: Selection, mut progress: impl FnMut(Category)) -> Import {
        let mut result = Import::default();
        if !selection.bookmarks && !selection.history {
            return result;
        }
        let firefox = std::cell::OnceCell::new();
        let places = || {
            firefox
                .get_or_init(|| database::open(self, "places.sqlite"))
                .as_ref()
                .map_err(|e| *e)
        };
        if selection.bookmarks {
            progress(Category::Bookmarks);
            result.bookmarks = Some(if self.browser.is_gecko() {
                places().and_then(database::firefox_bookmarks)
            } else {
                chromium::bookmarks(self)
            });
        }
        if selection.history {
            progress(Category::History);
            result.history = Some(if self.browser.is_gecko() {
                places().and_then(database::firefox_history)
            } else {
                database::open(self, "History").and_then(|db| database::chromium_history(&db))
            });
        }
        result
    }
}
