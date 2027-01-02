//! Engine-free, value-only boundary between the browser controller and native views.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod ask;
mod downloads;
mod groups;
mod library;
mod page;
mod passwords;
mod privacy;
mod shortcuts;
mod update;
pub use ask::*;
pub use downloads::{Download, DownloadAction, DownloadId, DownloadState};
pub use groups::*;
pub use library::*;
pub use page::{Media, PageAction, PageMenu};
pub use passwords::*;
pub use privacy::*;
pub use shortcuts::shortcut;
pub use update::{Update, UpdateAction, UpdateState};

pub type CommandSink = Arc<dyn Fn(Command) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TabId(pub u64);

/// Physical pixels in the client coordinate system of the shell HWND.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Layout {
    #[default]
    Horizontal,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Accent {
    #[default]
    Blue,
    Straw,
    Bronze,
    Plum,
    Graphite,
    /// An opaque sRGB colour in 0xRRGGBB order.
    Custom(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Motion {
    #[default]
    System,
    Reduced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SearchEngine {
    #[default]
    DuckDuckGo,
    Google,
    Bing,
    /// Uses `Snapshot::search_template`.
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MemoryProfile {
    /// Earlier builds had no choice and always stored `Disabled`, so that word means
    /// nothing. Someone who turns resting off stores `Off`.
    #[serde(rename = "Off")]
    Disabled,
    Conservative,
    #[default]
    #[serde(alias = "Disabled")]
    Balanced,
    Aggressive,
}

/// These settings have a backing implementation. Unavailable settings are omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub layout: Layout,
    pub theme: Theme,
    pub accent: Accent,
    pub motion: Motion,
    pub compact: bool,
    pub sidebar_width: u16,
    pub sidebar_collapsed: bool,
    pub search: SearchEngine,
    pub restore_session: bool,
    pub memory: MemoryProfile,
    pub hardware_acceleration: bool,
    pub clear_on_exit: ClearData,
    /// Typed addresses use an encrypted connection first.
    pub https_first: bool,
    pub block_third_party_cookies: bool,
    pub block_trackers: bool,
    /// Tells sites not to sell or share data. Chromium reads this when it starts.
    pub privacy_signal: bool,
    pub secure_dns: SecureDns,
    /// Asks for a folder and a name before each download.
    pub ask_download: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            layout: Layout::Horizontal,
            theme: Theme::System,
            accent: Accent::default(),
            motion: Motion::default(),
            compact: false,
            sidebar_width: 232,
            sidebar_collapsed: false,
            search: SearchEngine::DuckDuckGo,
            restore_session: true,
            memory: MemoryProfile::default(),
            hardware_acceleration: true,
            clear_on_exit: ClearData::default(),
            https_first: true,
            block_third_party_cookies: true,
            block_trackers: true,
            privacy_signal: true,
            secure_dns: SecureDns::default(),
            ask_download: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    NewTab,
    Web,
    Settings,
    Performance,
    History,
    Bookmarks,
    Downloads,
    /// Accounts with saved passwords.
    Passwords,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lifecycle {
    #[default]
    Active,
    Background,
    Throttled,
    Frozen,
    Discarded,
    Restoring,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Security {
    #[default]
    Internal,
    Https,
    Http,
    Failed,
}

/// Decoded by Chromium. Each row is tightly packed premultiplied BGRA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Icon {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FindState {
    pub matches: i32,
    /// One-based match index. Zero until a match is selected.
    pub current: i32,
}

/// Why a page in the background keeps running or stays loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Pinned,
    /// The user listed this site.
    Excluded,
    Loading,
    Audio,
    Capture,
    /// It waits for an answer of the user.
    Question,
    Transfer,
    DevTools,
    /// It changed its title in the background, as mail and chat do.
    News,
    Typed,
    /// Its address alone does not bring it back, for example after a form was sent.
    Unrepeatable,
    /// It asked to stay when Ferrum wanted to close it.
    Objected,
}

impl Reason {
    pub const ALL: [Self; 12] = [
        Self::Pinned,
        Self::Excluded,
        Self::Loading,
        Self::Audio,
        Self::Capture,
        Self::Question,
        Self::Transfer,
        Self::DevTools,
        Self::News,
        Self::Typed,
        Self::Unrepeatable,
        Self::Objected,
    ];

    /// Only closing the page would lose something. It may be frozen.
    pub fn survives_freeze(self) -> bool {
        matches!(self, Self::Typed | Self::Unrepeatable | Self::Objected)
    }
}

/// What the renderer processes of a tab use. Several tabs can share a process. The use
/// of a shared process is divided evenly and marked as an estimate.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cost {
    pub private_bytes: Reading<u64>,
    pub cpu_percent: Reading<f64>,
    pub shared: bool,
}

/// Private memory of all browser processes around the last "free memory" command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Freed {
    pub before: u64,
    pub after: u64,
    /// Tabs that were put to sleep by it.
    pub slept: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tab {
    pub id: TabId,
    pub page: Page,
    pub title: String,
    /// Committed URL. Never the text an untrusted page wants the user to see.
    pub url: String,
    pub lifecycle: Lifecycle,
    pub pinned: bool,
    pub muted: bool,
    pub favicon: Option<Arc<Icon>>,
    pub find: Option<FindState>,
    pub loading: bool,
    pub progress: f32,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub bookmarked: bool,
    pub security: Security,
    pub zoom_percent: u16,
    pub error: Option<String>,
    /// Known while something shows it. Empty for a tab without a live page.
    pub cost: Cost,
    /// The first known reason why this background page does not rest.
    pub kept: Option<Reason>,
    /// The address was upgraded, and the site may still work without encryption.
    pub offer_http: bool,
    /// Requests to trackers that this page was refused.
    pub blocked: u32,
    /// The user turned the protection off for this site.
    pub unprotected: bool,
    pub group: Option<GroupId>,
    /// Downloads that this page started and that still run.
    pub transfers: u32,
    /// The page fills the screen, for example with a video.
    pub fullscreen: bool,
    /// The page waits for an answer.
    pub question: Option<Arc<Question>>,
    /// What the user decided for the site of this page.
    pub grants: Arc<[Grant]>,
    /// The page uses a camera, a microphone or the screen.
    pub capturing: bool,
    /// The page began to play something. The sign ends when Windows plays nothing for
    /// any page.
    pub audible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Link {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Reading<T> {
    Measured(T),
    Estimated(T),
    #[default]
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Metrics {
    /// Browser process tree, with each process counted once.
    pub cpu_percent: Reading<f64>,
    pub private_bytes: Reading<u64>,
    pub working_set_bytes: Reading<u64>,
    pub process_count: Reading<u32>,
    pub system_available_bytes: Reading<u64>,
    pub system_total_bytes: Reading<u64>,
    pub startup_ms: Reading<u64>,
    pub last_restore_ms: Reading<u64>,
    pub on_battery: Reading<bool>,
    pub samples: Vec<Sample>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sample {
    pub elapsed_ms: u64,
    pub private_bytes: Reading<u64>,
    pub cpu_percent: Reading<f64>,
}

/// Immutable browser state. Only the host can change it. Collections are newest first.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub tabs: Vec<Tab>,
    pub active: TabId,
    pub settings: Settings,
    pub profile: String,
    pub private: bool,
    pub can_reopen: bool,
    pub groups: Arc<[Group]>,
    /// Closed tabs that can be opened again, newest first.
    pub closed: Arc<[ClosedTab]>,
    /// Address of the user's own search engine with `%s` for the words, or nothing.
    pub search_template: Arc<str>,
    /// What a new tab page offers. Only kept up to date while one is shown.
    pub sites: Arc<[Site]>,
    pub bookmarks: Arc<[Bookmark]>,
    pub history: History,
    /// Other browsers, once the user asked for them.
    pub browsers: Arc<[BrowserProfile]>,
    /// Number of the current day at this place, for names such as "Today".
    pub today: i64,
    /// Address of the user's own DNS server, or nothing.
    pub dns_template: Arc<str>,
    pub metrics: Metrics,
    pub status: Option<String>,
    /// Temporary link preview for the active page. Must not change viewport bounds.
    pub hovered_url: Option<String>,
    pub restart_required: bool,
    /// Sites (host names) whose pages never rest.
    pub awake: Arc<[String]>,
    /// Measured by the last "free memory" command.
    pub freed: Option<Freed>,
    /// A "free memory" command is still at work.
    pub freeing: bool,
    /// Newest first. Kept in memory only.
    pub downloads: Arc<[Download]>,
    /// Only filled while the page of passwords is in front.
    pub passwords: Passwords,
    /// The window fills the screen because the user wants that for every page.
    pub fullscreen: bool,
    pub update: Update,
}

impl Snapshot {
    pub fn selected(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active)
    }

    /// Only the page is visible.
    pub fn fills_screen(&self) -> bool {
        self.fullscreen || self.selected().is_some_and(|t| t.fullscreen)
    }
}

/// Commands are in-process only. Never deserialize commands from web content or IPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    NewTab,
    CloseTab(TabId),
    Select(TabId),
    /// Destination index after removal, clamped within the pin partition.
    Move(TabId, usize),
    TogglePin(TabId),
    ToggleMute(TabId),
    Duplicate(TabId),
    Reopen,
    CloseActive,
    Cycle(i32),
    /// Zero-based index. usize::MAX selects the last tab.
    SelectIndex(usize),
    Submit(String),
    Open(Page),
    Passwords(PasswordAction),
    Back,
    Forward,
    Reload,
    ReloadIgnoringCache,
    Stop,
    FocusAddress,
    FocusContent,
    ShowMenu,
    ShowFind,
    Find {
        text: String,
        forward: bool,
        match_case: bool,
    },
    FindNext {
        forward: bool,
    },
    StopFind,
    ToggleLayout,
    SetSettings(Settings),
    ToggleBookmark,
    RemoveBookmark(String),
    ClearHistory,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Print,
    NewPrivateWindow,
    Discard(TabId),
    /// Collects garbage in the background and puts every page to sleep that may.
    FreeMemory,
    /// Adds or removes a site whose pages never rest.
    KeepAwake {
        site: String,
        on: bool,
    },
    Download(DownloadId, DownloadAction),
    /// Removes everything that has ended from the list. Files stay.
    ClearDownloads,
    /// Something from the menu of the page, for the place where it was opened.
    InPage(PageAction),
    /// Leaves the full screen of a page, or changes that of the window.
    ToggleFullscreen,
    /// Opens or closes the developer tools of the selected page.
    ToggleTools,
    /// For the question with this number.
    Answer(u64, Answer),
    /// Asks again for one permission of the site in the selected tab, or for all.
    ResetPermission(Option<Permission>),
    CopyAddress(TabId),
    LayoutChanged,
    CloseWindow,
    /// Forgets one page on one day.
    RemoveVisit {
        url: String,
        day: i64,
    },
    RemoveDay(i64),
    /// Replaces the bookmark with this address.
    EditBookmark {
        url: String,
        to: Bookmark,
    },
    /// Looks for other browsers on this computer and then shows what was found.
    FindBrowsers,
    /// Reads what the user chose from one of them.
    ImportFrom {
        browser: usize,
        bookmarks: bool,
        history: bool,
    },
    /// Both ask for a file first.
    ImportBookmarks,
    ExportBookmarks,
    /// Opens something of the shell from a shortcut or a menu.
    Show(Panel),
    Clear(ClearData),
    /// What the site of the selected tab stores.
    ClearSite,
    /// Opens the failed page of the selected tab without encryption.
    UseHttp,
    /// Turns the protection on or off for the site of the selected tab.
    ToggleProtection,
    /// Uses this DNS server from now on.
    SetDns(String),
    ReopenClosed(u64),
    /// Uses this search engine from now on. The address has `%s` for the words.
    SetSearch(String),
    /// Keeps a shortcut on the new tab page, or replaces the one with the first address.
    PinSite {
        old: Option<String>,
        site: Link,
    },
    UnpinSite(String),
    /// Starts a group with this tab.
    NewGroup {
        tab: TabId,
        name: String,
        color: GroupColor,
    },
    /// Puts a tab into a group, or takes it out of its own.
    SetGroup(TabId, Option<GroupId>),
    /// Changes name, colour or whether it is collapsed.
    EditGroup(Group),
    /// Moves a whole group past its neighbour.
    MoveGroup {
        id: GroupId,
        forward: bool,
    },
    /// The tabs stay.
    Ungroup(GroupId),
    Update(UpdateAction),
}
