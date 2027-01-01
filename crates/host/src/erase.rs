//! Clearing browsing data. What Chromium can clear while it runs is cleared at once and
//! confirmed by Chromium. Traces it only keeps in files are erased while it does not run.
use crate::events::{Event, Events};
use cef::*;
use ferrum_contract::ClearData;
use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

/// Asks for erasing files as soon as Chromium does not run.
const MARK: &str = "erase.txt";

/// A part that reports back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    History,
    Cookies,
    SiteData,
    Cache,
}

pub struct Report {
    pub part: Part,
    pub success: bool,
    /// Removed cookies or cleared sites.
    pub count: i32,
}

/// One request of the user, until the last part has reported.
#[derive(Default)]
pub struct Clearing {
    waiting: Vec<Part>,
    done: Vec<Part>,
    cookies: i32,
    sites: i32,
    failed: bool,
    /// The data of unknown sites waits for the end of Chromium.
    later: bool,
}

impl Clearing {
    pub fn new(parts: Vec<Part>, later: bool) -> Self {
        Self {
            later,
            waiting: parts,
            ..Default::default()
        }
    }

    /// The result to show after the last report.
    pub fn report(&mut self, report: &Report) -> Option<String> {
        let at = self.waiting.iter().position(|p| *p == report.part)?;
        self.waiting.swap_remove(at);
        if report.success {
            self.done.push(report.part);
            match report.part {
                Part::Cookies => self.cookies += report.count,
                Part::SiteData => self.sites += report.count,
                _ => {}
            }
        } else {
            self.failed = true;
        }
        self.waiting.is_empty().then(|| self.summary())
    }

    fn summary(&self) -> String {
        let count = |n, one| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        let cookies = count(self.cookies, "cookie");
        let sites = format!("the data of {}", count(self.sites, "site"));
        let mut names: Vec<&str> = Vec::new();
        for (part, name) in [
            (Part::History, "the history"),
            (Part::Cookies, &cookies),
            (Part::SiteData, &sites),
            (Part::Cache, "cached files"),
        ] {
            if self.done.contains(&part) {
                names.push(name);
            }
        }
        let list = match names.split_last() {
            None => return "Nothing could be cleared.".into(),
            Some((last, [])) => (*last).to_owned(),
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        };
        let rest = if self.failed {
            " Something else could not be cleared."
        } else if self.later {
            " Other site data goes when Ferrum closes."
        } else {
            ""
        };
        format!("Cleared {list}.{rest}")
    }
}

fn send(bus: &Events, part: Part, success: bool, count: i32) {
    bus.send(Event::Cleared(Report {
        part,
        success,
        count,
    }));
}

wrap_delete_cookies_callback! {
    struct CookiesGone { bus: Events }
    impl DeleteCookiesCallback {
        fn on_complete(&self, count: i32) { send(&self.bus, Part::Cookies, true, count); }
    }
}

wrap_completion_callback! {
    struct CacheGone { bus: Events }
    impl CompletionCallback {
        fn on_complete(&self) { send(&self.bus, Part::Cache, true, 0); }
    }
}

pub fn cookies(bus: &Events) {
    let started = cookie_manager_get_global_manager(None).is_some_and(|manager| {
        manager.delete_cookies(None, None, Some(&mut CookiesGone::new(bus.clone()))) != 0
    });
    if !started {
        send(bus, Part::Cookies, false, 0);
    }
}

/// Whether a cookie with this domain is one of a host, of its parents or of its children.
fn belongs(domain: &str, host: &str) -> bool {
    let domain = domain.trim_start_matches('.');
    let inside = |a: &str, b: &str| {
        a.strip_suffix(b)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    !domain.is_empty() && (inside(host, domain) || inside(domain, host))
}

/// Chromium has no call for the end of a visit. It lets go of the visitor instead.
struct Tally {
    bus: Events,
    count: AtomicI32,
}

wrap_completion_callback! {
    struct Flushed { bus: Events, count: i32 }
    impl CompletionCallback {
        fn on_complete(&self) { send(&self.bus, Part::Cookies, true, self.count); }
    }
}

impl Drop for Tally {
    fn drop(&mut self) {
        let mut done = Flushed::new(self.bus.clone(), self.count.load(Ordering::Relaxed));
        // The answer comes after the deletions, which use the same channel.
        if cookie_manager_get_global_manager(None)
            .is_none_or(|manager| manager.flush_store(Some(&mut done)) == 0)
        {
            send(&self.bus, Part::Cookies, false, 0);
        }
    }
}

wrap_cookie_visitor! {
    struct OfSite { host: String, tally: Arc<Tally> }
    impl CookieVisitor {
        fn visit(&self, cookie: Option<&Cookie>, _count: i32, _total: i32, delete: Option<&mut i32>) -> i32 {
            if let (Some(cookie), Some(delete)) = (cookie, delete)
                && belongs(&cookie.domain.to_string(), &self.host) {
                *delete = 1;
                self.tally.count.fetch_add(1, Ordering::Relaxed);
            }
            1
        }
    }
}

/// Cookies that pages of this host can read.
pub fn cookies_of(bus: &Events, host: &str) {
    let tally = Arc::new(Tally {
        bus: bus.clone(),
        count: AtomicI32::new(0),
    });
    if let Some(manager) = cookie_manager_get_global_manager(None) {
        manager.visit_all_cookies(Some(&mut OfSite::new(host.to_owned(), tally)));
    }
}

pub fn cache(bus: &Events) {
    match request_context_get_global_context() {
        Some(context) => context.clear_http_cache(Some(&mut CacheGone::new(bus.clone()))),
        None => send(bus, Part::Cache, false, 0),
    }
}

/// Protocol numbers of our requests, away from those of anybody else.
const FIRST: i32 = 7000;

/// Answers that are still missing, and whether all others were good.
struct Requests {
    waiting: usize,
    success: bool,
    sites: i32,
}

thread_local! {
    /// The observer of the running requests. Dropping it detaches it from the page.
    static OBSERVER: RefCell<Option<Registration>> = const { RefCell::new(None) };
    static REQUESTS: Cell<Option<Requests>> = const { Cell::new(None) };
}

/// Counts this many answers. The last one ends the requests.
fn answer(bus: &Events, answers: usize, success: bool) {
    let Some(mut open) = REQUESTS.take() else {
        return;
    };
    open.waiting = open.waiting.saturating_sub(answers);
    open.success &= success;
    if open.waiting == 0 {
        send(bus, Part::SiteData, open.success, open.sites);
    } else {
        REQUESTS.set(Some(open));
    }
}

wrap_dev_tools_message_observer! {
    struct SiteDataGone { bus: Events }
    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(&self, _browser: Option<&mut Browser>, id: i32, success: i32,
            _result: Option<&[u8]>) {
            if id >= FIRST { answer(&self.bus, 1, success != 0); }
        }
        fn on_dev_tools_agent_detached(&self, _browser: Option<&mut Browser>) {
            answer(&self.bus, usize::MAX, false);
        }
    }
}

/// What these origins store. CEF only offers this through the protocol of its developer
/// tools, inside this process and without any port, and only for one origin at a time.
/// Any page will do for the requests.
pub fn site_data(bus: &Events, host: Option<BrowserHost>, origins: &[String]) {
    REQUESTS.set(Some(Requests {
        waiting: origins.len().max(1),
        success: true,
        sites: origins.len() as i32,
    }));
    if origins.is_empty() {
        return answer(bus, 1, true);
    }
    let Some(host) = host else {
        return answer(bus, usize::MAX, false);
    };
    OBSERVER.set(host.add_dev_tools_message_observer(Some(&mut SiteDataGone::new(bus.clone()))));
    let text = |s: &str| CefString::from(s);
    for (id, origin) in (FIRST..).zip(origins) {
        let started = dictionary_value_create().is_some_and(|mut parameters| {
            parameters.set_string(Some(&text("origin")), Some(&text(origin)));
            parameters.set_string(Some(&text("storageTypes")), Some(&text("all")));
            let method = text("Storage.clearDataForOrigin");
            host.execute_dev_tools_method(id, Some(&method), Some(&mut parameters)) != 0
        });
        if !started {
            answer(bus, 1, false);
        }
    }
}

/// Lets go of the page after its answer.
pub fn release() {
    OBSERVER.take();
}

/// Traces of visited pages in files of Chromium, relative to its folder.
const HISTORY: &[&str] = &[
    "Default/History",
    "Default/History-journal",
    "Default/Top Sites",
    "Default/Top Sites-journal",
    "Default/Favicons",
    "Default/Favicons-journal",
    "Default/Visited Links",
    "Default/DIPS",
    "Default/DIPS-journal",
    "Default/Network Action Predictor",
    "Default/Network Action Predictor-journal",
    "Default/Site Characteristics Database",
    "Default/Segmentation Platform",
    "Default/Sessions",
    "segmentation_platform",
];
const COOKIES: &[&str] = &["Default/Network"];
const STORAGE: &[&str] = &[
    "Default/Local Storage",
    "Default/Session Storage",
    "Default/IndexedDB",
    "Default/Service Worker",
    "Default/File System",
    "Default/WebStorage",
    "Default/databases",
    "Default/blob_storage",
    "Default/SharedStorage",
    "Default/SharedStorage-journal",
    "Default/InterestGroups",
    "Default/InterestGroups-journal",
    "Default/PrivateAggregation",
    "Default/PrivateAggregation-journal",
    "Default/BudgetDatabase",
];
const CACHE: &[&str] = &[
    "Default/Cache",
    "Default/Code Cache",
    "Default/GPUCache",
    "Default/DawnGraphiteCache",
    "Default/DawnWebGPUCache",
    "Default/Shared Dictionary",
];

fn remove(path: &Path) -> io::Result<()> {
    let result = match fs::symlink_metadata(path) {
        Ok(kind) if kind.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) => Err(e),
    };
    match result {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Removes lists about single sites from the settings of Chromium.
fn forget_sites(root: &Path, lists: &[&str]) -> io::Result<()> {
    let path = root.join("Default/Preferences");
    let text = match fs::read(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    // Chromium handles an unreadable file itself.
    let Ok(mut all) = serde_json::from_slice::<serde_json::Value>(&text) else {
        return Ok(());
    };
    if let Some(list) = all
        .pointer_mut("/profile/content_settings/exceptions")
        .and_then(|v| v.as_object_mut())
    {
        let before = list.len();
        for name in lists {
            list.remove(*name);
        }
        if list.len() != before {
            let mut file = tempfile::NamedTempFile::new_in(root.join("Default"))?;
            serde_json::to_writer(&mut file, &all)?;
            file.persist(&path).map_err(|e| e.error)?;
        }
    }
    Ok(())
}

const LATER_HISTORY: &str = "history";
const LATER_STORAGE: &str = "storage";

/// Remembers what has to go once Chromium has ended, even if this browser ends badly.
pub fn schedule(root: &Path, history: bool, storage: bool) -> io::Result<()> {
    let history = history || scheduled(root, LATER_HISTORY);
    let storage = storage || scheduled(root, LATER_STORAGE);
    let mut text = String::new();
    for (on, line) in [(history, LATER_HISTORY), (storage, LATER_STORAGE)] {
        if on {
            text.push_str(line);
            text.push('\n');
        }
    }
    fs::write(root.join(MARK), text)
}

fn scheduled(root: &Path, what: &str) -> bool {
    fs::read_to_string(root.join(MARK)).is_ok_and(|text| text.lines().any(|line| line == what))
}

/// Ferrum once let Chromium keep a history of its own.
fn has_old_history(root: &Path) -> bool {
    root.join("Default/History").exists()
        && fs::read_to_string(root.join("Default/Preferences"))
            .is_ok_and(|text| !text.contains("\"saving_disabled\":true"))
}

/// Erases these kinds of data and what was scheduled. Only call this while Chromium does
/// not run.
pub fn finish(root: &Path, mut what: ClearData) -> io::Result<()> {
    what.history |= scheduled(root, LATER_HISTORY) || has_old_history(root);
    let storage = what.cookies || scheduled(root, LATER_STORAGE);
    let mut result = Ok(());
    for (on, list) in [
        (what.history, HISTORY),
        (what.cookies, COOKIES),
        (storage, STORAGE),
        (what.cache, CACHE),
    ] {
        for path in list.iter().filter(|_| on) {
            result = result.and(remove(&root.join(path)));
        }
    }
    if what.history {
        // Chromium counts visits there.
        result = result.and(forget_sites(root, &["site_engagement", "media_engagement"]));
    }
    if storage {
        let lists: Vec<&str> = crate::permissions::lists().collect();
        result = result.and(forget_sites(root, &lists));
    }
    // A helper process can hold a file for a moment. The next start tries again.
    result?;
    remove(&root.join(MARK))
}
