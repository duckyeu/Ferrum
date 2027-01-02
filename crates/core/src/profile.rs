//! Versioned profile records and a coalescing, single-writer atomic store.
//! This store never accepts credentials, cookies, POST data, or HTML.
use crate::bangs;
use crate::bookmarks;
use crate::groups::{MAX_GROUPS, clean_name};
use crate::history::{self, Log};
use crate::navigation::{WebUrl, clean_title, internal_page};
use crate::privacy;
use crate::sites::MAX_PINS;
use ferrum_contract::{Accent, Bookmark, Group, GroupId, History, Link, SearchEngine, Settings};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use tempfile::NamedTempFile;

/// Ferrum may go back to an older version after an update that does not start. Such an old
/// version keeps fields and settings that it does not know, so adding some needs no new
/// number. A change that an older version would misread needs one, and the release before it
/// must already be able to read the new form.
const VERSION: u32 = 1;
const MAX_DOCUMENT_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_TABS: usize = 512;
pub const MAX_TRAIL: usize = 24;
pub const MAX_AWAKE: usize = 200;
pub const MAX_UNPROTECTED: usize = 1000;

/// A profile name is a single directory component. Windows treats device names,
/// trailing dots and DOS device extensions specially even under an absolute path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileName(String);

impl ProfileName {
    pub fn parse(name: &str) -> Option<Self> {
        if name.is_empty()
            || name.len() > 40
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return None;
        }
        let lower = name.to_ascii_lowercase();
        if matches!(lower.as_str(), "aux" | "con" | "nul" | "prn")
            || (lower.len() == 4
                && matches!(&lower[..3], "com" | "lpt")
                && lower.as_bytes()[3].is_ascii_digit())
        {
            return None;
        }
        Some(Self(lower))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for ProfileName {
    fn default() -> Self {
        Self("default".into())
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub muted: bool,
    /// Recoverable GET navigation only, nearest entry last.
    pub back: Vec<String>,
    pub forward: Vec<String>,
    #[serde(default)]
    pub group: Option<GroupId>,
}

#[derive(Clone, Deserialize)]
pub struct ProfileData {
    version: u32,
    #[serde(deserialize_with = "readable")]
    pub settings: Settings,
    #[serde(deserialize_with = "shared")]
    pub bookmarks: Arc<[Bookmark]>,
    /// Older profiles kept their history here. It now has a file of its own.
    #[serde(rename = "history")]
    legacy: Vec<Link>,
    #[serde(skip)]
    pub history: History,
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    /// Host names of sites whose pages never rest.
    #[serde(default)]
    pub awake: Vec<String>,
    #[serde(default)]
    pub dns_template: String,
    /// Hosts the user turned the protection off for.
    #[serde(default)]
    pub unprotected: Vec<String>,
    #[serde(default)]
    pub search_template: String,
    /// Shortcuts on the new tab page.
    #[serde(default)]
    pub pins: Vec<Link>,
    #[serde(default)]
    pub groups: Vec<Group>,
    /// Restores the tabs at the next start even if the settings say otherwise.
    #[serde(default)]
    pub resume: bool,
    /// Fields of a newer Ferrum, until they move to `kept`.
    #[serde(flatten)]
    later: Map<String, Value>,
    #[serde(skip)]
    kept: Arc<Kept>,
}

/// What a newer Ferrum wrote and this one does not understand. It goes back into the file.
#[derive(Default)]
struct Kept {
    fields: Map<String, Value>,
    settings: Map<String, Value>,
    /// Names and default values of settings that this version could not read.
    unread: Map<String, Value>,
}

impl Kept {
    fn merge(&self, settings: Settings) -> Value {
        let mut value = serde_json::to_value(settings).unwrap_or_default();
        if let Value::Object(now) = &mut value {
            add_unknown(now, &self.settings);
            for (name, default) in &self.unread {
                // Unless the user chose something else meanwhile.
                if now.get(name) == Some(default)
                    && let Some(old) = self.settings.get(name)
                {
                    now.insert(name.clone(), old.clone());
                }
            }
        }
        value
    }
}

fn add_unknown(now: &mut Map<String, Value>, old: &Map<String, Value>) {
    for (name, value) in old {
        match (now.get_mut(name), value) {
            (None, _) => {
                now.insert(name.clone(), value.clone());
            }
            (Some(Value::Object(now)), Value::Object(old)) => add_unknown(now, old),
            _ => {}
        }
    }
}

/// Settings with defaults for every value that this version does not know.
fn readable<'de, D: Deserializer<'de>>(from: D) -> Result<Settings, D::Error> {
    Map::deserialize(from).map(|map| understand(map).0)
}

fn understand(mut map: Map<String, Value>) -> (Settings, Map<String, Value>) {
    let mut unread = Map::new();
    if let Ok(settings) = serde_json::from_value(Value::Object(map.clone())) {
        return (settings, unread);
    }
    let defaults = serde_json::to_value(Settings::default()).unwrap_or_default();
    map.retain(|name, value| {
        let alone = Map::from_iter([(name.clone(), value.clone())]);
        let fits = serde_json::from_value::<Settings>(Value::Object(alone)).is_ok();
        if !fits {
            unread.insert(name.clone(), defaults[name.as_str()].clone());
        }
        fits
    });
    let settings = serde_json::from_value(Value::Object(map)).unwrap_or_default();
    (settings, unread)
}

impl Serialize for ProfileData {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        // Without `..`, so that a new field cannot be forgotten here.
        let Self {
            version,
            settings,
            bookmarks,
            legacy,
            history: _,
            tabs,
            active,
            awake,
            dns_template,
            unprotected,
            search_template,
            pins,
            groups,
            resume,
            later: _,
            kept,
        } = self;
        let mut map = to.serialize_map(None)?;
        map.serialize_entry("version", version)?;
        map.serialize_entry("settings", &kept.merge(*settings))?;
        map.serialize_entry("bookmarks", bookmarks.as_ref())?;
        map.serialize_entry("history", legacy)?;
        map.serialize_entry("tabs", tabs)?;
        map.serialize_entry("active", active)?;
        map.serialize_entry("awake", awake)?;
        map.serialize_entry("dns_template", dns_template)?;
        map.serialize_entry("unprotected", unprotected)?;
        map.serialize_entry("search_template", search_template)?;
        map.serialize_entry("pins", pins)?;
        map.serialize_entry("groups", groups)?;
        map.serialize_entry("resume", resume)?;
        for (name, value) in &kept.fields {
            map.serialize_entry(name, value)?;
        }
        map.end()
    }
}

impl Default for ProfileData {
    fn default() -> Self {
        Self {
            version: VERSION,
            settings: Settings::default(),
            bookmarks: Arc::default(),
            legacy: vec![],
            history: History::default(),
            tabs: vec![],
            active: 0,
            awake: vec![],
            search_template: String::new(),
            pins: vec![],
            groups: vec![],
            dns_template: String::new(),
            unprotected: vec![],
            resume: false,
            later: Map::new(),
            kept: Arc::default(),
        }
    }
}

pub fn validated_settings(mut settings: Settings) -> Settings {
    settings.sidebar_width = settings.sidebar_width.clamp(160, 480);
    if let Accent::Custom(value) = &mut settings.accent {
        *value &= 0xff_ffff;
    }
    settings
}

/// A host name exactly as `WebUrl::host` returns it.
pub fn is_site(site: &str) -> bool {
    let url = if site.contains(':') {
        format!("https://[{site}]/")
    } else {
        format!("https://{site}/")
    };
    WebUrl::parse(&url).is_some_and(|url| url.host() == site)
}

/// Unchanged lists are shared with the browser instead of copied for every save.
fn shared<'de, T: Deserialize<'de>, D: Deserializer<'de>>(from: D) -> Result<Arc<[T]>, D::Error> {
    Vec::deserialize(from).map(Into::into)
}

impl ProfileData {
    /// Treat the on-disk record as untrusted. Never interpret it as an omnibox query.
    fn validate(&mut self) -> io::Result<()> {
        if self.version != VERSION {
            return Err(io::Error::new(
                ErrorKind::Unsupported,
                "Unsupported Ferrum profile version",
            ));
        }
        self.settings = validated_settings(self.settings);
        self.awake.retain(|site| is_site(site));
        self.awake.truncate(MAX_AWAKE);
        self.bookmarks = bookmarks::sanitize(self.bookmarks.iter().cloned()).into();
        self.dns_template = privacy::dns_server(&self.dns_template).unwrap_or_default();
        self.unprotected.truncate(MAX_UNPROTECTED);
        self.search_template = bangs::custom(&self.search_template).unwrap_or_default();
        if self.search_template.is_empty() && self.settings.search == SearchEngine::Custom {
            self.settings.search = SearchEngine::default();
        }
        self.groups.truncate(MAX_GROUPS);
        for group in &mut self.groups {
            group.name = clean_name(&group.name);
        }
        let mut seen = std::collections::HashSet::new();
        self.groups.retain(|g| seen.insert(g.id));
        self.pins.truncate(MAX_PINS);
        self.pins.retain_mut(|pin| {
            pin.title = clean_title(&pin.title);
            let url = WebUrl::parse(&pin.url).map(WebUrl::into_string);
            url.is_some_and(|url| {
                pin.url = url;
                true
            })
        });
        self.legacy.truncate(500);
        self.tabs.truncate(MAX_TABS);
        if !self.settings.restore_session && !self.resume {
            self.tabs.clear();
        }
        for tab in &mut self.tabs {
            if let Some(url) = WebUrl::parse(&tab.url) {
                tab.url = url.into_string();
                tab.title = clean_title(&tab.title);
                for trail in [&mut tab.back, &mut tab.forward] {
                    trail.truncate(MAX_TRAIL);
                    trail.retain_mut(|value| {
                        if let Some(url) = WebUrl::parse(value) {
                            *value = url.into_string();
                            true
                        } else {
                            false
                        }
                    });
                }
            } else if internal_page(&tab.url).is_some() {
                tab.title.clear();
                tab.back.clear();
                tab.forward.clear();
            } else {
                *tab = SavedTab::default();
            }
        }
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        Ok(())
    }
}

fn read_record(file: &Path) -> io::Result<ProfileData> {
    let source = match File::open(file) {
        Ok(source) => source,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(ProfileData::default()),
        Err(e) => return Err(e),
    };
    let mut bytes = vec![];
    source
        .take(MAX_DOCUMENT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Profile exceeds the size limit",
        ));
    }
    let mut data: ProfileData = serde_json::from_slice(&bytes)
        .map_err(|_| io::Error::new(ErrorKind::InvalidData, "Unreadable Ferrum profile"))?;
    #[derive(Deserialize)]
    struct Raw {
        settings: Map<String, Value>,
    }
    if let Ok(Raw { settings }) = serde_json::from_slice(&bytes) {
        data.kept = Arc::new(Kept {
            fields: std::mem::take(&mut data.later),
            unread: understand(settings.clone()).1,
            settings,
        });
    }
    data.validate()?;
    Ok(data)
}

/// Stop the serializer at the file limit instead of allocating an intermediate
/// copy of every URL in a large collection of navigation trails.
struct BoundedJson {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for BoundedJson {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(ErrorKind::FileTooLarge.into());
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn reserve_item(
    item: &impl Serialize,
    comma: bool,
    remaining: &mut usize,
    scratch: &mut Vec<u8>,
) -> io::Result<bool> {
    scratch.clear();
    serde_json::to_writer(&mut *scratch, item)?;
    let cost = scratch.len() + usize::from(comma);
    if cost > *remaining {
        return Ok(false);
    }
    *remaining -= cost;
    Ok(true)
}

fn encode_record(mut data: ProfileData, limit: usize) -> io::Result<Vec<u8>> {
    let mut output = BoundedJson {
        bytes: Vec::new(),
        limit,
    };
    match serde_json::to_writer(&mut output, &data) {
        Ok(()) => return Ok(output.bytes),
        Err(e) if e.io_error_kind() == Some(ErrorKind::FileTooLarge) => {}
        Err(e) => return Err(e.into()),
    }
    // Keep settings, user bookmarks and all current tab addresses. Add one level
    // of navigation per tab at a time. Never drop the nearest Back or Forward
    // entry while preserving a more distant one.
    let mut trails: Vec<_> = data
        .tabs
        .iter_mut()
        .map(|tab| {
            (
                std::mem::take(&mut tab.back),
                std::mem::take(&mut tab.forward),
            )
        })
        .collect();
    output.bytes.clear();
    serde_json::to_writer(&mut output, &data)?;
    let mut remaining = limit - output.bytes.len();
    let mut scratch = Vec::new();
    for _ in 0..MAX_TRAIL {
        for (tab, (back, forward)) in data.tabs.iter_mut().zip(&mut trails) {
            for (dest, source) in [(&mut tab.back, back), (&mut tab.forward, forward)] {
                if let Some(url) = source.pop() {
                    if reserve_item(&url, !dest.is_empty(), &mut remaining, &mut scratch)? {
                        dest.push(url);
                    } else {
                        source.clear();
                    }
                }
            }
        }
    }
    for tab in &mut data.tabs {
        tab.back.reverse();
        tab.forward.reverse();
    }
    output.bytes.clear();
    serde_json::to_writer(&mut output, &data)?;
    Ok(output.bytes)
}

fn write_record(file: &Path, data: ProfileData) -> io::Result<()> {
    replace_file(file, &encode_record(data, MAX_DOCUMENT_BYTES as usize)?)
}

pub(crate) fn replace_file(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp = NamedTempFile::new_in(file.parent().ok_or(ErrorKind::InvalidInput)?)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    // Same-directory replacement keeps an interrupted write from truncating the last record.
    temp.persist(file).map_err(|e| e.error)?;
    Ok(())
}

/// Held while the profile is open. The removal of Ferrum looks at it too.
pub const LOCK: &str = "profile.lock";

pub struct Profile {
    pub directory: PathBuf,
    /// Reads the history while the engine starts.
    reader: Option<JoinHandle<io::Result<Log>>>,
    log: Option<Log>,
    /// History that still has to move to its own file.
    legacy: Vec<Link>,
    kept: Arc<Kept>,
    _lock: File,
}

impl Profile {
    pub fn open(base: &Path, name: &ProfileName) -> io::Result<(Self, ProfileData)> {
        if !base.is_absolute() {
            return Err(ErrorKind::InvalidInput.into());
        }
        let directory = base.join(name.as_str());
        fs::create_dir_all(&directory)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join(LOCK))?;
        lock.try_lock().map_err(io::Error::from)?;
        let mut data = read_record(&directory.join("state.json"))?;
        let legacy = std::mem::take(&mut data.legacy);
        let folder = directory.clone();
        let reader = thread::Builder::new()
            .name("history-reader".into())
            .spawn(move || Log::open(&folder))?;
        Ok((
            Self {
                directory,
                reader: Some(reader),
                log: None,
                legacy,
                kept: data.kept.clone(),
                _lock: lock,
            },
            data,
        ))
    }

    /// Everything that was visited, once it is read. Comes separately from the rest so
    /// the window does not wait for a long history.
    pub fn history(&mut self) -> io::Result<History> {
        if let Some(reader) = self.reader.take() {
            let log = reader
                .join()
                .map_err(|_| io::Error::other("History reader stopped"))??;
            self.log = Some(log);
        }
        let log = self.log.as_ref().ok_or(ErrorKind::InvalidData)?;
        Ok(history::adopt(log.history().clone(), &self.legacy))
    }

    /// Keep the lock in the worker until the last accepted snapshot has been written.
    pub fn writer(mut self, report_failure: impl Fn() + Send + 'static) -> io::Result<Writer> {
        self.history()?;
        let mut log = self.log.take().ok_or(ErrorKind::InvalidData)?;
        let pending = Arc::new(Mutex::new(Pending::default()));
        let next = Arc::clone(&pending);
        let (wake, rx) = mpsc::sync_channel::<()>(1);
        let worker = thread::Builder::new()
            .name("profile-writer".into())
            .spawn(move || {
                let path = self.directory.join("state.json");
                let mut last_result = Ok(());
                while rx.recv().is_ok() {
                    let Pending { data, done } =
                        std::mem::take(&mut *next.lock().unwrap_or_else(|e| e.into_inner()));
                    if let Some(mut data) = data {
                        data.kept = self.kept.clone();
                        let history = log.save(&data.history);
                        // The old copy only goes when the new file is complete.
                        last_result = if history.is_err() && !self.legacy.is_empty() {
                            history
                        } else {
                            self.legacy.clear();
                            write_record(&path, data).and(history)
                        };
                        if last_result.is_err() {
                            report_failure();
                        }
                    }
                    for answer in done {
                        answer(last_result.is_ok());
                    }
                }
                drop(self);
                last_result
            })?;
        Ok(Writer {
            pending,
            wake: Some(wake),
            worker: Some(worker),
        })
    }
}

/// Learns whether a revision reached the disk.
type Done = Box<dyn FnOnce(bool) + Send>;

#[derive(Default)]
struct Pending {
    data: Option<ProfileData>,
    /// A newer revision replaces the data and still answers for the older ones.
    done: Vec<Done>,
}

/// A single pending value bounds memory during rapid interaction. Saving never
/// waits for filesystem I/O. Shutdown drains the newest accepted revision.
pub struct Writer {
    pending: Arc<Mutex<Pending>>,
    wake: Option<mpsc::SyncSender<()>>,
    worker: Option<JoinHandle<io::Result<()>>>,
}

impl Writer {
    pub fn save(&self, data: ProfileData) -> io::Result<()> {
        self.accept(data, None)
    }

    /// Reports from the writing thread when this revision or a newer one is on the disk.
    pub fn save_then(
        &self,
        data: ProfileData,
        done: impl FnOnce(bool) + Send + 'static,
    ) -> io::Result<()> {
        self.accept(data, Some(Box::new(done)))
    }

    fn accept(&self, data: ProfileData, done: Option<Done>) -> io::Result<()> {
        let wake = self.wake.as_ref().ok_or(ErrorKind::BrokenPipe)?;
        {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            pending.data = Some(data);
            pending.done.extend(done);
        }
        match wake.try_send(()) {
            Ok(()) | Err(mpsc::TrySendError::Full(())) => Ok(()),
            Err(mpsc::TrySendError::Disconnected(())) => Err(ErrorKind::BrokenPipe.into()),
        }
    }

    pub fn finish(&mut self) -> io::Result<()> {
        self.wake.take();
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| io::Error::other("Profile writer stopped"))??;
        }
        Ok(())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_contract::MemoryProfile;
    use ferrum_contract::Theme;

    #[test]
    fn rejects_directory_escape_and_device_names() {
        for name in [
            "..",
            ".\\foo",
            "a/b",
            "abc.",
            "User:other",
            " nul",
            "NUL",
            "LPT0",
            "CoM4",
            "profiles.exe",
            "C:\\",
            "",
        ] {
            assert!(ProfileName::parse(name).is_none());
        }
        assert_eq!(ProfileName::parse("Work-01").unwrap().as_str(), "work-01");
    }

    #[test]
    fn lock_is_per_profile_and_last_revision_survives() {
        let root = tempfile::tempdir().unwrap();
        let name = ProfileName::default();
        let (profile, mut record) = Profile::open(root.path(), &name).unwrap();
        let mut writer = profile
            .writer(|| panic!("unexpected write failure"))
            .unwrap();
        assert!(Profile::open(root.path(), &name).is_err());
        let other = ProfileName::parse("work").unwrap();
        let (mut profile, _) = Profile::open(root.path(), &other).unwrap();
        assert!(profile.history().unwrap().is_empty());
        for i in 0..50 {
            let url = format!("https://example.test/{i}");
            record.history = history::record(&record.history, &url, &format!("item {i}"), i);
            writer.save(record.clone()).unwrap();
        }
        record.settings.theme = Theme::Dark;
        writer.save(record).unwrap();
        writer.finish().unwrap();
        let (mut profile, saved) = Profile::open(root.path(), &name).unwrap();
        let history = profile.history().unwrap();
        assert_eq!(history.len(), 50);
        assert_eq!(saved.settings.theme, Theme::Dark);
        assert_eq!(&*history[0].title, "item 49");
    }

    #[test]
    fn a_save_is_confirmed_once_it_is_on_the_disk() {
        let root = tempfile::tempdir().unwrap();
        let name = ProfileName::default();
        let (profile, mut record) = Profile::open(root.path(), &name).unwrap();
        let path = profile.directory.join("history.log");
        let mut writer = profile.writer(|| ()).unwrap();
        record.history = history::record(&record.history, "https://gone.test/", "Gone", 1);
        writer.save(record.clone()).unwrap();
        record.history = History::default();
        let (tell, told) = mpsc::channel();
        writer
            .save_then(record.clone(), move |ok| {
                // Nothing was ever written if both revisions became one.
                let left = fs::read_to_string(path).unwrap_or_default();
                let left = left.contains("gone.test");
                tell.send((ok, left)).unwrap();
            })
            .unwrap();
        // A newer revision may replace the one with the question.
        writer.save(record).unwrap();
        assert_eq!(told.recv().unwrap(), (true, false));
        writer.finish().unwrap();
        assert!(told.recv().is_err());
    }

    #[test]
    fn corrupted_or_future_records_are_never_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let name = ProfileName::default();
        let (profile, mut record) = Profile::open(root.path(), &name).unwrap();
        let path = profile.directory.join("state.json");
        drop(profile);
        record.version += 1;
        write_record(&path, record).unwrap();
        assert_eq!(
            Profile::open(root.path(), &name).err().unwrap().kind(),
            ErrorKind::Unsupported
        );
        fs::write(&path, b"partial").unwrap();
        assert_eq!(
            Profile::open(root.path(), &name).err().unwrap().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(fs::read(path).unwrap(), b"partial");
    }

    /// An update did not start, and Ferrum went back to the version before it.
    #[test]
    fn what_a_newer_version_wrote_survives_an_older_one() {
        let root = tempfile::tempdir().unwrap();
        let name = ProfileName::default();
        let folder = root.path().join("default");
        fs::create_dir(&folder).unwrap();
        let file = folder.join("state.json");
        let newer = serde_json::json!({
            "version": 1,
            "settings": {
                "theme": "Dark", "accent": "Gold", "layout": "Bottom", "reader": {"size": 3},
                "clear_on_exit": {"cookies": true, "passwords": true},
            },
            "bookmarks": [], "history": [], "tabs": [], "active": 0, "workspaces": ["a", "b"],
        });
        fs::write(&file, newer.to_string()).unwrap();
        let (profile, mut data) = Profile::open(root.path(), &name).unwrap();
        assert_eq!(data.settings.theme, Theme::Dark);
        assert_eq!(data.settings.accent, Accent::default());
        assert!(data.settings.clear_on_exit.cookies);
        // As the browser does it: a new record from what it knows.
        let mut settings = data.settings;
        settings.theme = Theme::Light;
        settings.layout = ferrum_contract::Layout::Left;
        data = ProfileData {
            settings,
            ..Default::default()
        };
        let mut writer = profile.writer(|| panic!("save failed")).unwrap();
        writer.save(data).unwrap();
        writer.finish().unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved["workspaces"], newer["workspaces"]);
        let settings = &saved["settings"];
        assert_eq!(settings["accent"], "Gold", "nobody chose another");
        assert_eq!(settings["layout"], "Left", "the user chose another");
        assert_eq!(settings["theme"], "Light");
        assert_eq!(settings["reader"]["size"], 3);
        assert_eq!(settings["clear_on_exit"]["passwords"], true);
        assert!(Profile::open(root.path(), &name).is_ok());
    }

    #[test]
    fn oversized_session_reopens_with_bookmarks_addresses_and_nearest_trails() {
        let root = tempfile::tempdir().unwrap();
        let name = ProfileName::default();
        let (profile, mut data) = Profile::open(root.path(), &name).unwrap();
        let path = profile.directory.join("state.json");
        data.settings.theme = Theme::Light;
        data.bookmarks = [Bookmark {
            title: "Keep me".into(),
            url: "https://book.test/".into(),
            folder: "Folder".into(),
        }]
        .into();
        let long = "x".repeat(8000);
        data.tabs = (0..100)
            .map(|id| SavedTab {
                url: format!("https://example.test/{id}"),
                back: (0..MAX_TRAIL)
                    .map(|n| format!("https://example.test/{id}/{n}/{long}"))
                    .collect(),
                forward: vec![format!("https://example.test/{id}/after")],
                ..Default::default()
            })
            .collect();
        data.active = 74;
        let mut writer = profile.writer(|| panic!("save failed")).unwrap();
        writer.save(data).unwrap();
        writer.finish().unwrap();
        assert!(fs::metadata(path).unwrap().len() <= MAX_DOCUMENT_BYTES);
        let (_, data) = Profile::open(root.path(), &name).unwrap();
        assert_eq!(data.settings.theme, Theme::Light);
        assert_eq!(data.bookmarks[0].title, "Keep me");
        assert_eq!(data.active, 74);
        assert_eq!(data.tabs.len(), 100);
        for (i, tab) in data.tabs.iter().enumerate() {
            assert_eq!(tab.url, format!("https://example.test/{i}"));
            assert!(tab.back.len() < MAX_TRAIL);
            assert!(
                tab.back
                    .last()
                    .unwrap()
                    .starts_with(&format!("https://example.test/{i}/23/"))
            );
            assert_eq!(tab.forward, [format!("https://example.test/{i}/after")]);
        }
    }

    #[test]
    fn budget_uses_encoded_lengths_and_preserves_the_nearest_trail() {
        let data = ProfileData {
            tabs: vec![SavedTab {
                title: "Quoted \"x\" 👋".into(),
                back: (0..20)
                    .map(|i| format!("https://test.example/{i:02}"))
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut prefix = data.clone();
        prefix.tabs[0].back.drain(..17);
        let bytes = serde_json::to_vec(&prefix).unwrap();
        assert_eq!(encode_record(data, bytes.len()).unwrap(), bytes);
        assert!(encode_record(prefix, 4).is_err());
    }

    #[test]
    fn the_history_of_an_older_profile_moves_without_loss() {
        let root = tempfile::tempdir().unwrap();
        let name = ProfileName::default();
        let folder = root.path().join("default");
        fs::create_dir(&folder).unwrap();
        let old = r#"{"version":1,"settings":{"theme":"Dark"},"bookmarks":[],"history":[
            {"title":"New","url":"https://new.test/"},{"title":"Old","url":"https://old.test/"},
            {"title":"Bad","url":"file:///x"}],"tabs":[],"active":0}"#;
        fs::write(folder.join("state.json"), old).unwrap();
        for round in 0..3 {
            let (mut profile, mut data) = Profile::open(root.path(), &name).unwrap();
            data.history = profile.history().unwrap();
            let seen: Vec<_> = data.history.iter().map(|v| (&*v.title, v.time)).collect();
            assert_eq!(seen, [("New", 0), ("Old", 0)], "round {round}");
            if round == 0 {
                // Nothing was saved, so the old file is untouched.
                assert_eq!(fs::read_to_string(folder.join("state.json")).unwrap(), old);
                continue;
            }
            let mut writer = profile.writer(|| panic!("save failed")).unwrap();
            writer.save(data).unwrap();
            writer.finish().unwrap();
        }
        let state = fs::read_to_string(folder.join("state.json")).unwrap();
        assert!(!state.contains("new.test") && state.contains("\"history\":[]"));
    }

    #[test]
    fn stored_data_cannot_request_privileged_or_unsafe_navigation() {
        let mut data = ProfileData {
            bookmarks: [Bookmark {
                title: "x".into(),
                url: "file:///C:/test".into(),
                folder: String::new(),
            }]
            .into(),
            ..Default::default()
        };
        data.tabs.push(SavedTab {
            url: "https://example.test".into(),
            back: vec!["javascript:x".into(), "https://other.test".into()],
            ..Default::default()
        });
        data.tabs.push(SavedTab {
            url: "ferrum://secrets".into(),
            ..Default::default()
        });
        data.active = usize::MAX;
        data.settings.sidebar_width = u16::MAX;
        data.settings.memory = MemoryProfile::Aggressive;
        data.validate().unwrap();
        assert!(data.bookmarks.is_empty());
        assert_eq!(data.tabs[0].back, ["https://other.test/"]);
        assert!(data.tabs[1].url.is_empty());
        assert_eq!(data.active, 1);
        assert_eq!(data.settings.sidebar_width, 480);
        assert_eq!(data.settings.memory, MemoryProfile::Aggressive);
    }

    #[test]
    fn resting_is_on_unless_someone_turned_it_off() {
        let read = |word: &str| {
            let text = format!("{{\"memory\":\"{word}\"}}");
            serde_json::from_str::<Settings>(&text).unwrap().memory
        };
        assert_eq!(Settings::default().memory, MemoryProfile::Balanced);
        // Written by builds that had no such setting.
        assert_eq!(read("Disabled"), MemoryProfile::Balanced);
        assert_eq!(read("Off"), MemoryProfile::Disabled);
        for memory in [
            MemoryProfile::Disabled,
            MemoryProfile::Conservative,
            MemoryProfile::Balanced,
            MemoryProfile::Aggressive,
        ] {
            let text = serde_json::to_string(&memory).unwrap();
            assert_eq!(read(text.trim_matches('"')), memory);
        }
    }

    #[test]
    fn only_host_names_are_sites() {
        for site in ["example.test", "127.0.0.1", "::1"] {
            assert!(is_site(site), "{site}");
        }
        for site in ["", "Example.test", "a.test/path", "a.test:80", "u@a.test"] {
            assert!(!is_site(site), "{site}");
        }
        let mut data = ProfileData {
            awake: vec!["a.test".into(), "a.test/secret".into()],
            ..Default::default()
        };
        data.validate().unwrap();
        assert_eq!(data.awake, ["a.test"]);
    }
}
