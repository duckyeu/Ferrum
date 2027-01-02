//! Browser-owned tab metadata survives the lifetime of a Chromium browser.
//! There is one selected tab. A pinned prefix is preserved across every edit.
use crate::{
    bangs,
    bookmarks::{self, MAX_BOOKMARKS},
    groups, history,
    navigation::{
        Destination, WebUrl, bare_host, clean_title, host, internal_page, internal_url, origin,
        resolve,
    },
    privacy::{dns_server, downgrade, upgrade},
    profile::{
        MAX_AWAKE, MAX_TABS, MAX_TRAIL, MAX_UNPROTECTED, ProfileData, SavedTab, is_site,
        validated_settings,
    },
    sites::{MAX_PINS, sites},
    visits::{HistoryPosition, Visit},
};
use ferrum_contract::{
    Answer, Bookmark, BrowserProfile, ClearData, ClosedTab, Command, Cost, DAY, Download,
    DownloadAction, DownloadId, FindState, Freed, Group, History, Icon, Layout, Lifecycle, Link,
    Page, PageAction, PageVisit, Panel, PasswordAction, Permission, Reason, SearchEngine,
    SecureDns, Security, Settings, Snapshot, Tab, TabId, Update, UpdateAction,
};
mod asks;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

const CLOSED_LIMIT: usize = 25;
const MAX_ORIGINS: usize = 1000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Back,
    Forward,
}

/// Browser-specific effects executed on the CEF UI thread after model mutation.
pub enum Effect {
    None,
    FocusAddress,
    FocusContent,
    FocusFind,
    ShowMenu,
    Find {
        text: String,
        forward: bool,
        match_case: bool,
    },
    FindNext(bool),
    StopFind,
    Navigate(WebUrl),
    Travel(Direction),
    Reload {
        ignore_cache: bool,
    },
    Stop,
    Zoom(i8),
    Print,
    NewPrivateWindow,
    Close(TabId),
    ConfirmDiscard(TabId),
    Download(DownloadId, DownloadAction),
    ClearDownloads,
    InPage(PageAction),
    /// The page in front gives the screen back.
    LeaveFullscreen,
    ToggleTools,
    CloseWindow,
    FreeMemory,
    FindBrowsers,
    ImportFrom {
        browser: usize,
        bookmarks: bool,
        history: bool,
    },
    ImportBookmarks,
    ExportBookmarks,
    Show(Panel),
    /// What the model itself keeps is already gone. The engine keeps the rest, and only
    /// clears what sites store for origins that are named.
    Clear {
        what: ClearData,
        origins: Vec<String>,
    },
    ClearSite(WebUrl),
    Answer(u64, Answer),
    /// For the site of the selected tab.
    ResetPermission(Option<Permission>),
    Copy(String),
    Update(UpdateAction),
    Passwords(PasswordAction),
}

#[derive(Clone, Copy)]
enum Step {
    Chromium(Direction),
    Saved(Direction),
}

/// Replaying a saved URL creates an artificial entry in the opposite direction
/// inside Chromium. Only entries created after that boundary are live travel.
#[derive(Default)]
struct LiveSegment {
    boundary: Option<usize>,
    back: usize,
    forward: usize,
}

#[derive(Default)]
struct Trail {
    back: Vec<String>,
    forward: Vec<String>,
    /// Web tabs must prove that the current entry is safe to reload.
    recoverable: bool,
    document: Option<u64>,
    pending: Option<Step>,
    engine_back: bool,
    engine_forward: bool,
    segment: Option<LiveSegment>,
    position: Option<HistoryPosition>,
}

impl Trail {
    fn push(stack: &mut Vec<String>, url: &str) {
        if stack.len() >= MAX_TRAIL {
            stack.remove(0);
        }
        stack.push(url.to_owned());
    }

    fn commit(&mut self, from: &str, to: &str, safe: bool, position: Option<HistoryPosition>) {
        let step = self.pending.take();
        let advanced = position
            .zip(self.position)
            .is_some_and(|(now, old)| now.index > old.index);
        self.position = position;
        if from != to || step.is_some() || advanced {
            if matches!(step, Some(Step::Saved(_))) {
                self.segment = Some(LiveSegment {
                    boundary: position.map(|pos| pos.index),
                    ..Default::default()
                });
            } else if let Some(segment) = &mut self.segment {
                match step {
                    Some(Step::Chromium(Direction::Back)) => {
                        segment.back = segment.back.saturating_sub(1);
                        segment.forward += 1;
                    }
                    Some(Step::Chromium(Direction::Forward)) => {
                        segment.forward = segment.forward.saturating_sub(1);
                        segment.back += 1;
                    }
                    _ => {
                        segment.back += 1;
                        segment.forward = 0;
                    }
                }
            }
            let direction = step.map(|step| match step {
                Step::Chromium(dir) | Step::Saved(dir) => dir,
            });
            match direction {
                Some(Direction::Back) => {
                    // A CEF-only entry (e.g. POST) has no stored counterpart.
                    if matches!(step, Some(Step::Saved(_)))
                        || (safe && self.back.last().is_some_and(|s| s == to))
                    {
                        self.back.pop();
                    }
                    if self.recoverable {
                        Self::push(&mut self.forward, from);
                    }
                }
                Some(Direction::Forward) => {
                    if matches!(step, Some(Step::Saved(_)))
                        || (safe && self.forward.last().is_some_and(|s| s == to))
                    {
                        self.forward.pop();
                    }
                    if self.recoverable {
                        Self::push(&mut self.back, from);
                    }
                }
                None => {
                    if self.recoverable && (from != to || !safe) {
                        Self::push(&mut self.back, from);
                    }
                    self.forward.clear();
                }
            }
        }
        // A form or pushState may create a Chromium history item without a URL
        // change. Prefer its actual position over inference from address events.
        if let Some(segment) = &mut self.segment
            && let Some(boundary) = segment.boundary
            && let Some(pos) = position
        {
            segment.back = pos.index.saturating_sub(boundary);
            segment.forward = pos.total.saturating_sub(pos.index + 1);
        }
        self.recoverable = safe;
    }

    fn can_travel(&self, direction: Direction) -> bool {
        match direction {
            Direction::Back => self.engine_back && self.segment.as_ref().is_none_or(|s| s.back > 0),
            Direction::Forward => {
                self.engine_forward && self.segment.as_ref().is_none_or(|s| s.forward > 0)
            }
        }
    }

    fn reflect(&self, tab: &mut Tab) {
        tab.can_go_back = self.can_travel(Direction::Back) || !self.back.is_empty();
        tab.can_go_forward = self.can_travel(Direction::Forward) || !self.forward.is_empty();
    }
}

fn native(id: TabId, page: Page) -> Tab {
    let title = match page {
        Page::Settings => "Settings",
        Page::Bookmarks => "Bookmarks",
        Page::Downloads => "Downloads",
        Page::History => "History",
        Page::Performance => "Performance",
        Page::Passwords => "Passwords",
        _ => "New tab",
    };
    Tab {
        id,
        page,
        title: title.into(),
        url: internal_url(page).unwrap_or_default().into(),
        zoom_percent: 100,
        ..Tab::default()
    }
}

fn typed_scheme(input: &str, scheme: &str) -> bool {
    input
        .trim_start()
        .get(..scheme.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
}

fn is_unprotected(list: &HashSet<String>, url: &str) -> bool {
    host(url).is_some_and(|host| list.contains(bare_host(host)))
}

pub struct Tabs {
    view: Snapshot,
    next_id: u64,
    trails: HashMap<TabId, Trail>,
    closed: VecDeque<(u64, SavedTab)>,
    next_closed: u64,
    /// The last tab opened behind the selected one. The next one follows it.
    last_child: Option<TabId>,
    pins: Vec<Link>,
    initial_acceleration: bool,
    dirty: bool,
    /// Seconds since 1970 on the local clock.
    clock: fn() -> i64,
    initial_signal: bool,
    /// Addresses we made secure, until something loads.
    upgraded: HashMap<TabId, String>,
    /// Hosts that may be used without encryption until the browser ends.
    plain: HashSet<String>,
    unprotected: Arc<HashSet<String>>,
    /// For the next start only.
    resume: bool,
}

impl Tabs {
    pub fn new(profile: String, private: bool, data: ProfileData) -> Self {
        let mut tabs = Self {
            view: Snapshot {
                profile,
                private,
                settings: validated_settings(data.settings),
                bookmarks: if private {
                    Default::default()
                } else {
                    data.bookmarks
                },
                history: if private {
                    Default::default()
                } else {
                    data.history
                },
                awake: data.awake.into(),
                dns_template: data.dns_template.into(),
                search_template: data.search_template.into(),
                today: history::utc_clock().div_euclid(DAY),
                ..Default::default()
            },
            next_id: 1,
            trails: HashMap::new(),
            closed: VecDeque::new(),
            next_closed: 1,
            last_child: None,
            pins: if private { Vec::new() } else { data.pins },
            initial_acceleration: data.settings.hardware_acceleration,
            dirty: false,
            clock: history::utc_clock,
            initial_signal: data.settings.privacy_signal,
            upgraded: HashMap::new(),
            plain: HashSet::new(),
            unprotected: Arc::new(if private {
                HashSet::new()
            } else {
                data.unprotected.into_iter().collect()
            }),
            // Whoever goes back to the version before needs these tabs as well.
            resume: data.resume && !private,
        };
        let mut selected = None;
        if !private && (tabs.view.settings.restore_session || data.resume) {
            tabs.view.groups = data.groups.into();
            for (index, item) in data.tabs.into_iter().take(MAX_TABS).enumerate() {
                let id = tabs.insert(item);
                if index == data.active {
                    selected = Some(id);
                }
            }
            groups::repair(&mut tabs.view);
        }
        if tabs.view.tabs.is_empty() {
            tabs.insert(SavedTab::default());
        }
        let active = selected.unwrap_or(tabs.view.tabs[0].id);
        tabs.select(active);
        tabs.dirty = false;
        tabs
    }

    /// The host knows the time zone.
    pub fn set_clock(&mut self, clock: fn() -> i64) {
        self.clock = clock;
        self.now();
    }

    /// The history is read while the engine starts.
    pub fn set_history(&mut self, history: History) {
        if !self.view.private {
            self.view.history = history;
            self.refresh_sites();
        }
    }

    fn now(&mut self) -> i64 {
        let now = (self.clock)();
        self.view.today = now.div_euclid(DAY);
        now
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.view
    }
    pub fn active(&self) -> TabId {
        self.view.active
    }
    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.view.tabs.iter().find(|t| t.id == id)
    }
    pub fn set_status(&mut self, text: impl Into<String>) {
        self.view.status = Some(text.into());
    }
    pub fn metrics_mut(&mut self) -> &mut ferrum_contract::Metrics {
        &mut self.view.metrics
    }

    pub fn set_downloads(&mut self, list: Arc<[Download]>, running: impl Fn(TabId) -> u32) {
        self.view.downloads = list;
        for tab in &mut self.view.tabs {
            tab.transfers = running(tab.id);
        }
    }

    /// The tab never showed a page, for example because its address was a download.
    pub fn is_blank(&self, id: TabId) -> bool {
        self.tab(id).is_some_and(|t| t.page == Page::Web)
            && self
                .trails
                .get(&id)
                .is_some_and(|t| t.document.is_none() && t.back.is_empty() && t.forward.is_empty())
    }

    fn index(&self, id: TabId) -> Option<usize> {
        self.view.tabs.iter().position(|t| t.id == id)
    }

    /// Tabs outside of collapsed groups. The selected one is always among them.
    fn shown(&self) -> Vec<TabId> {
        let tabs = self.view.tabs.iter();
        tabs.filter(|t| !groups::hidden(&self.view, t))
            .map(|t| t.id)
            .collect()
    }

    /// Adds a tab at the end.
    fn insert(&mut self, item: SavedTab) -> TabId {
        self.insert_at(item, usize::MAX)
    }

    fn insert_at(&mut self, item: SavedTab, index: usize) -> TabId {
        let id = TabId(self.next_id);
        self.next_id += 1;
        let mut tab = if let Some(url) = WebUrl::parse(&item.url) {
            let url = url.into_string();
            let title = clean_title(&item.title);
            let mut web = Tab {
                id,
                page: Page::Web,
                title: if title.is_empty() {
                    url.chars().take(128).collect()
                } else {
                    title
                },
                lifecycle: Lifecycle::Discarded,
                bookmarked: self.view.bookmarks.iter().any(|b| b.url == url),
                zoom_percent: 100,
                url,
                ..Tab::default()
            };
            let trail = Trail {
                back: item.back,
                forward: item.forward,
                recoverable: true,
                ..Default::default()
            };
            trail.reflect(&mut web);
            self.trails.insert(id, trail);
            web
        } else {
            let mut local = native(id, internal_page(&item.url).unwrap_or(Page::NewTab));
            local.lifecycle = Lifecycle::Background;
            local
        };
        tab.pinned = item.pinned;
        tab.group = item.group;
        tab.muted = item.muted;
        let pinned = self.view.tabs.partition_point(|t| t.pinned);
        let index = if tab.pinned {
            pinned
        } else {
            index.clamp(pinned, self.view.tabs.len())
        };
        self.view.tabs.insert(index, tab);
        self.dirty = true;
        id
    }

    /// A tab next to another one belongs to its group, unless it comes back to its own.
    fn insert_next(&mut self, mut item: SavedTab, index: usize) -> TabId {
        let own = item.group.take();
        let own = own.filter(|id| self.view.groups.iter().any(|g| g.id == *id));
        let before = index.checked_sub(1).and_then(|i| self.view.tabs.get(i));
        let beside = before.and_then(|t| t.group);
        let id = self.insert_at(item, index);
        if let Some(i) = self.index(id)
            && !self.view.tabs[i].pinned
        {
            self.view.tabs[i].group = beside;
            if own.is_some() {
                groups::assign(&mut self.view, id, own);
            }
        }
        id
    }

    fn saved(&self, tab: &Tab) -> Option<SavedTab> {
        let mut saved = SavedTab {
            pinned: tab.pinned,
            muted: tab.muted,
            group: tab.group,
            ..Default::default()
        };
        if let Some(url) = internal_url(tab.page) {
            saved.url = url.into();
        } else {
            let trail = self.trails.get(&tab.id)?;
            if !trail.recoverable || tab.page != Page::Web {
                return None;
            }
            saved.url.clone_from(&tab.url);
            saved.title.clone_from(&tab.title);
            saved.back.clone_from(&trail.back);
            saved.forward.clone_from(&trail.forward);
        }
        Some(saved)
    }

    pub fn needs_save(&self) -> bool {
        self.dirty && !self.view.private
    }

    pub fn take_save(&mut self) -> Option<ProfileData> {
        if self.view.private || !std::mem::take(&mut self.dirty) {
            return None;
        }
        let mut data = ProfileData::default();
        data.settings = self.view.settings;
        data.history = self.view.history.clone();
        data.bookmarks = self.view.bookmarks.clone();
        data.awake = self.view.awake.to_vec();
        data.search_template = self.view.search_template.to_string();
        data.pins = self.pins.clone();
        data.dns_template = self.view.dns_template.to_string();
        data.unprotected = self.unprotected.iter().cloned().collect();
        data.unprotected.sort_unstable();
        data.resume = self.resume;
        if data.settings.restore_session || data.resume {
            data.groups = self.view.groups.to_vec();
            for tab in &self.view.tabs {
                if tab.id == self.active() {
                    data.active = data.tabs.len();
                }
                // A failed or unsafe entry becomes a new tab; never turn POST into GET.
                data.tabs.push(self.saved(tab).unwrap_or_default());
            }
        }
        Some(data)
    }

    fn select(&mut self, id: TabId) {
        let Some(index) = self.index(id) else { return };
        self.view.hovered_url = None;
        self.last_child = None;
        if let Some(previous) = self.index(self.view.active) {
            let old = &mut self.view.tabs[previous];
            if old.lifecycle == Lifecycle::Active {
                old.lifecycle = Lifecycle::Background;
            }
        }
        self.view.active = id;
        if groups::hidden(&self.view, &self.view.tabs[index])
            && let Some(group) = self.view.tabs[index].group
        {
            groups::edit(&mut self.view, group, |g| g.collapsed = false);
        }
        let tab = &mut self.view.tabs[index];
        tab.kept = None;
        tab.lifecycle = match tab.lifecycle {
            Lifecycle::Discarded | Lifecycle::Restoring => Lifecycle::Restoring,
            _ => Lifecycle::Active,
        };
        self.dirty = true;
        self.refresh_sites();
    }

    /// Counting a long history takes a moment, so it only happens when it is shown.
    fn refresh_sites(&mut self) {
        let shown = self.view.selected().is_some_and(|t| t.page == Page::NewTab);
        if shown && !self.view.private {
            self.view.sites = sites(
                &self.pins,
                &self.view.history,
                &self.view.bookmarks,
                self.view.today,
            )
            .into();
        }
    }

    fn pin_site(&mut self, old: Option<String>, site: Link) {
        let Some(url) = WebUrl::parse(&site.url).map(WebUrl::into_string) else {
            self.set_status("A shortcut needs a web address.");
            return;
        };
        let pin = Link {
            title: clean_title(&site.title),
            url,
        };
        let at = |url: &str| self.pins.iter().position(|p| p.url == url);
        let place = old.as_deref().and_then(at);
        if at(&pin.url).is_some_and(|i| Some(i) != place) {
            self.set_status("There is already a shortcut to this address.");
            return;
        }
        match place {
            Some(i) => self.pins[i] = pin,
            None if self.pins.len() == MAX_PINS => {
                self.set_status("Shortcut limit reached. Remove one to add another.");
                return;
            }
            None => self.pins.push(pin),
        }
        self.dirty = true;
        self.refresh_sites();
    }

    /// Next to the selected tab, or behind those that were opened from it.
    fn next_place(&self) -> usize {
        self.last_child
            .and_then(|id| self.index(id))
            .or_else(|| self.index(self.active()))
            .map_or(usize::MAX, |i| i + 1)
    }

    fn add(&mut self, item: SavedTab) -> Effect {
        if self.view.tabs.len() >= MAX_TABS {
            self.set_status("Tab limit reached. Close a tab to open another.");
            return Effect::None;
        }
        let next = self.index(self.active()).map_or(usize::MAX, |i| i + 1);
        let id = self.insert_next(item, next);
        self.select(id);
        if self.tab(id).is_some_and(|t| t.page == Page::NewTab) {
            Effect::FocusAddress
        } else {
            Effect::FocusContent
        }
    }

    fn open_native(&mut self, page: Page) -> Effect {
        let Some(url) = internal_url(page) else {
            return Effect::None;
        };
        if page == Page::NewTab {
            return self.add(SavedTab::default());
        }
        if let Some(t) = self.view.tabs.iter().find(|t| t.page == page) {
            self.select(t.id);
        } else if let Some(index) = self.index(self.active())
            && self.view.tabs[index].page == Page::NewTab
        {
            let tab = &mut self.view.tabs[index];
            let mut replacement = native(tab.id, page);
            replacement.pinned = tab.pinned;
            replacement.group = tab.group;
            *tab = replacement;
            self.dirty = true;
        } else {
            return self.add(SavedTab {
                url: url.into(),
                ..Default::default()
            });
        }
        Effect::FocusContent
    }

    pub fn open_web(&mut self, link: WebUrl, background: bool) -> Effect {
        let item = SavedTab {
            url: link.into_string(),
            ..Default::default()
        };
        if background {
            if self.view.tabs.len() < MAX_TABS {
                // A link opened in the background is lazy until selected.
                let id = self.insert_next(item, self.next_place());
                self.last_child = Some(id);
            }
            Effect::None
        } else {
            self.add(item)
        }
    }

    fn submit(&mut self, input: &str) -> Effect {
        let template = self.view.search_template.clone();
        match resolve(input, self.view.settings.search, &template) {
            Some(Destination::Native(page)) => self.open_native(page),
            Some(Destination::Web(url)) => {
                let typed = url;
                let url = self.secure(input, &typed).unwrap_or(typed);
                let Some(i) = self.index(self.active()) else {
                    return Effect::None;
                };
                let tab = &mut self.view.tabs[i];
                if !matches!(tab.page, Page::Web | Page::Error) || tab.url.is_empty() {
                    tab.url = url.as_str().into();
                    tab.title = tab.url.chars().take(128).collect();
                    tab.bookmarked = self.view.bookmarks.iter().any(|link| link.url == tab.url);
                    tab.can_go_back = false;
                    tab.can_go_forward = false;
                    self.trails.insert(tab.id, Trail::default());
                }
                tab.page = Page::Web;
                tab.loading = true;
                tab.progress = 0.0;
                tab.error = None;
                self.dirty = true;
                tab.offer_http = false;
                if url.as_str().starts_with("https://") && !typed_scheme(input, "https://") {
                    self.upgraded.insert(self.view.active, url.as_str().into());
                } else {
                    self.upgraded.remove(&self.view.active);
                }
                Effect::Navigate(url)
            }
            None => {
                self.set_status(
                    "Enter a web address or search query. This address cannot be opened.",
                );
                Effect::FocusAddress
            }
        }
    }

    /// The address to open instead of one without encryption.
    fn secure(&self, input: &str, url: &WebUrl) -> Option<WebUrl> {
        if !self.view.settings.https_first {
            return None;
        }
        if self.plain.contains(url.host()) {
            return (!typed_scheme(input, "https://")).then(|| downgrade(url))?;
        }
        upgrade(url)
    }

    /// The upgraded page failed in a way that an unencrypted one might not.
    pub fn offer_http(&mut self, id: TabId) {
        if let Some(index) = self.index(id) {
            let tab = &mut self.view.tabs[index];
            tab.offer_http = tab.page == Page::Error && self.upgraded.get(&id) == Some(&tab.url);
        }
    }

    fn use_http(&mut self) -> Effect {
        let tab = self.view.selected().filter(|t| t.offer_http);
        let Some(url) = tab.and_then(|t| downgrade(&WebUrl::parse(&t.url)?)) else {
            return Effect::None;
        };
        self.plain.insert(url.host().into());
        self.submit(url.as_str())
    }

    fn toggle_protection(&mut self) -> Effect {
        let page = self.view.selected().filter(|t| t.page == Page::Web);
        let Some(host) = page.and_then(|t| host(&t.url)).map(bare_host) else {
            return Effect::None;
        };
        let host = host.to_owned();
        let list = Arc::make_mut(&mut self.unprotected);
        if !list.remove(&host) {
            if list.len() == MAX_UNPROTECTED {
                self.set_status("Too many sites are without protection already.");
                return Effect::None;
            }
            list.insert(host);
        }
        self.mark_protection();
        self.dirty = true;
        Effect::Reload {
            ignore_cache: false,
        }
    }

    fn mark_protection(&mut self) {
        for tab in &mut self.view.tabs {
            tab.unprotected = is_unprotected(&self.unprotected, &tab.url);
        }
    }

    /// Hosts without protection.
    pub fn unprotected(&self) -> &Arc<HashSet<String>> {
        &self.unprotected
    }

    pub fn blocked(&mut self, id: TabId, count: u32) {
        if let Some(index) = self.index(id) {
            self.view.tabs[index].blocked = count;
        }
    }

    fn move_tab(&mut self, id: TabId, to: usize, flip_pin: bool) {
        let Some(index) = self.index(id) else { return };
        let mut tab = self.view.tabs.remove(index);
        if flip_pin {
            tab.pinned = !tab.pinned;
        }
        let boundary = self.view.tabs.partition_point(|t| t.pinned);
        let target = if flip_pin {
            boundary
        } else if tab.pinned {
            to.min(boundary)
        } else {
            to.clamp(boundary, self.view.tabs.len())
        };
        tab.group = if tab.pinned {
            None
        } else {
            groups::landing(self.view.tabs.iter(), target, tab.group)
        };
        self.view.tabs.insert(target, tab);
        groups::repair(&mut self.view);
        self.dirty = true;
    }

    fn edit_group(&mut self, to: Group) {
        let inside = |t: &Tab| t.group == Some(to.id);
        if to.collapsed && self.view.selected().is_some_and(inside) {
            let index = self.view.tabs.iter().position(inside).unwrap_or(0);
            let Some(next) = groups::nearest(&self.view, index, Some(to.id)) else {
                self.set_status("There is no other tab to show.");
                return;
            };
            self.select(next);
        }
        groups::edit(&mut self.view, to.id, |group| {
            *group = Group {
                name: groups::clean_name(&to.name),
                ..to
            };
        });
        self.dirty = true;
    }

    pub fn close_confirmed(&mut self, id: TabId) {
        let Some(index) = self.index(id) else { return };
        let tab = self.view.tabs.remove(index);
        if let Some(saved) = self.saved(&tab) {
            if self.closed.len() == CLOSED_LIMIT {
                self.closed.pop_front();
            }
            self.closed.push_back((self.next_closed, saved));
            self.next_closed += 1;
        }
        self.closed_changed();
        self.trails.remove(&id);
        self.upgraded.remove(&id);
        if self.view.tabs.is_empty() {
            self.insert(SavedTab::default());
        }
        if self.view.active == id {
            let next = groups::nearest(&self.view, index, None);
            self.select(next.unwrap_or(self.view.tabs[0].id));
        }
        groups::repair(&mut self.view);
        self.dirty = true;
    }

    fn closed_changed(&mut self) {
        self.view.can_reopen = !self.closed.is_empty();
        self.view.closed = self
            .closed
            .iter()
            .rev()
            .map(|(id, tab)| ClosedTab {
                id: *id,
                title: if tab.title.is_empty() {
                    internal_page(&tab.url)
                        .map_or(String::new(), |page| native(TabId(0), page).title)
                } else {
                    tab.title.clone()
                },
                url: tab.url.clone(),
            })
            .collect();
    }

    fn reopen(&mut self, index: Option<usize>) -> Effect {
        if self.view.tabs.len() < MAX_TABS
            && let Some((_, item)) = index.and_then(|i| self.closed.remove(i))
        {
            self.closed_changed();
            return self.add(item);
        }
        Effect::None
    }

    pub fn can_discard(&self, id: TabId) -> bool {
        self.tab(id).is_some_and(|tab| {
            id != self.active()
                && !tab.pinned
                && !tab.loading
                && tab.page == Page::Web
                && matches!(tab.lifecycle, Lifecycle::Background | Lifecycle::Frozen)
                && self.trails.get(&id).is_some_and(|t| t.recoverable)
        })
    }

    fn keep_awake(&mut self, site: String, on: bool) {
        let mut sites = self.view.awake.to_vec();
        sites.retain(|s| *s != site);
        if on {
            if !is_site(&site) || sites.len() >= MAX_AWAKE {
                self.set_status("This site cannot be added to the list.");
                return;
            }
            sites.push(site);
            sites.sort_unstable();
        }
        self.view.awake = sites.into();
        self.dirty = true;
    }

    /// Everything the browser itself knows against resting a page. The host adds what
    /// Chromium and the page report.
    pub fn reasons(&self, id: TabId) -> impl Iterator<Item = Reason> {
        let tab = self.tab(id);
        let is = |on: bool, reason| on.then_some(reason);
        let listed = tab
            .and_then(|t| WebUrl::parse(&t.url))
            .is_some_and(|url| self.view.awake.iter().any(|s| s == url.host()));
        [
            is(tab.is_some_and(|t| t.pinned), Reason::Pinned),
            is(listed, Reason::Excluded),
            is(tab.is_none_or(|t| t.loading), Reason::Loading),
            is(tab.is_some_and(|t| t.audible), Reason::Audio),
            is(tab.is_some_and(|t| t.capturing), Reason::Capture),
            is(tab.is_some_and(|t| t.question.is_some()), Reason::Question),
            is(tab.is_some_and(|t| t.transfers > 0), Reason::Transfer),
            is(self.recovery_url(id).is_none(), Reason::Unrepeatable),
        ]
        .into_iter()
        .flatten()
    }

    /// Chromium confirmed that a background page stopped or runs again.
    pub fn frozen(&mut self, id: TabId, frozen: bool) {
        let Some(index) = self.index(id) else { return };
        let state = &mut self.view.tabs[index].lifecycle;
        *state = match (*state, frozen) {
            (Lifecycle::Background, true) => Lifecycle::Frozen,
            (Lifecycle::Frozen, false) => Lifecycle::Background,
            (other, _) => other,
        };
    }

    pub fn set_kept(&mut self, id: TabId, kept: Option<Reason>) {
        if let Some(index) = self.index(id) {
            self.view.tabs[index].kept = kept;
        }
    }

    pub fn set_costs(&mut self, mut costs: HashMap<TabId, Cost>) {
        for tab in &mut self.view.tabs {
            tab.cost = costs.remove(&tab.id).unwrap_or_default();
        }
    }

    pub fn set_freeing(&mut self, busy: bool, freed: Option<Freed>) {
        self.view.freeing = busy;
        self.view.freed = freed;
    }

    /// Only confirmed GET records may be materialized after an earlier view
    /// was destroyed. A fresh address supplied by the user is handled separately.
    pub fn recovery_url(&self, id: TabId) -> Option<WebUrl> {
        let tab = self.tab(id)?;
        (tab.page == Page::Web && self.trails.get(&id)?.recoverable)
            .then(|| WebUrl::parse(&tab.url))?
    }

    /// Shutdown may be cancelled by a later tab. Never recreate closed form
    /// responses as a GET in the surviving window, even on an explicit reload.
    pub fn shutdown_confirmed(&mut self, id: TabId) {
        if self.recovery_url(id).is_some() {
            self.discard_confirmed(id);
        } else {
            self.closed_without_recovery(id);
        }
    }

    fn closed_without_recovery(&mut self, id: TabId) {
        let Some(index) = self.index(id) else { return };
        let tab = &mut self.view.tabs[index];
        *tab = Tab {
            id,
            pinned: tab.pinned,
            group: tab.group,
            lifecycle: if id == self.view.active {
                Lifecycle::Active
            } else {
                Lifecycle::Background
            },
            page: Page::Error,
            title: "Page closed".into(),
            error: Some(
                "This page closed during shutdown. Ferrum can't safely repeat its request.".into(),
            ),
            security: Security::Failed,
            zoom_percent: 100,
            ..Tab::default()
        };
        self.trails.remove(&id);
        self.dirty = true;
    }

    /// The caller has received CEF OnBeforeClose and released the page.
    pub fn discard_confirmed(&mut self, id: TabId) {
        if self.recovery_url(id).is_none() {
            self.closed_without_recovery(id);
            return;
        }
        let Some(i) = self.index(id) else { return };
        let tab = &mut self.view.tabs[i];
        if tab.page != Page::Web {
            return;
        }
        tab.find = None;
        tab.kept = None;
        tab.cost = Cost::default();
        tab.fullscreen = false;
        asks::forget_page(tab);
        tab.lifecycle = if id == self.view.active {
            Lifecycle::Restoring
        } else {
            Lifecycle::Discarded
        };
        if let Some(trail) = self.trails.get_mut(&id) {
            trail.engine_back = false;
            trail.engine_forward = false;
            trail.document = None;
            trail.segment = None;
            trail.position = None;
            trail.pending = None;
            trail.reflect(tab);
        }
    }

    fn set_settings(&mut self, settings: Settings) {
        self.view.settings = validated_settings(settings);
        if settings.search == SearchEngine::Custom && self.view.search_template.is_empty() {
            self.view.settings.search = SearchEngine::default();
        }
        self.view.restart_required = self.initial_acceleration != settings.hardware_acceleration
            || self.initial_signal != settings.privacy_signal;
        self.dirty = true;
    }

    fn bookmark(&mut self, remove: Option<String>) {
        let mut bookmarks = self.view.bookmarks.to_vec();
        if let Some(url) = remove {
            bookmarks.retain(|b| b.url != url);
        } else if let Some(tab) = self
            .view
            .selected()
            .filter(|t| t.page == Page::Web && !t.loading)
        {
            if tab.bookmarked {
                bookmarks.retain(|b| b.url != tab.url);
            } else if bookmarks.len() == MAX_BOOKMARKS {
                self.set_status("Bookmark limit reached.");
                return;
            } else {
                bookmarks.insert(
                    0,
                    Bookmark {
                        url: tab.url.clone(),
                        title: tab.title.clone(),
                        folder: String::new(),
                    },
                );
            }
        } else {
            return;
        }
        self.set_bookmarks(bookmarks);
    }

    fn set_bookmarks(&mut self, list: Vec<Bookmark>) {
        self.view.bookmarks = list.into();
        let marked: HashSet<&str> = self.view.bookmarks.iter().map(|b| &*b.url).collect();
        for tab in &mut self.view.tabs {
            tab.bookmarked = marked.contains(tab.url.as_str());
        }
        self.dirty = true;
    }

    fn edit_bookmark(&mut self, url: &str, to: Bookmark) {
        let mut list = self.view.bookmarks.to_vec();
        let Some(index) = list.iter().position(|b| b.url == url) else {
            return;
        };
        let Some(to) = bookmarks::sanitize([to]).pop() else {
            self.set_status("A bookmark needs a web address.");
            return;
        };
        if to.url != url && list.iter().any(|b| b.url == to.url) {
            self.set_status("Another bookmark already has this address.");
            return;
        }
        list[index] = to;
        self.set_bookmarks(list);
    }

    /// Adds the bookmarks of a file and says what happened to all of them.
    pub fn import_bookmarks(&mut self, import: bookmarks::Import) {
        let total = import.bookmarks.len();
        let room = MAX_BOOKMARKS - self.view.bookmarks.len();
        let (list, added) = bookmarks::merge(&self.view.bookmarks, import.bookmarks);
        let mut text = match (added, total) {
            (0, 0) => "This file has no bookmarks.".into(),
            (0, _) if room > 0 => "All of these bookmarks are already here.".into(),
            (1, _) => "Imported 1 bookmark.".to_owned(),
            _ => format!("Imported {added} bookmarks."),
        };
        if added == room && added < total {
            text += " The bookmark limit is reached.";
        }
        if import.skipped > 0 {
            text += &format!(" Skipped {} without a web address.", import.skipped);
        }
        if added > 0 {
            self.set_bookmarks(list);
        }
        self.set_status(text);
    }

    pub fn set_update(&mut self, update: Update) {
        self.view.update = update;
    }

    /// The next start opens the same tabs, whatever the settings say. Somebody who restarts
    /// for an update did not mean to close them. Stays until this is taken back.
    pub fn resume_next_time(&mut self, on: bool) {
        self.dirty |= self.resume != on;
        self.resume = on;
    }

    pub fn set_browsers(&mut self, found: Vec<BrowserProfile>) {
        self.view.browsers = found.into();
    }

    /// What the page of passwords shows. Private windows have none.
    pub fn set_passwords(&mut self, state: ferrum_contract::Passwords) {
        if !self.view.private {
            self.view.passwords = state;
        }
    }

    /// Takes over lists that were merged with the present ones.
    pub fn merged(&mut self, bookmarks: Option<Vec<Bookmark>>, history: Option<History>) {
        if self.view.private {
            return;
        }
        if let Some(list) = bookmarks {
            self.set_bookmarks(list);
        }
        if let Some(list) = history {
            self.view.history = list;
            self.dirty = true;
        }
        self.refresh_sites();
    }

    fn forget(&mut self, gone: impl Fn(&PageVisit) -> bool) {
        self.view.history = history::without(&self.view.history, gone);
        self.dirty = true;
    }

    fn clear(&mut self, what: ClearData) -> Effect {
        if !what.any() {
            return Effect::None;
        }
        let origins = if what.cookies {
            self.origins()
        } else {
            Vec::new()
        };
        if what.history {
            self.view.history = Default::default();
            self.closed.clear();
            self.closed_changed();
            self.refresh_sites();
            self.dirty = true;
        }
        Effect::Clear { what, origins }
    }

    /// Of open tabs and of the history, newest first.
    fn origins(&self) -> Vec<String> {
        let tabs = self.view.tabs.iter().filter(|t| t.page == Page::Web);
        let visits = self.view.history.iter().map(|v| &*v.url);
        let mut seen = HashSet::new();
        tabs.map(|t| t.url.as_str())
            .chain(visits)
            .filter_map(origin)
            .filter(|o| seen.insert(o.to_owned()))
            .take(MAX_ORIGINS)
            .map(str::to_owned)
            .collect()
    }

    fn travel(&mut self, direction: Direction) -> Effect {
        let active = self.active();
        let Some(trail) = self.trails.get_mut(&active) else {
            return Effect::None;
        };
        let fallback = match direction {
            Direction::Back => trail.back.last(),
            Direction::Forward => trail.forward.last(),
        };
        if trail.can_travel(direction) {
            trail.pending = Some(Step::Chromium(direction));
            Effect::Travel(direction)
        } else if let Some(url) = fallback.and_then(|s| WebUrl::parse(s)) {
            trail.pending = Some(Step::Saved(direction));
            Effect::Navigate(url)
        } else {
            Effect::None
        }
    }

    pub fn dispatch(&mut self, command: Command) -> Effect {
        use Command::*;
        if command != Command::LayoutChanged {
            self.view.status = None;
        }
        let active = self.active();
        self.now();
        match command {
            Submit(text) => return self.submit(&text),
            NewTab => return self.add(SavedTab::default()),
            Open(page) => return self.open_native(page),
            Select(id) => { self.select(id); return Effect::FocusContent; }
            Cycle(step) => {
                let shown = self.shown();
                let index = shown.iter().position(|id| *id == active).unwrap_or(0) as i64;
                let index = (index + i64::from(step)).rem_euclid(shown.len() as i64);
                self.select(shown[index as usize]);
                return Effect::FocusContent;
            }
            SelectIndex(index) => {
                let shown = self.shown();
                let idx = if index == usize::MAX { shown.len() - 1 } else { index };
                if let Some(id) = shown.get(idx) {
                    self.select(*id);
                    return Effect::FocusContent;
                }
            }
            CloseActive => return Effect::Close(active),
            CloseTab(id) => return Effect::Close(id),
            CloseWindow => return Effect::CloseWindow,
            Update(action) => return Effect::Update(action),
            FreeMemory => return Effect::FreeMemory,
            KeepAwake { site, on } => self.keep_awake(site, on),
            Discard(id) if self.can_discard(id) => return Effect::ConfirmDiscard(id),
            Discard(_) => self.set_status("Only loaded, unpinned background pages with a recoverable address can be discarded."),
            Reopen => {
                return self.reopen(self.closed.len().checked_sub(1));
            }
            ReopenClosed(id) => {
                return self.reopen(self.closed.iter().position(|c| c.0 == id));
            }
            SetSearch(template) => {
                if let Some(template) = bangs::custom(&template) {
                    self.view.search_template = template.into();
                    let mut settings = self.view.settings;
                    settings.search = SearchEngine::Custom;
                    self.set_settings(settings);
                } else {
                    self.set_status("A search address needs %s behind the name of the server.");
                }
            }
            NewGroup { tab, name, color } => {
                if !groups::create(&mut self.view, tab, &name, color) {
                    self.set_status("There are too many groups already.");
                }
                self.dirty = true;
            }
            SetGroup(tab, group) => {
                groups::assign(&mut self.view, tab, group);
                // The selected tab is always visible.
                self.select(active);
                return Effect::None;
            }
            EditGroup(group) => self.edit_group(group),
            MoveGroup { id, forward } => {
                groups::shift(&mut self.view, id, forward);
                self.dirty = true;
            }
            Ungroup(id) => {
                for tab in &mut self.view.tabs {
                    tab.group = tab.group.filter(|g| *g != id);
                }
                groups::repair(&mut self.view);
                self.dirty = true;
            }
            PinSite { old, site } => self.pin_site(old, site),
            UnpinSite(url) => {
                self.pins.retain(|p| p.url != url);
                self.dirty = true;
                self.refresh_sites();
            }
            Duplicate(id) => {
                if let Some(mut item) = self.tab(id).and_then(|t| self.saved(t)) {
                    item.pinned = false;
                    return self.add(item);
                }
                self.set_status("This page cannot be duplicated safely.");
            }
            TogglePin(id) => self.move_tab(id, 0, true),
            Move(id, index) => self.move_tab(id, index, false),
            ToggleMute(id) => {
                if let Some(i) = self.index(id) && self.view.tabs[i].page == Page::Web {
                    self.view.tabs[i].muted = !self.view.tabs[i].muted;
                    self.dirty = true;
                }
            }
            ToggleLayout => {
                let mut settings = self.view.settings;
                settings.layout = if settings.layout == Layout::Horizontal { Layout::Left } else { Layout::Horizontal };
                self.set_settings(settings);
            }
            SetSettings(settings) => self.set_settings(settings),
            Back => return self.travel(Direction::Back),
            Forward => return self.travel(Direction::Forward),
            FocusContent => return Effect::FocusContent,
            FocusAddress => {
                // The field is part of the bars, which are hidden.
                let full = self.tab(active).is_some_and(|t| t.fullscreen);
                self.view.fullscreen &= self.tab(active).is_some_and(|t| t.page == Page::NewTab);
                if full {
                    self.set_fullscreen(active, false);
                }
                return Effect::FocusAddress;
            }
            ToggleTools => return Effect::ToggleTools,
            ToggleFullscreen => {
                if self.tab(active).is_some_and(|t| t.fullscreen) {
                    return Effect::LeaveFullscreen;
                }
                self.view.fullscreen ^= true;
            }
            ShowMenu => return Effect::ShowMenu,
            Passwords(action) if !self.view.private => return Effect::Passwords(action),
            Passwords(_) => {}
            ShowFind | FindNext { .. } | StopFind | Find { .. } => {
                let Some(i) = self.index(active) else { return Effect::None };
                let tab = &mut self.view.tabs[i];
                if tab.page != Page::Web {
                    if matches!(command, ShowFind) {
                        return Effect::FocusContent;
                    }
                    return Effect::None;
                }
                match command {
                    ShowFind => {
                        tab.find.get_or_insert_default();
                        return Effect::FocusFind;
                    }
                    FindNext { forward } => {
                        tab.find.get_or_insert_default();
                        return Effect::FindNext(forward);
                    }
                    Find { text, forward, match_case } => {
                        if text.len() > 8192 || text.contains('\0') {
                            self.set_status("The find text is too long or contains an unsupported character.");
                            return Effect::None;
                        }
                        tab.find = Some(FindState::default());
                        return Effect::Find { text, forward, match_case };
                    }
                    StopFind if tab.find.take().is_some() => return Effect::StopFind,
                    _ => {}
                }
            }
            Reload | ReloadIgnoringCache if self.tab(active).is_some_and(|tab| {
                matches!(tab.page, Page::Web | Page::Error) && !tab.url.is_empty()
            }) => return Effect::Reload { ignore_cache: command == ReloadIgnoringCache },
            Reload | ReloadIgnoringCache => {}
            Stop => return Effect::Stop,
            Print => return Effect::Print,
            ZoomIn => return Effect::Zoom(1),
            ZoomOut => return Effect::Zoom(-1),
            ZoomReset => return Effect::Zoom(0),
            NewPrivateWindow => return Effect::NewPrivateWindow,
            ToggleBookmark => self.bookmark(None),
            RemoveBookmark(url) => self.bookmark(Some(url)),
            ClearHistory => return self.clear(ClearData { history: true, ..Default::default() }),
            Clear(what) => return self.clear(what),
            UseHttp => return self.use_http(),
            ToggleProtection => return self.toggle_protection(),
            SetDns(server) => {
                if let Some(server) = dns_server(&server) {
                    self.view.dns_template = server.into();
                    let mut settings = self.view.settings;
                    settings.secure_dns = SecureDns::Custom;
                    self.set_settings(settings);
                } else {
                    self.set_status("Enter an encrypted address of a DNS server.");
                }
            }
            ClearSite => {
                let page = self.tab(active).filter(|t| t.page == Page::Web);
                if let Some(url) = page.and_then(|t| WebUrl::parse(&t.url)) {
                    return Effect::ClearSite(url);
                }
            }
            Show(panel) => return Effect::Show(panel),
            Download(id, action) => return Effect::Download(id, action),
            ClearDownloads => return Effect::ClearDownloads,
            InPage(action) => return Effect::InPage(action),
            LayoutChanged => {}
            Answer(id, answer) => return Effect::Answer(id, answer),
            ResetPermission(what) => return Effect::ResetPermission(what),
            CopyAddress(id) => {
                if let Some(tab) = self.tab(id).filter(|t| !t.url.is_empty()) {
                    return Effect::Copy(tab.url.clone());
                }
            }
            RemoveVisit { url, day } => {
                self.forget(|v| v.day() == day && *v.url == *url);
            }
            EditBookmark { url, to } => self.edit_bookmark(&url, to),
            FindBrowsers if !self.view.private => return Effect::FindBrowsers,
            FindBrowsers => {}
            ImportFrom {
                browser,
                bookmarks,
                history,
            } => {
                let found = self.view.browsers.get(browser);
                if let Some(found) = found.filter(|_| !self.view.private) {
                    let (bookmarks, history) =
                        (bookmarks && found.bookmarks, history && found.history);
                    if bookmarks || history {
                        return Effect::ImportFrom {
                            browser,
                            bookmarks,
                            history,
                        };
                    }
                }
            }
            ImportBookmarks => return Effect::ImportBookmarks,
            ExportBookmarks => return Effect::ExportBookmarks,
            RemoveDay(day) => self.forget(|v| v.day() == day),
        }
        Effect::None
    }

    /// Never trust a page title, window caption or user edit as an origin indicator.
    pub fn committed(&mut self, id: TabId, visit: Visit) {
        let Visit {
            serial,
            url,
            safe_get,
            position,
        } = visit;
        let Some(index) = self.index(id) else { return };
        let Some(trail) = self.trails.get_mut(&id) else {
            return;
        };
        let tab = &mut self.view.tabs[index];
        if trail.document.is_some_and(|last| serial <= last) {
            return;
        }
        trail.document = Some(serial);
        trail.commit(&tab.url, url.as_str(), safe_get, position);
        trail.reflect(tab);
        tab.page = Page::Web;
        tab.error = None;
        tab.find = None;
        if self.view.active == id {
            self.view.hovered_url = None;
        }
        tab.favicon = None;
        if tab.url != url.as_str() {
            tab.title = url.as_str().chars().take(128).collect();
        }
        tab.url = url.into_string();
        tab.offer_http = false;
        tab.unprotected = is_unprotected(&self.unprotected, &tab.url);
        self.upgraded.remove(&id);
        tab.security = if tab.url.starts_with("https://") {
            Security::Https
        } else {
            Security::Http
        };
        tab.bookmarked = self.view.bookmarks.iter().any(|link| link.url == tab.url);
        self.dirty = true;
    }

    pub fn title(&mut self, id: TabId, title: &str) {
        let Some(index) = self.index(id) else { return };
        let tab = &mut self.view.tabs[index];
        if tab.page != Page::Web {
            return;
        }
        let title = clean_title(title);
        if title.is_empty() || title == tab.title {
            return;
        }
        tab.title = title;
        if !tab.loading
            && let Some(list) = history::retitle(&self.view.history, &tab.url, &tab.title)
        {
            self.view.history = list;
        }
        self.dirty = true;
    }

    pub fn loading(&mut self, id: TabId, busy: bool, back: bool, forward: bool) {
        let Some(index) = self.index(id) else { return };
        let tab = &mut self.view.tabs[index];
        tab.loading = busy;
        if let Some(trail) = self.trails.get_mut(&id) {
            trail.engine_back = back;
            trail.engine_forward = forward;
            if !busy {
                trail.pending = None;
            }
            trail.reflect(tab);
        }
        if !busy && tab.lifecycle == Lifecycle::Restoring {
            tab.lifecycle = if self.view.active == id {
                Lifecycle::Active
            } else {
                Lifecycle::Background
            };
        }
    }

    pub fn loaded(&mut self, id: TabId, visit: Visit) -> bool {
        let Some(index) = self.index(id) else {
            return false;
        };
        let tab = &self.view.tabs[index];
        let Some(trail) = self.trails.get_mut(&id) else {
            return false;
        };
        if tab.page != Page::Web
            || tab.url != visit.url.as_str()
            || trail.document != Some(visit.serial)
        {
            return false;
        }
        trail.recoverable &= visit.safe_get;
        self.dirty = true;
        if !self.view.private && trail.recoverable {
            let (url, title) = (tab.url.clone(), tab.title.clone());
            let now = self.now();
            self.view.history = history::record(&self.view.history, &url, &title, now);
        }
        true
    }

    pub fn progress(&mut self, id: TabId, value: f64) {
        if let Some(index) = self.index(id)
            && value.is_finite()
        {
            self.view.tabs[index].progress = value.clamp(0.0, 1.0) as f32;
        }
    }

    pub fn set_fullscreen(&mut self, id: TabId, on: bool) {
        if let Some(index) = self.index(id) {
            let tab = &mut self.view.tabs[index];
            tab.fullscreen = on && tab.page == Page::Web;
        }
    }

    pub fn set_zoom(&mut self, id: TabId, percent: u16) {
        if let Some(index) = self.index(id) {
            self.view.tabs[index].zoom_percent = percent;
        }
    }

    pub fn hover(&mut self, id: TabId, url: Option<WebUrl>) -> bool {
        if id != self.active() || self.tab(id).is_none_or(|t| t.page != Page::Web) {
            return false;
        }
        let value = url.map(WebUrl::into_string);
        if self.view.hovered_url == value {
            return false;
        }
        self.view.hovered_url = value;
        true
    }

    pub fn icon(&mut self, id: TabId, serial: u64, icon: Arc<Icon>) -> bool {
        if self.trails.get(&id).and_then(|t| t.document) != Some(serial)
            || !(1..=64).contains(&icon.width)
            || !(1..=64).contains(&icon.height)
            || icon.bgra.len() != (icon.width * icon.height * 4) as usize
        {
            return false;
        }
        let Some(i) = self.index(id) else {
            return false;
        };
        self.view.tabs[i].favicon = Some(icon);
        true
    }

    pub fn find_result(&mut self, id: TabId, matches: i32, current: i32) -> bool {
        let Some(i) = self.index(id) else {
            return false;
        };
        let Some(state) = self.view.tabs[i].find.as_mut() else {
            return false;
        };
        if matches >= 0 {
            state.matches = matches;
        }
        if current >= 0 {
            state.current = current;
        }
        state.current = state.current.min(state.matches);
        true
    }

    pub fn failed(&mut self, id: TabId, retry: Option<WebUrl>, message: &str) {
        let Some(index) = self.index(id) else { return };
        let tab = &mut self.view.tabs[index];
        // A failed navigation can arrive before CEF reports an address change.
        // Preserve the last successful GET, never the unreachable destination.
        if let Some(trail) = self.trails.get_mut(&id) {
            trail.document = None;
            trail.commit(
                &tab.url,
                retry.as_ref().map_or("", WebUrl::as_str),
                false,
                None,
            );
            trail.reflect(tab);
        }
        // Never reuse the previous tab URL as a fallback for an unsafe failure.
        tab.url = retry.map(WebUrl::into_string).unwrap_or_default();
        tab.page = Page::Error;
        tab.fullscreen = false;
        asks::forget_page(tab);
        tab.find = None;
        tab.favicon = None;
        if self.view.active == id {
            self.view.hovered_url = None;
        }
        tab.title = "Page unavailable".into();
        tab.error = Some(message.into());
        tab.offer_http = false;
        tab.security = Security::Failed;
        tab.loading = false;
        tab.lifecycle = if self.view.active == id {
            Lifecycle::Active
        } else {
            Lifecycle::Background
        };
        self.dirty = true;
    }
}
