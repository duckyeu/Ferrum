//! What the address bar offers while the user types. Everything comes from this profile:
//! open tabs, bookmarks, history and Ferrum's own pages. Nothing is sent anywhere
//! before Enter.
use crate::filter;
use ferrum_contract::{Bookmark, Command, Page, PageVisit, Snapshot, Tab};
use ferrum_core::bangs;
use ferrum_core::navigation::{Intent, internal_url, understand};
use ferrum_ui::editor::Editor;
use ferrum_ui::geom::Rect;
use std::collections::HashSet;
use std::ops::Range;

pub const ROWS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Address,
    Search,
    Tab,
    Bookmark,
    History,
    Page,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub kind: Kind,
    pub title: String,
    pub detail: String,
    pub action: Command,
    /// What the field shows while this row is chosen with the arrow keys.
    pub text: String,
}

/// The address without its scheme, as people read it, and the range of the host.
pub fn readable(url: &str) -> (&str, Range<usize>) {
    let text = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let host = text.find(['/', '?', '#']).unwrap_or(text.len());
    let text = if text.len() == host + 1 {
        &text[..host]
    } else {
        text
    };
    (text, 0..host)
}

pub fn host(url: &str) -> &str {
    let (text, host) = readable(url);
    &text[host]
}

fn bare(url: &str) -> &str {
    let text = readable(url).0;
    text.strip_prefix("www.").unwrap_or(text)
}

pub const PAGES: [(Page, &str); 6] = [
    (Page::Settings, "Settings"),
    (Page::History, "History"),
    (Page::Bookmarks, "Bookmarks"),
    (Page::Downloads, "Downloads"),
    (Page::Performance, "Performance"),
    (Page::Passwords, "Passwords"),
];

/// How well a page answers a query, or `None` when a word is missing.
fn rate(words: &[String], title: &str, address: &str) -> Option<u32> {
    let title = title.to_lowercase();
    let address = address.to_lowercase();
    words
        .iter()
        .map(|word| {
            let word = word.as_str();
            let starts = |text: &str, separators: &[char]| {
                text.match_indices(word)
                    .any(|(i, _)| i == 0 || text[..i].ends_with(separators))
            };
            if address.starts_with(word) {
                Some(60)
            } else if starts(&title, &[' ', '-', '/', '(', '"', '.', ':']) {
                Some(40)
            } else if starts(&address, &['.', '/', '-', '=', '?', '&', '_']) {
                Some(25)
            } else if title.contains(word) || address.contains(word) {
                Some(10)
            } else {
                None
            }
        })
        .sum()
}

/// The first entry is always what Enter does with the text as typed.
pub fn suggest(typed: &str, view: &Snapshot) -> Vec<Suggestion> {
    let mut list = Vec::new();
    let first = match understand(typed) {
        Some(Intent::Search(query)) => {
            let bang = bangs::find(query);
            let engine = bangs::name(view.settings.search, &view.search_template);
            let (title, detail) = match &bang {
                Some(b) if b.words.is_empty() => (b.name, format!("Open with !{}", b.shortcut)),
                Some(b) => (b.words.as_str(), format!("Search {}", b.name)),
                None => (query, format!("Search {engine}")),
            };
            Some(Suggestion {
                kind: Kind::Search,
                title: title.to_owned(),
                detail,
                action: Command::Submit(typed.to_owned()),
                text: typed.to_owned(),
            })
        }
        Some(Intent::Address(url)) => Some(Suggestion {
            kind: Kind::Address,
            title: readable(url.as_str()).0.to_owned(),
            detail: "Open address".into(),
            action: Command::Submit(typed.to_owned()),
            text: typed.to_owned(),
        }),
        Some(Intent::Page(page)) => Some(Suggestion {
            kind: Kind::Page,
            title: PAGES
                .iter()
                .find(|p| p.0 == page)
                .map_or("New tab", |p| p.1)
                .to_owned(),
            detail: "Ferrum page".into(),
            action: Command::Open(page),
            text: typed.to_owned(),
        }),
        None => None,
    };
    list.extend(first);
    let words = filter::words(typed);
    if words.is_empty() {
        return list;
    }
    /// Suggestions are only built for the best matches of a long history.
    enum Source<'a> {
        Tab(&'a Tab),
        Bookmark(&'a Bookmark),
        History(&'a PageVisit),
        Page(Page, &'static str),
    }
    let mut found: Vec<(u32, Source)> = Vec::new();
    let mut add = |title: &str, url: &str, bonus: u32, source| {
        if filter::all(&words, &[title, url])
            && let Some(score) = rate(&words, title, url)
        {
            found.push((score + bonus, source));
        }
    };
    for tab in view.tabs.iter().filter(|t| t.id != view.active) {
        if tab.page == Page::Web {
            add(&tab.title, bare(&tab.url), 14, Source::Tab(tab));
        }
    }
    for link in view.bookmarks.iter() {
        add(&link.title, bare(&link.url), 12, Source::Bookmark(link));
    }
    for (age, visit) in view.history.iter().enumerate() {
        let recent = 10_u32.saturating_sub(age as u32 / 8);
        add(
            &visit.title,
            bare(&visit.url),
            recent,
            Source::History(visit),
        );
    }
    for (page, name) in PAGES {
        let url = internal_url(page).unwrap_or_default();
        add(name, url, 4, Source::Page(page, name));
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut seen: HashSet<String> = list.iter().map(|s| s.title.to_lowercase()).collect();
    for (_, source) in found {
        if list.len() == ROWS {
            break;
        }
        let submit = |url: &str| Command::Submit(url.to_owned());
        let (kind, title, url, action) = match source {
            Source::Tab(t) => (Kind::Tab, &*t.title, &*t.url, Command::Select(t.id)),
            Source::Bookmark(l) => (Kind::Bookmark, &*l.title, &*l.url, submit(&l.url)),
            Source::History(v) => (Kind::History, &*v.title, &*v.url, submit(&v.url)),
            Source::Page(page, name) => (
                Kind::Page,
                name,
                internal_url(page).unwrap_or_default(),
                Command::Open(page),
            ),
        };
        let detail = readable(url).0;
        // The same page can be open, bookmarked and in the history.
        if seen.insert(detail.to_lowercase()) {
            list.push(Suggestion {
                kind,
                title: title.to_owned(),
                detail: detail.to_owned(),
                action,
                text: url.to_owned(),
            });
        }
    }
    list
}

/// The rest of a known address that starts with the typed text, and where it leads.
/// Hosts are completed first and paths only once the user reached them.
pub fn complete(typed: &str, view: &Snapshot) -> Option<(String, String)> {
    if typed.is_empty() || typed.contains(char::is_whitespace) || typed.contains("://") {
        return None;
    }
    let known = view
        .bookmarks
        .iter()
        .map(|l| l.url.as_str())
        .chain(view.history.iter().map(|v| &*v.url));
    for url in known {
        let full = readable(url).0;
        for text in [full, bare(url)] {
            if text.len() <= typed.len()
                || !text.is_char_boundary(typed.len())
                || !text[..typed.len()].eq_ignore_ascii_case(typed)
            {
                continue;
            }
            let host = text.find(['/', '?', '#']).unwrap_or(text.len());
            let end = if typed.len() <= host {
                host
            } else {
                text.len()
            };
            let start = url.len() - url.trim_end_matches('/').len();
            let whole = url.find(text).unwrap_or(0) + end;
            let target = if end == text.len() {
                url[..(whole + start).min(url.len())].to_owned()
            } else {
                format!("{}/", &url[..whole])
            };
            if end > typed.len() {
                return Some((text[typed.len()..end].to_owned(), target));
            }
        }
    }
    None
}

/// The address field with its list.
#[derive(Default)]
pub struct Omnibox {
    pub editor: Editor,
    pub list: Vec<Suggestion>,
    pub chosen: usize,
    pub open: bool,
    /// Where the list is shown.
    pub anchor: Rect,
    /// The user changed the text since the field got the focus.
    pub changed: bool,
    query: String,
    completed: Option<String>,
}

impl Omnibox {
    /// Shows a page address without the focus, and the name of a page of our own.
    pub fn rest(&mut self, url: &str) {
        let own = PAGES.iter().find(|p| internal_url(p.0) == Some(url));
        self.reset(own.map_or(readable(url).0, |p| p.1));
    }

    /// Shows the whole address, selected and ready to be replaced or copied.
    pub fn enter(&mut self, url: &str) {
        self.reset(url);
        self.editor.select_all();
    }

    fn reset(&mut self, text: &str) {
        self.editor.set(text);
        self.close();
        self.changed = false;
        self.query.clear();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.list.clear();
        self.chosen = 0;
        self.completed = None;
    }

    pub fn edited(&mut self, view: &Snapshot, anchor: Option<Rect>) {
        let typed = self.editor.typed().to_owned();
        let longer = typed.len() > self.query.len()
            && self.editor.caret() == typed.len()
            && self.editor.preedit().is_none();
        self.query.clone_from(&typed);
        self.changed = true;
        self.completed = None;
        if longer && let Some((ending, target)) = complete(&typed, view) {
            self.editor.propose(&ending);
            self.completed = Some(target);
        }
        self.list = suggest(self.editor.text(), view);
        if let Some(target) = &self.completed
            && let Some(first) = self.list.first_mut()
        {
            // The known address keeps its scheme.
            first.action = Command::Submit(target.clone());
        }
        self.chosen = 0;
        self.open = !self.list.is_empty();
        if let Some(anchor) = anchor {
            self.anchor = anchor;
        }
    }

    /// Moves through the list and shows the chosen entry in the field.
    pub fn step(&mut self, down: bool) -> bool {
        if !self.open {
            return false;
        }
        let count = self.list.len();
        self.chosen = (self.chosen + if down { 1 } else { count - 1 }) % count;
        let text = if self.chosen == 0 {
            self.query.clone()
        } else {
            self.list[self.chosen].text.clone()
        };
        self.editor.set(&text);
        true
    }

    /// What Enter does.
    pub fn accept(&self) -> Option<Command> {
        if let Some(chosen) = self.list.get(self.chosen).filter(|_| self.open) {
            return Some(chosen.action.clone());
        }
        let text = self.editor.text();
        (!text.trim().is_empty()).then(|| Command::Submit(text.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_contract::TabId;
    use std::sync::Arc;

    fn view() -> Snapshot {
        let link = |title: &str, url: &str| Bookmark {
            title: title.into(),
            url: url.into(),
            folder: String::new(),
        };
        let visit = |title: &str, url: &str| {
            Arc::new(PageVisit {
                title: title.into(),
                url: url.into(),
                ..Default::default()
            })
        };
        Snapshot {
            tabs: vec![
                Tab {
                    id: TabId(1),
                    page: Page::NewTab,
                    ..Tab::default()
                },
                Tab {
                    id: TabId(2),
                    page: Page::Web,
                    title: "Iron - Wikipedia".into(),
                    url: "https://en.wikipedia.org/wiki/Iron".into(),
                    ..Tab::default()
                },
            ],
            active: TabId(1),
            bookmarks: vec![link("The Rust Book", "https://doc.rust-lang.org/book/")].into(),
            history: vec![
                visit("Iron - Wikipedia", "https://en.wikipedia.org/wiki/Iron"),
                visit("Rust Programming Language", "https://www.rust-lang.org/"),
                visit("Router", "http://router.test/status?tab=1"),
            ]
            .into(),
            ..Snapshot::default()
        }
    }

    #[test]
    fn the_first_row_is_what_enter_does() {
        let view = view();
        let first = |text: &str| suggest(text, &view).into_iter().next();
        let search = first("iron oxide").unwrap();
        assert_eq!(search.kind, Kind::Search);
        assert_eq!(search.detail, "Search DuckDuckGo");
        assert_eq!(first("example.org").unwrap().kind, Kind::Address);
        assert_eq!(first("ferrum://settings").unwrap().kind, Kind::Page);
        assert!(first("javascript:alert(1)").is_none());
        assert!(first("").is_none());
    }

    #[test]
    fn matches_need_every_word_and_appear_once() {
        let view = view();
        let list = suggest("wiki iron", &view);
        let hits: Vec<_> = list.iter().filter(|s| s.title.contains("Iron")).collect();
        assert_eq!(hits.len(), 1, "open tab and history are the same page");
        assert_eq!(hits[0].action, Command::Select(TabId(2)));
        assert_eq!(suggest("wiki copper", &view).len(), 1);
        assert!(
            suggest("sett", &view)
                .iter()
                .any(|s| s.action == Command::Open(Page::Settings))
        );
    }

    #[test]
    fn hosts_complete_before_paths_and_keep_their_scheme() {
        let view = view();
        assert_eq!(
            complete("rou", &view),
            Some(("ter.test".into(), "http://router.test/".into()))
        );
        assert_eq!(
            complete("router.test/s", &view),
            Some((
                "tatus?tab=1".into(),
                "http://router.test/status?tab=1".into()
            ))
        );
        assert_eq!(
            complete("RUST", &view),
            Some(("-lang.org".into(), "https://www.rust-lang.org/".into()))
        );
        assert_eq!(
            complete("doc.rust-lang.org/b", &view),
            Some(("ook/".into(), "https://doc.rust-lang.org/book/".into()))
        );
        for text in ["", "rust book", "https://rou", "zzz", "rust-lang.org"] {
            assert_eq!(complete(text, &view), None, "{text}");
        }
    }

    #[test]
    fn typing_completes_and_erasing_does_not() {
        let view = view();
        let mut field = Omnibox::default();
        field.enter("");
        field.editor.insert("rou");
        field.edited(&view, None);
        assert_eq!(field.editor.text(), "router.test");
        assert_eq!(
            field.accept(),
            Some(Command::Submit("http://router.test/".into()))
        );
        field
            .editor
            .delete(true, ferrum_ui::editor::Unit::Character);
        field.edited(&view, None);
        assert_eq!(field.editor.text(), "rou");
        assert_eq!(field.accept(), Some(Command::Submit("rou".into())));
    }

    #[test]
    fn arrows_show_entries_and_return_to_the_typed_text() {
        let view = view();
        let mut field = Omnibox::default();
        field.enter("");
        field.editor.insert("iron");
        field.edited(&view, None);
        assert!(field.open && field.list.len() > 1);
        field.step(true);
        assert_eq!(field.editor.text(), "https://en.wikipedia.org/wiki/Iron");
        assert_eq!(field.accept(), Some(Command::Select(TabId(2))));
        field.step(false);
        assert_eq!(field.editor.text(), "iron");
        field.close();
        assert!(!field.step(true));
    }

    /// `cargo test --release -p ferrum-shell measure_typing -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn measure_typing() {
        let mut view = view();
        view.history = (0..20_000)
            .map(|i| {
                Arc::new(PageVisit {
                    title: format!("Article number {i} about iron, steel and rust - Example")
                        .into(),
                    url: format!(
                        "https://site{}.example.org/articles/2026/{i}?ref=list",
                        i % 700
                    )
                    .into(),
                    ..Default::default()
                })
            })
            .collect();
        for text in ["a", "iron", "steel 19999", "zzz"] {
            let mut times: Vec<_> = (0..9)
                .map(|_| {
                    let start = std::time::Instant::now();
                    let _ = (suggest(text, &view), complete(text, &view));
                    start.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            times.sort_by(f64::total_cmp);
            println!("typing '{text}': {:.2} ms", times[4]);
        }
    }

    #[test]
    fn addresses_read_without_scheme() {
        assert_eq!(readable("https://a.test/"), ("a.test", 0..6));
        assert_eq!(readable("http://a.test/x?y"), ("a.test/x?y", 0..6));
        assert_eq!(host("https://a.test:8080/x"), "a.test:8080");
    }
}
