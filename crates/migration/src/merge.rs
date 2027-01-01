//! Merge once against the current profile, keeping existing records first
//! under capacity pressure. Re-importing the same file never inflates visits.
use crate::{Batch, Import, Issue, Outcome};
use ferrum_contract::{Bookmark, History};
use ferrum_core::{bookmarks::MAX_BOOKMARKS, history::MAX_HISTORY};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Status {
    #[default]
    NotSelected,
    Read,
    Failed(Issue),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Report {
    pub status: Status,
    pub added: usize,
    pub duplicates: usize,
    pub skipped: usize,
    pub truncated: bool,
}

impl Report {
    fn from_read<T>(read: Outcome<T>) -> (Self, Vec<T>) {
        let mut report = Self::default();
        let mut incoming = Vec::new();
        match read {
            None => {}
            Some(Err(issue)) => report.status = Status::Failed(issue),
            Some(Ok(Batch {
                items,
                skipped,
                truncated,
            })) => {
                report.status = Status::Read;
                report.skipped = skipped;
                report.truncated = truncated;
                incoming = items;
            }
        }
        (report, incoming)
    }

    fn keep(&mut self, fresh: bool, capacity: usize) -> bool {
        if !fresh {
            self.duplicates += 1;
        } else if self.added == capacity {
            self.skipped += 1;
            self.truncated = true;
        } else {
            self.added += 1;
            return true;
        }
        false
    }
}

pub struct Merged {
    pub bookmarks: Vec<Bookmark>,
    pub history: History,
    pub bookmarks_report: Report,
    pub history_report: Report,
}

impl Import {
    /// This does no IO. The owner still has to save the result through its
    /// profile writer and confirm completion before declaring success.
    pub fn merge(self, bookmarks: &[Bookmark], history: &History) -> Merged {
        let (mut bookmarks_report, incoming) = Report::from_read(self.bookmarks);
        let capacity = MAX_BOOKMARKS.saturating_sub(bookmarks.len());
        let mut seen: HashSet<_> = bookmarks.iter().map(|b| b.url.as_str()).collect();
        let mut list = bookmarks.to_owned();
        for b in &incoming {
            if bookmarks_report.keep(seen.insert(b.url.as_str()), capacity) {
                list.push(b.clone());
            }
        }

        let (mut history_report, incoming) = Report::from_read(self.history);
        let mut visits = history.clone();
        if !incoming.is_empty() {
            let capacity = MAX_HISTORY.saturating_sub(history.len());
            let mut seen: HashSet<_> = history.iter().map(|v| (&*v.url, v.day())).collect();
            let mut merged = history.to_vec();
            for v in &incoming {
                if history_report.keep(seen.insert((&*v.url, v.day())), capacity) {
                    merged.push(Arc::new(v.clone()));
                }
            }
            if history_report.added > 0 {
                merged.sort_by_key(|v| Reverse(v.time));
                visits = merged.into();
            }
        }
        Merged {
            bookmarks: list,
            history: visits,
            bookmarks_report,
            history_report,
        }
    }
}
