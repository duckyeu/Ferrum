//! Downloads. Chromium writes into a `.part` file with a name of ours. Only a complete
//! file that carries the mark of the web gets its real name, and a file that can harm
//! the computer only after the user kept it. Nothing is ever opened by itself.
use crate::{
    client::Target,
    events::{Event, Events, Key},
    folders,
};
use cef::*;
use ferrum_contract::{Download, DownloadAction, DownloadId, DownloadState, TabId};
use ferrum_core::files::{Burst, is_dangerous, safe_name};
use ferrum_core::navigation::WebUrl;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// What Chromium says about a download.
pub enum Transfer {
    Begin {
        engine: u32,
        key: Key,
        name: String,
        host: String,
        /// Address for another try, unless a form was sent.
        url: Option<WebUrl>,
        received: u64,
        total: Option<u64>,
        /// Executing it starts writing. Dropping it cancels the download.
        go: BeforeDownloadCallback,
    },
    Update {
        engine: u32,
        phase: Phase,
        received: u64,
        total: Option<u64>,
        speed: u64,
        control: Option<DownloadItemCallback>,
    },
    /// The user chose a file, or nothing.
    Chosen(DownloadId, Option<PathBuf>),
    /// The end of work on the disk.
    Marked(DownloadId, Result<(), &'static str>),
    Named(DownloadId, Result<PathBuf, &'static str>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Running,
    Paused,
    Complete,
    Cancelled,
    Interrupted(DownloadInterruptReason),
}

fn size(value: i64) -> Option<u64> {
    u64::try_from(value).ok().filter(|&v| v > 0)
}

wrap_download_handler! {
    pub struct Handler { target: Target }
    impl DownloadHandler {
        fn can_download(&self, _browser: Option<&mut Browser>, url: Option<&CefString>, method: Option<&CefString>) -> i32 {
            // Only a plain request can be made again later. Remember the others.
            if method.is_none_or(|m| !m.to_string().eq_ignore_ascii_case("GET")) {
                let mut forms = self.target.forms.lock().unwrap_or_else(|e| e.into_inner());
                if forms.len() == 64 { forms.remove(0); }
                forms.push(url.map(CefString::to_string).unwrap_or_default());
            }
            1
        }
        fn on_before_download(&self, browser: Option<&mut Browser>, item: Option<&mut DownloadItem>,
            name: Option<&CefString>, callback: Option<&mut BeforeDownloadCallback>) -> i32 {
            let (Some(item), Some(go)) = (item, callback) else { return 1 };
            let first = CefString::from(&item.original_url()).to_string();
            let last = CefString::from(&item.url()).to_string();
            let form = {
                let forms = self.target.forms.lock().unwrap_or_else(|e| e.into_inner());
                forms.contains(&first) || forms.contains(&last)
            };
            // A file that a page made itself has the host of the page.
            let host = host_of(&last).or_else(|| {
                let page = browser?.main_frame()?;
                host_of(&CefString::from(&page.url()).to_string())
            });
            self.target.bus.send(Event::Transfer(Transfer::Begin {
                engine: item.id(),
                key: self.target.key,
                name: safe_name(&name.map(CefString::to_string).unwrap_or_default()),
                host: host.unwrap_or_default(),
                url: (!form).then(|| WebUrl::parse(&first)).flatten(),
                received: size(item.received_bytes()).unwrap_or(0),
                total: size(item.total_bytes()),
                go: go.clone(),
            }));
            1
        }
        fn on_download_updated(&self, _browser: Option<&mut Browser>, item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>) {
            let Some(item) = item.filter(|i| i.is_valid() != 0) else { return };
            let phase = if item.is_complete() != 0 {
                Phase::Complete
            } else if item.is_canceled() != 0 {
                Phase::Cancelled
            } else if item.is_interrupted() != 0 {
                Phase::Interrupted(item.interrupt_reason())
            } else if item.is_paused() != 0 {
                Phase::Paused
            } else {
                Phase::Running
            };
            self.target.bus.send(Event::Transfer(Transfer::Update {
                engine: item.id(),
                phase,
                received: size(item.received_bytes()).unwrap_or(0),
                total: size(item.total_bytes()),
                speed: size(item.current_speed()).unwrap_or(0),
                control: callback.map(|c| c.clone()),
            }));
        }
    }
}

fn explain(reason: DownloadInterruptReason) -> &'static str {
    use DownloadInterruptReason as Why;
    match reason {
        Why::FILE_ACCESS_DENIED => "Windows denied access to the folder",
        Why::FILE_NO_SPACE => "There is not enough space on the drive",
        Why::FILE_NAME_TOO_LONG => "The path is too long",
        Why::FILE_TOO_LARGE => "The file is too large for this drive",
        Why::FILE_VIRUS_INFECTED => "Windows found a virus in the file",
        Why::FILE_BLOCKED => "A rule of Windows blocked the file",
        Why::NETWORK_TIMEOUT => "The connection timed out",
        Why::NETWORK_DISCONNECTED | Why::NETWORK_FAILED => "The connection was lost",
        Why::NETWORK_SERVER_DOWN | Why::SERVER_UNREACHABLE => "The server cannot be reached",
        Why::SERVER_BAD_CONTENT => "The server has no such file",
        Why::SERVER_UNAUTHORIZED | Why::SERVER_FORBIDDEN => "The server refused access",
        Why::SERVER_CERT_PROBLEM => "The certificate of the server is not valid",
        _ => "The download did not complete",
    }
}

struct Entry {
    view: Download,
    engine: u32,
    key: Key,
    url: Option<WebUrl>,
    /// The connection was lost, so Chromium can go on where it stopped.
    resumable: bool,
    control: Option<DownloadItemCallback>,
    folder: PathBuf,
    /// The user agreed to replace a file with this name.
    replace: bool,
    part: Option<PathBuf>,
    file: Option<PathBuf>,
    waiting: Option<BeforeDownloadCallback>,
}

/// What the application has to do for the manager.
pub enum Ask {
    Nothing,
    Status(String),
    /// Make the request again.
    Fetch(WebUrl),
}

pub struct Downloads {
    bus: Events,
    parent: isize,
    private: bool,
    folder: Option<PathBuf>,
    list: Vec<Entry>,
    next: u64,
    bursts: HashMap<Key, Burst>,
}

impl Downloads {
    pub fn new(bus: Events, parent: isize, private: bool) -> Self {
        Self {
            bus,
            parent,
            private,
            folder: None,
            list: Vec::new(),
            next: 1,
            bursts: HashMap::new(),
        }
    }

    /// The list for the shell, newest first.
    pub fn list(&self) -> Arc<[Download]> {
        self.list.iter().rev().map(|e| e.view.clone()).collect()
    }

    pub fn running_from(&self, tab: TabId) -> u32 {
        let from = |e: &&Entry| e.key.id == tab && e.view.is_active();
        self.list.iter().filter(from).count() as u32
    }

    pub fn is_running_from(&self, key: Key) -> bool {
        self.list.iter().any(|e| e.key == key && e.view.is_active())
    }

    /// Something would be lost if the browser ended now.
    pub fn is_unfinished(&self) -> bool {
        self.list
            .iter()
            .any(|e| e.view.is_active() || e.view.state == DownloadState::Unconfirmed)
    }

    /// Returns false if there was nothing new.
    pub fn see(&mut self) -> bool {
        let mut changed = false;
        for entry in &mut self.list {
            let ended = !entry.view.is_active() && entry.view.state != DownloadState::Unconfirmed;
            if ended && !entry.view.seen {
                entry.view.seen = true;
                changed = true;
            }
        }
        changed
    }

    fn entry(&mut self, id: DownloadId) -> Option<&mut Entry> {
        self.list.iter_mut().find(|e| e.view.id == id)
    }

    pub fn handle(&mut self, transfer: Transfer, ask_place: bool) -> Ask {
        match transfer {
            Transfer::Begin {
                engine,
                key,
                name,
                host,
                url,
                received,
                total,
                go,
            } => {
                if let Some(entry) = self.list.iter_mut().find(|e| e.engine == engine) {
                    // An interrupted download goes on in the file it had.
                    if let Some(part) = &entry.part {
                        go.cont(Some(&CefString::from(part.to_string_lossy().as_ref())), 0);
                    }
                    return Ask::Nothing;
                }
                if self.bursts.len() > 64 {
                    self.bursts.clear();
                }
                if !self.bursts.entry(key).or_default().allow(Instant::now()) {
                    return Ask::Status(
                        "Ferrum stopped a page that started many downloads at once.".into(),
                    );
                }
                let folder = match &self.folder {
                    Some(folder) => folder.clone(),
                    None => match folders::downloads() {
                        Some(folder) => self.folder.insert(folder).clone(),
                        None => {
                            return Ask::Status(
                                "Windows has no Downloads folder for this account.".into(),
                            );
                        }
                    },
                };
                let id = DownloadId(self.next);
                self.next += 1;
                self.list.push(Entry {
                    view: Download {
                        id,
                        name: name.clone(),
                        host,
                        received,
                        total,
                        can_retry: url.is_some(),
                        ..Default::default()
                    },
                    engine,
                    key,
                    url,
                    resumable: false,
                    control: None,
                    folder: folder.clone(),
                    replace: false,
                    part: None,
                    file: None,
                    waiting: Some(go),
                });
                if ask_place {
                    let bus = self.bus.clone();
                    folders::choose(self.parent, folder, name, move |file| {
                        bus.send(Event::Transfer(Transfer::Chosen(id, file)));
                    });
                    return Ask::Nothing;
                }
                self.start(id)
            }
            Transfer::Chosen(id, file) => {
                let Some(entry) = self.entry(id) else {
                    return Ask::Nothing;
                };
                let Some((folder, name)) = file.as_ref().and_then(|f| {
                    Some((f.parent()?.to_owned(), f.file_name()?.to_str()?.to_owned()))
                }) else {
                    // Dropping the unused callback cancels the download.
                    self.list.retain(|e| e.view.id != id);
                    return Ask::Nothing;
                };
                entry.folder = folder;
                entry.view.name = name;
                entry.replace = true;
                self.start(id)
            }
            Transfer::Update {
                engine,
                phase,
                received,
                total,
                speed,
                control,
            } => {
                let (bus, private) = (self.bus.clone(), self.private);
                let Some(entry) = self.list.iter_mut().find(|e| e.engine == engine) else {
                    return Ask::Nothing;
                };
                if control.is_some() {
                    entry.control = control;
                }
                if !entry.view.is_active() {
                    return Ask::Nothing;
                }
                entry.view.received = received;
                entry.view.total = total.or(entry.view.total);
                entry.view.speed = speed;
                match phase {
                    Phase::Running => entry.view.state = DownloadState::Running,
                    Phase::Paused => entry.view.state = DownloadState::Paused,
                    Phase::Cancelled => {
                        entry.view.state = DownloadState::Cancelled;
                        entry.waiting = None;
                        entry.discard();
                    }
                    Phase::Interrupted(reason) => {
                        use DownloadInterruptReason as Why;
                        entry.resumable = matches!(
                            reason,
                            Why::NETWORK_FAILED
                                | Why::NETWORK_TIMEOUT
                                | Why::NETWORK_DISCONNECTED
                                | Why::NETWORK_SERVER_DOWN
                        );
                        entry.view.state = DownloadState::Failed(explain(reason));
                    }
                    Phase::Complete => {
                        entry.engine = 0;
                        entry.control = None;
                        entry.view.total = Some(received);
                        let id = entry.view.id;
                        if let Some(part) = entry.part.clone() {
                            std::thread::spawn(move || {
                                let result = folders::mark(&part, private);
                                bus.send(Event::Transfer(Transfer::Marked(id, result)));
                            });
                        }
                    }
                }
                Ask::Nothing
            }
            Transfer::Marked(id, result) => {
                let Some(entry) = self.entry(id) else {
                    return Ask::Nothing;
                };
                if let Err(reason) = result {
                    entry.view.state = DownloadState::Failed(reason);
                    entry.discard();
                } else if is_dangerous(&entry.view.name) {
                    entry.view.state = DownloadState::Unconfirmed;
                } else {
                    self.name(id);
                }
                Ask::Nothing
            }
            Transfer::Named(id, result) => {
                let Some(entry) = self.entry(id) else {
                    return Ask::Nothing;
                };
                match result {
                    Ok(file) => {
                        if let Some(name) = file.file_name() {
                            entry.view.name = name.to_string_lossy().into_owned();
                        }
                        entry.part = None;
                        entry.file = Some(file);
                        entry.view.state = DownloadState::Done;
                        Ask::Status(format!("{} is in your downloads.", entry.view.name))
                    }
                    Err(reason) => {
                        entry.view.state = DownloadState::Failed(reason);
                        entry.discard();
                        Ask::Nothing
                    }
                }
            }
        }
    }

    fn start(&mut self, id: DownloadId) -> Ask {
        let Some(entry) = self.entry(id) else {
            return Ask::Nothing;
        };
        match folders::part(&entry.folder) {
            Ok(part) => {
                if let Some(go) = entry.waiting.take() {
                    go.cont(Some(&CefString::from(part.to_string_lossy().as_ref())), 0);
                }
                entry.part = Some(part);
            }
            Err(_) => {
                entry.waiting = None;
                entry.view.state = DownloadState::Failed("The folder cannot be written to");
            }
        }
        Ask::Nothing
    }

    /// Gives a complete file its real name.
    fn name(&mut self, id: DownloadId) {
        let bus = self.bus.clone();
        let Some(entry) = self.entry(id) else { return };
        let Some(part) = entry.part.clone() else {
            return;
        };
        let (folder, name) = (entry.folder.clone(), entry.view.name.clone());
        let replace = entry.replace;
        std::thread::spawn(move || {
            let result = folders::finish(&part, &folder, &name, replace);
            bus.send(Event::Transfer(Transfer::Named(id, result)));
        });
    }

    /// `alive` tells whether the page that started a download still exists.
    pub fn act(
        &mut self,
        id: DownloadId,
        action: DownloadAction,
        alive: impl Fn(Key) -> bool,
    ) -> Ask {
        let Some(entry) = self.entry(id) else {
            return Ask::Nothing;
        };
        let state = entry.view.state.clone();
        match (action, state) {
            (DownloadAction::Pause, DownloadState::Running) => {
                if let Some(control) = &entry.control {
                    control.pause();
                }
            }
            (DownloadAction::Resume, DownloadState::Paused) => {
                if let Some(control) = &entry.control {
                    control.resume();
                }
            }
            (DownloadAction::Cancel, DownloadState::Running | DownloadState::Paused) => {
                if let Some(control) = entry.control.take() {
                    control.cancel();
                }
                entry.waiting = None;
                entry.view.state = DownloadState::Cancelled;
                entry.discard();
            }
            (DownloadAction::Retry, DownloadState::Failed(_) | DownloadState::Cancelled) => {
                let Some(url) = entry.url.clone() else {
                    return Ask::Nothing;
                };
                if std::mem::take(&mut entry.resumable)
                    && alive(entry.key)
                    && let Some(control) = &entry.control
                {
                    control.resume();
                    entry.view.state = DownloadState::Running;
                    return Ask::Nothing;
                }
                if let Some(control) = entry.control.take() {
                    control.cancel();
                }
                entry.discard();
                self.list.retain(|e| e.view.id != id);
                return Ask::Fetch(url);
            }
            (DownloadAction::Keep, DownloadState::Unconfirmed) => self.name(id),
            (DownloadAction::Discard, DownloadState::Unconfirmed) => {
                entry.view.state = DownloadState::Cancelled;
                entry.discard();
            }
            (DownloadAction::Open | DownloadAction::ShowInFolder, DownloadState::Done) => {
                let Some(file) = entry.file.clone() else {
                    return Ask::Nothing;
                };
                if !file.is_file() {
                    return Ask::Status("The file was moved or deleted.".into());
                }
                let parent = self.parent;
                std::thread::spawn(move || {
                    if action == DownloadAction::Open {
                        folders::open(parent, &file);
                    } else {
                        folders::show(&file);
                    }
                });
            }
            (DownloadAction::Remove, state)
                if !entry.view.is_active() && state != DownloadState::Unconfirmed =>
            {
                if let Some(control) = entry.control.take() {
                    control.cancel();
                }
                entry.discard();
                self.list.retain(|e| e.view.id != id);
            }
            _ => {}
        }
        Ask::Nothing
    }

    pub fn clear(&mut self) {
        let ended: Vec<DownloadId> = self.list.iter().map(|e| e.view.id).collect();
        for id in ended {
            self.act(id, DownloadAction::Remove, |_| false);
        }
    }

    /// Ends everything that runs and removes files without a final name.
    pub fn abandon(&mut self) {
        for entry in &mut self.list {
            entry.waiting = None;
            if let Some(control) = entry.control.take()
                && entry.view.is_active()
            {
                control.cancel();
            }
        }
    }

    /// Called when Chromium has let go of the files.
    pub fn clean_up(&mut self) {
        for entry in &mut self.list {
            if let Some(part) = entry.part.take() {
                let _ = std::fs::remove_file(part);
            }
        }
    }
}

impl Entry {
    /// Removes the unfinished file. Chromium deletes it too when it cancels.
    fn discard(&mut self) {
        if let Some(part) = self.part.take() {
            std::thread::spawn(move || folders::remove(&part));
        }
    }
}

fn host_of(url: &str) -> Option<String> {
    let url = WebUrl::parse(url.strip_prefix("blob:").unwrap_or(url))?;
    let (_, rest) = url.as_str().split_once("://")?;
    Some(rest.split(['/', '?', '#']).next()?.into())
}
