//! Bookmarks and history of other browsers. Ferrum looks for them only when the user
//! asks, reads only what they choose, and never writes to another browser's files.
use crate::events::{Event, Events};
use ferrum_contract::BrowserProfile;
use ferrum_migration::{Import, Issue, Report, Selection, Source, Status, detect};
use std::sync::Arc;

pub enum Found {
    Browsers(Vec<Source>),
    /// What was read, for the request with this number.
    Library(u64, Import),
}

#[derive(Default)]
pub struct Imports {
    sources: Arc<[Source]>,
    /// Counts requests. An answer to an older one is dropped.
    request: u64,
    running: Option<Running>,
    looking: bool,
}

struct Running {
    name: Arc<str>,
    history: bool,
}

fn name(source: &Source) -> Arc<str> {
    let browser = source.browser().label();
    match source.name() {
        "Default" | "Main" => browser.into(),
        // Firefox puts random letters before the name of a profile.
        other => {
            let known = other.split_once('.').map_or(other, |(_, name)| name);
            format!("{browser} ({known})").into()
        }
    }
}

fn worker(task: impl FnOnce() + Send + 'static) -> bool {
    let thread = std::thread::Builder::new().name("browser-import".into());
    thread.spawn(task).is_ok()
}

impl Imports {
    /// Returns false if the search could not start.
    pub fn look(&mut self, bus: &Events) -> bool {
        if self.looking {
            return true;
        }
        let bus = bus.clone();
        self.looking = worker(move || bus.send(Event::Import(Found::Browsers(detect()))));
        self.looking
    }

    pub fn found(&mut self, sources: Vec<Source>) -> Vec<BrowserProfile> {
        self.looking = false;
        self.sources = sources.into();
        let entry = |source: &Source| BrowserProfile {
            name: name(source),
            bookmarks: source.available().bookmarks,
            history: source.available().history,
        };
        self.sources.iter().map(entry).collect()
    }

    /// Returns what to tell the user.
    pub fn start(
        &mut self,
        bus: &Events,
        browser: usize,
        bookmarks: bool,
        history: bool,
    ) -> String {
        if self.running.is_some() {
            return "Ferrum is still importing. Try again in a moment.".into();
        }
        let Some(source) = self.sources.get(browser) else {
            return "This browser is no longer there.".into();
        };
        let name = name(source);
        self.request += 1;
        let (request, sources, bus) = (self.request, self.sources.clone(), bus.clone());
        let started = worker(move || {
            let chosen = Selection { bookmarks, history };
            let read = sources[browser].read(chosen, |_| {});
            bus.send(Event::Import(Found::Library(request, read)));
        });
        if !started {
            return "The import could not start.".into();
        }
        let text = format!("Importing from {name}…");
        self.running = Some(Running { name, history });
        text
    }

    /// The history was cleared. What comes from before must not appear in it again.
    pub fn history_cleared(&mut self) {
        if self.running.as_ref().is_some_and(|r| r.history) {
            self.request += 1;
            self.running = None;
        }
    }

    /// The name of the browser if this answer is still wanted.
    pub fn finish(&mut self, request: u64) -> Option<Arc<str>> {
        if request != self.request {
            return None;
        }
        self.running.take().map(|r| r.name)
    }
}

/// One sentence about a kind of data. `None` if the user did not choose it.
fn sentence(report: &Report, browser: &str, one: &str, many: &str) -> Option<String> {
    Some(match report.status {
        Status::NotSelected => return None,
        Status::Failed(Issue::InUse) => {
            format!("Close {browser} completely to import its {many}.")
        }
        Status::Failed(Issue::TooLarge) => format!("The {many} of {browser} are too large."),
        Status::Failed(_) => format!("The {many} of {browser} could not be read."),
        Status::Read => {
            let mut text = match (report.added, report.duplicates) {
                (0, 0) => format!("There were no {many} to import."),
                (0, _) => format!("All {many} are already here."),
                (1, _) => format!("Imported 1 {one}."),
                (n, _) => format!("Imported {n} {many}."),
            };
            if report.truncated {
                text += " The limit is reached.";
            }
            text
        }
    })
}

/// What the import did, in words.
pub fn summary(browser: &str, bookmarks: &Report, history: &Report) -> String {
    let parts = [
        sentence(bookmarks, browser, "bookmark", "bookmarks"),
        sentence(history, browser, "visited page", "visited pages"),
    ];
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(added: usize, duplicates: usize) -> Report {
        Report {
            status: Status::Read,
            added,
            duplicates,
            ..Report::default()
        }
    }

    #[test]
    fn the_summary_names_successes_and_reasons() {
        let none = Report::default();
        let busy = Report {
            status: Status::Failed(Issue::InUse),
            ..none
        };
        assert_eq!(
            summary("Brave", &read(12, 1), &busy),
            "Imported 12 bookmarks. Close Brave completely to import its visited pages."
        );
        assert_eq!(
            summary("Brave", &none, &read(1, 0)),
            "Imported 1 visited page."
        );
        assert_eq!(
            summary("Brave", &read(0, 3), &read(0, 0)),
            "All bookmarks are already here. There were no visited pages to import."
        );
    }

    #[test]
    fn a_cleared_history_cancels_an_import_of_history_only() {
        for history in [true, false] {
            let mut imports = Imports {
                request: 4,
                running: Some(Running {
                    name: "Brave".into(),
                    history,
                }),
                ..Imports::default()
            };
            imports.history_cleared();
            assert_eq!(imports.finish(4).is_some(), !history);
            assert_eq!(imports.finish(4), None);
        }
    }
}
