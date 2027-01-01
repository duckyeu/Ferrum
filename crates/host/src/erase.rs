//! Clearing browsing data. What Chromium can clear while it runs is cleared at once and
//! confirmed by Chromium. Traces it only keeps in files are erased while it does not run.
use crate::events::{Event, Events};
use cef::*;
use ferrum_contract::ClearData;
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, Weak};

/// Asks for erasing files as soon as Chromium does not run.
const MARK: &str = "erase.txt";

/// A part that reports back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    History,
    Cookies,
    SignIns,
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

    /// Notes a part that is done without a report of its own.
    pub fn also(&mut self, success: bool) {
        self.failed |= !success;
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
        fn on_complete(&self, count: i32) { send(&self.bus, Part::Cookies, count >= 0, count.max(0)); }
    }
}

wrap_completion_callback! {
    struct CacheGone { bus: Events }
    impl CompletionCallback {
        fn on_complete(&self) { send(&self.bus, Part::Cache, true, 0); }
    }
}

wrap_completion_callback! {
    struct SignInsGone { bus: Events }
    impl CompletionCallback {
        fn on_complete(&self) { send(&self.bus, Part::SignIns, true, 0); }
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

/// Names and passwords that servers asked for. Chromium keeps them in memory for all sites
/// together. CEF crashes without a callback, although its header allows that.
pub fn sign_ins(bus: &Events) {
    match request_context_get_global_context() {
        Some(context) => {
            context.clear_http_auth_credentials(Some(&mut SignInsGone::new(bus.clone())));
        }
        None => send(bus, Part::SignIns, false, 0),
    }
}

/// CEF prefixes domain cookies with a dot. A host-only cookie never
/// belongs to the target's parents, siblings or children.
fn belongs(domain: &str, host: &str) -> bool {
    if domain.is_empty() || host.is_empty() {
        return false;
    }
    if let Some(parent) = domain.strip_prefix('.') {
        return !parent.is_empty() && (host == parent || host.ends_with(domain));
    }
    domain == host
}

/// Chromium has no call for the end of a visit. It lets go of the visitor instead.
struct Tally {
    bus: Events,
    count: AtomicI32,
    submitted: AtomicBool,
}

wrap_completion_callback! {
    struct Flushed { bus: Events, count: i32 }
    impl CompletionCallback {
        fn on_complete(&self) { send(&self.bus, Part::Cookies, true, self.count); }
    }
}

impl Drop for Tally {
    fn drop(&mut self) {
        if !self.submitted.load(Ordering::Acquire) {
            send(&self.bus, Part::Cookies, false, 0);
            return;
        }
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
        submitted: AtomicBool::new(false),
    });
    if let Some(manager) = cookie_manager_get_global_manager(None) {
        // Keep the last reference here until Chromium accepts the request.
        let accepted =
            manager.visit_all_cookies(Some(&mut OfSite::new(host.to_owned(), tally.clone())));
        tally.submitted.store(accepted != 0, Ordering::Release);
    }
}

pub fn cache(bus: &Events) {
    match request_context_get_global_context() {
        Some(context) => context.clear_http_cache(Some(&mut CacheGone::new(bus.clone()))),
        None => send(bus, Part::Cache, false, 0),
    }
}

/// A DevTools observer sees unrelated traffic as well. Match the precise IDs
/// allocated by Chromium for this operation. Count each result at most once.
#[derive(Default)]
struct Replies {
    waiting: HashSet<i32>,
    failed: bool,
    dispatched: bool,
    finished: bool,
}

impl Replies {
    fn submitted(&mut self, id: i32) {
        if id <= 0 || !self.waiting.insert(id) {
            self.failed = true;
        }
    }

    fn result(&mut self, id: i32, ok: bool) {
        if self.waiting.remove(&id) {
            self.failed |= !ok;
        }
    }

    fn complete(&mut self) -> Option<bool> {
        if self.finished || !self.dispatched || !self.waiting.is_empty() {
            return None;
        }
        self.finished = true;
        Some(!self.failed)
    }

    fn abort(&mut self) {
        self.failed = true;
        self.dispatched = true;
        self.waiting.clear();
    }
}

struct Batch {
    bus: Events,
    sites: i32,
    replies: Mutex<Replies>,
}

impl Batch {
    fn update(&self, change: impl FnOnce(&mut Replies)) {
        let result = {
            let mut replies = self.replies.lock().unwrap_or_else(|e| e.into_inner());
            if replies.finished {
                return;
            }
            change(&mut replies);
            replies.complete()
        };
        if let Some(ok) = result {
            send(&self.bus, Part::SiteData, ok, self.sites);
        }
    }
}

thread_local! {
    static OBSERVER: RefCell<Option<Registration>> = const { RefCell::new(None) };
}

wrap_dev_tools_message_observer! {
    struct SiteDataGone { batch: Arc<Batch> }
    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(&self, _browser: Option<&mut Browser>, id: i32, success: i32,
            _result: Option<&[u8]>) {
            self.batch.update(|pending| pending.result(id, success != 0));
        }
        fn on_dev_tools_agent_detached(&self, _browser: Option<&mut Browser>) {
            self.batch.update(Replies::abort);
        }
    }
}

wrap_task! {
    struct Deadline { pending: Weak<Batch> }
    impl Task {
        fn execute(&self) {
            if let Some(batch) = self.pending.upgrade() { batch.update(Replies::abort); }
        }
    }
}

/// Clear named origins through the in-process protocol. Missing registrations,
/// rejections and a lost page are failures, never a successful zero count.
pub fn site_data(bus: &Events, host: Option<BrowserHost>, origins: &[String]) {
    if origins.is_empty() {
        return send(bus, Part::SiteData, true, 0);
    }
    let Some(host) = host else {
        return send(bus, Part::SiteData, false, 0);
    };
    let batch = Arc::new(Batch {
        bus: bus.clone(),
        sites: origins.len() as i32,
        replies: Mutex::default(),
    });
    let Some(registration) =
        host.add_dev_tools_message_observer(Some(&mut SiteDataGone::new(batch.clone())))
    else {
        return send(bus, Part::SiteData, false, 0);
    };
    OBSERVER.set(Some(registration));
    let text = |s: &str| CefString::from(s);
    let method = text("Storage.clearDataForOrigin");
    for origin in origins {
        let id = dictionary_value_create().map_or(0, |mut parameters| {
            if parameters.set_string(Some(&text("origin")), Some(&text(origin))) == 0
                || parameters.set_string(Some(&text("storageTypes")), Some(&text("all"))) == 0
            {
                return 0;
            }
            host.execute_dev_tools_method(0, Some(&method), Some(&mut parameters))
        });
        batch.update(|pending| pending.submitted(id));
    }
    batch.update(|pending| pending.dispatched = true);
    let mut timer = Deadline::new(Arc::downgrade(&batch));
    if post_delayed_task(ThreadId::UI, Some(&mut timer), 15_000) == 0 {
        batch.update(Replies::abort);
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

/// All paths below are fixed names under Chromium or Chromium/Default.
/// A redirected directory must never turn site cleanup into an operation on
/// another tree. Check both ancestors and the leaf before any deletion.
fn ordinary(path: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    match fs::symlink_metadata(path) {
        Ok(info) if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
            Err(io::ErrorKind::InvalidData.into())
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn remove(path: &Path) -> io::Result<()> {
    ordinary(path)?;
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
    let source = match fs::File::open(&path) {
        Ok(source) => source,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut text = Vec::new();
    source.take(LIMIT + 1).read_to_end(&mut text)?;
    if text.len() as u64 > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut all = serde_json::from_slice::<serde_json::Value>(&text)?;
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
            file.as_file().sync_all()?;
            file.persist(&path).map_err(|e| e.error)?;
        }
    }
    Ok(())
}

const LATER_HISTORY: &str = "history";
const LATER_STORAGE: &str = "storage";

/// Remembers what has to go once Chromium has ended, even if this browser ends badly.
pub fn schedule(root: &Path, history: bool, storage: bool) -> io::Result<()> {
    if !history && !storage {
        return Ok(());
    }
    ordinary(root)?;
    let (past_history, past_storage) = scheduled(root)?;
    let history = history || past_history;
    let storage = storage || past_storage;
    let mut text = String::new();
    for (on, line) in [(history, LATER_HISTORY), (storage, LATER_STORAGE)] {
        if on {
            text.push_str(line);
            text.push('\n');
        }
    }
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(root.join(MARK)).map_err(|e| e.error)?;
    Ok(())
}

fn scheduled(root: &Path) -> io::Result<(bool, bool)> {
    let path = root.join(MARK);
    ordinary(&path)?;
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((false, false)),
        Err(e) => return Err(e),
    };
    let mut text = String::new();
    file.take(129).read_to_string(&mut text)?;
    if text.len() > 128 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let (mut history, mut storage) = (false, false);
    for line in text.lines() {
        match line {
            LATER_HISTORY => history = true,
            LATER_STORAGE => storage = true,
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
    Ok((history, storage))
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
    ordinary(root)?;
    ordinary(&root.join("Default"))?;
    ordinary(&root.join("Default/Preferences"))?;
    let (history, storage) = scheduled(root)?;
    what.history |= history || has_old_history(root);
    let storage = what.cookies || storage;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_cookie_selection_respects_host_only_scope_and_label_boundaries() {
        for domain in ["maps.example.test", ".maps.example.test", ".example.test"] {
            assert!(belongs(domain, "maps.example.test"));
        }
        for domain in [
            "example.test",
            "login.maps.example.test",
            ".login.maps.example.test",
            ".ample.test",
            "maps.example.test.other",
            "",
            ".",
        ] {
            assert!(!belongs(domain, "maps.example.test"));
        }
    }

    #[test]
    fn count_only_outstanding_requests_and_finish_once() {
        let mut pending = Replies::default();
        pending.submitted(71);
        pending.submitted(80);
        pending.dispatched = true;
        pending.result(7001, true);
        pending.result(71, true);
        pending.result(71, false);
        assert_eq!(pending.complete(), None);
        pending.result(80, true);
        assert_eq!(pending.complete(), Some(true));
        pending.abort();
        assert_eq!(pending.complete(), None);
    }

    #[test]
    fn dispatch_and_observer_failures_never_look_like_success() {
        for id in [0, 5] {
            let mut pending = Replies::default();
            pending.submitted(5);
            pending.submitted(id);
            pending.dispatched = true;
            pending.result(5, true);
            assert_eq!(pending.complete(), Some(false));
        }
        let mut pending = Replies::default();
        pending.submitted(1);
        pending.abort();
        assert_eq!(pending.complete(), Some(false));
    }

    #[test]
    fn durable_cleanup_merges_requests_preserves_other_files_and_refuses_bad_markers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for entry in ["Default/Local Storage", "Default/Cache", "Default/Sessions"] {
            fs::create_dir_all(root.join(entry)).unwrap();
        }
        let mark = root.join(MARK);
        fs::write(&mark, "unknown").unwrap();
        assert!(schedule(root, true, false).is_err());
        assert!(finish(root, ClearData::default()).is_err());
        assert!(root.join("Default/Sessions").is_dir());
        fs::remove_file(&mark).unwrap();
        schedule(root, true, false).unwrap();
        schedule(root, false, true).unwrap();
        assert_eq!(scheduled(root).unwrap(), (true, true));
        finish(root, ClearData::default()).unwrap();
        assert!(!mark.exists());
        assert!(!root.join("Default/Sessions").exists());
        assert!(!root.join("Default/Local Storage").exists());
        assert!(root.join("Default/Cache").is_dir());
    }
}
