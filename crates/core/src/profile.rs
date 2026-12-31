//! Versioned profile records and a coalescing, single-writer atomic store.
//! This store never accepts credentials, cookies, POST data, or HTML.
use crate::navigation::{WebUrl, clean_title, internal_page};
use ferrum_contract::{Accent, Link, MemoryProfile, Settings};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use tempfile::NamedTempFile;

const VERSION: u32 = 1;
const MAX_DOCUMENT_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_TABS: usize = 512;
pub const MAX_BOOKMARKS: usize = 1_000;
pub const MAX_HISTORY: usize = 500;
pub const MAX_TRAIL: usize = 24;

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
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ProfileData {
    version: u32,
    pub settings: Settings,
    pub bookmarks: Vec<Link>,
    pub history: Vec<Link>,
    pub tabs: Vec<SavedTab>,
    pub active: usize,
}

impl Default for ProfileData {
    fn default() -> Self {
        Self {
            version: VERSION,
            settings: Settings::default(),
            bookmarks: vec![],
            history: vec![],
            tabs: vec![],
            active: 0,
        }
    }
}

pub fn validated_settings(mut settings: Settings) -> Settings {
    settings.sidebar_width = settings.sidebar_width.clamp(160, 480);
    if let Accent::Custom(value) = &mut settings.accent {
        *value &= 0xff_ffff;
    }
    // The pinned CEF API cannot yet prove safety for every automatic discard.
    settings.memory = MemoryProfile::Disabled;
    settings
}

fn sanitize_links(links: &mut Vec<Link>, max: usize) {
    links.truncate(max);
    links.retain_mut(|link| {
        let Some(url) = WebUrl::parse(&link.url) else {
            return false;
        };
        link.url = url.into_string();
        link.title = clean_title(&link.title);
        true
    });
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
        sanitize_links(&mut self.bookmarks, MAX_BOOKMARKS);
        sanitize_links(&mut self.history, MAX_HISTORY);
        self.tabs.truncate(MAX_TABS);
        if !self.settings.restore_session {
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
    data.validate()?;
    Ok(data)
}

fn write_record(file: &Path, data: &ProfileData) -> io::Result<()> {
    let bytes = serde_json::to_vec(data)?;
    if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Profile exceeds the size limit",
        ));
    }
    let mut temp = NamedTempFile::new_in(file.parent().ok_or(ErrorKind::InvalidInput)?)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    // Same-directory replacement keeps an interrupted write from truncating the last record.
    temp.persist(file).map_err(|e| e.error)?;
    Ok(())
}

pub struct Profile {
    pub directory: PathBuf,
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
            .open(directory.join("profile.lock"))?;
        lock.try_lock().map_err(io::Error::from)?;
        let data = read_record(&directory.join("state.json"))?;
        Ok((
            Self {
                directory,
                _lock: lock,
            },
            data,
        ))
    }

    /// Keep the lock in the worker until the last accepted snapshot has been written.
    pub fn writer(self, report_failure: impl Fn() + Send + 'static) -> io::Result<Writer> {
        let pending = Arc::new(Mutex::new(None));
        let next = Arc::clone(&pending);
        let (wake, rx) = mpsc::sync_channel::<()>(1);
        let worker = thread::Builder::new()
            .name("profile-writer".into())
            .spawn(move || {
                let path = self.directory.join("state.json");
                let mut last_result = Ok(());
                while rx.recv().is_ok() {
                    let snapshot = next.lock().unwrap_or_else(|e| e.into_inner()).take();
                    if let Some(data) = snapshot {
                        last_result = write_record(&path, &data);
                        if last_result.is_err() {
                            report_failure();
                        }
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

/// A single pending value bounds memory during rapid interaction. Saving never
/// waits for filesystem I/O. Shutdown drains the newest accepted revision.
pub struct Writer {
    pending: Arc<Mutex<Option<ProfileData>>>,
    wake: Option<mpsc::SyncSender<()>>,
    worker: Option<JoinHandle<io::Result<()>>>,
}

impl Writer {
    pub fn save(&self, data: ProfileData) -> io::Result<()> {
        let wake = self.wake.as_ref().ok_or(ErrorKind::BrokenPipe)?;
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(data);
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
        let (_profile, blank) = Profile::open(root.path(), &other).unwrap();
        assert!(blank.history.is_empty());
        for i in 0..50 {
            record.history.push(Link {
                title: format!("item {i}"),
                url: format!("https://example.test/{i}"),
            });
            writer.save(record.clone()).unwrap();
        }
        record.settings.theme = Theme::Dark;
        writer.save(record).unwrap();
        writer.finish().unwrap();
        let (_, saved) = Profile::open(root.path(), &name).unwrap();
        assert_eq!(saved.history.len(), 50);
        assert_eq!(saved.settings.theme, Theme::Dark);
        assert_eq!(saved.history[49].title, "item 49");
    }

    #[test]
    fn corrupted_or_future_records_are_never_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let name = ProfileName::default();
        let (profile, mut record) = Profile::open(root.path(), &name).unwrap();
        let path = profile.directory.join("state.json");
        drop(profile);
        record.version += 1;
        write_record(&path, &record).unwrap();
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

    #[test]
    fn stored_data_cannot_request_privileged_or_unsafe_navigation() {
        let mut data = ProfileData::default();
        data.bookmarks.push(Link {
            title: "x".into(),
            url: "file:///C:/test".into(),
        });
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
        assert_eq!(data.settings.memory, MemoryProfile::Disabled);
    }
}
