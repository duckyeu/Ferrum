use crate::{Issue, Selection};
use ferrum_core::navigation::clean_title;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Browser {
    Arc,
    Brave,
    Chrome,
    Edge,
    Firefox,
    Opera,
    OperaGx,
    Vivaldi,
    Chromium,
    Zen,
}

impl Browser {
    pub fn label(self) -> &'static str {
        match self {
            Self::Arc => "Arc",
            Self::Brave => "Brave",
            Self::Chrome => "Google Chrome",
            Self::Edge => "Microsoft Edge",
            Self::Firefox => "Firefox",
            Self::Opera => "Opera",
            Self::OperaGx => "Opera GX",
            Self::Vivaldi => "Vivaldi",
            Self::Chromium => "Chromium",
            Self::Zen => "Zen",
        }
    }

    pub(crate) fn is_gecko(self) -> bool {
        matches!(self, Self::Firefox | Self::Zen)
    }
}

/// Host-only handle. No public path constructor, serialization or Debug output.
pub struct Source {
    pub(crate) browser: Browser,
    folder: PathBuf,
    label: String,
    available: Selection,
}

impl Source {
    pub fn browser(&self) -> Browser {
        self.browser
    }
    pub fn name(&self) -> &str {
        &self.label
    }
    pub fn available(&self) -> Selection {
        self.available
    }

    pub(super) fn file(&self, name: &'static str, max: u64) -> Result<(File, usize), Issue> {
        let allowed = match (self.browser.is_gecko(), name) {
            (true, "places.sqlite") => self.available.history || self.available.bookmarks,
            (false, "Bookmarks") => self.available.bookmarks,
            (false, "History") => self.available.history,
            _ => false,
        };
        if !allowed {
            return Err(Issue::Unavailable);
        }
        let path = self.folder.join(name);
        checked(&path)?;
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
            };
            // Exclude active writers and renames for the duration of the snapshot.
            options
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let file = options.open(&path).map_err(classify)?;
        let info = file.metadata().map_err(classify)?;
        if !info.is_file() || link(&info) {
            return Err(Issue::UnsafePath);
        }
        if info.len() > max {
            return Err(Issue::TooLarge);
        }
        if name != "Bookmarks" {
            // SQLite may have newer pages or an incomplete transaction in a
            // sidecar. Never replay, edit or attempt to repair the source.
            for suffix in ["-wal", "-journal"] {
                let sidecar = self.folder.join(format!("{name}{suffix}"));
                match sidecar.symlink_metadata() {
                    Ok(info) if link(&info) || !info.is_file() => return Err(Issue::UnsafePath),
                    Ok(info) if info.len() != 0 => return Err(Issue::InUse),
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(classify(e)),
                    _ => {}
                }
            }
        }
        Ok((file, info.len() as usize))
    }
}

fn classify(error: io::Error) -> Issue {
    match error.raw_os_error() {
        #[cfg(windows)]
        Some(32 | 33) => Issue::InUse,
        _ => Issue::Unavailable,
    }
}

fn link(info: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        info.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    {
        info.is_symlink()
    }
}

/// Reject aliases even in parent components before looking below them.
fn checked(path: &Path) -> Result<Metadata, Issue> {
    if !path.is_absolute() {
        return Err(Issue::UnsafePath);
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return Err(Issue::UnsafePath);
        }
    }
    let mut prefix = PathBuf::new();
    let mut last = None;
    for part in path.components() {
        prefix.push(part.as_os_str());
        match part {
            Component::Normal(name) if !name.as_encoded_bytes().contains(&b':') => {
                let info = prefix.symlink_metadata().map_err(classify)?;
                if link(&info) {
                    return Err(Issue::UnsafePath);
                }
                last = Some(info);
            }
            Component::Prefix(_) | Component::RootDir => {}
            _ => return Err(Issue::UnsafePath),
        }
    }
    last.ok_or(Issue::UnsafePath)
}

/// Inspect conventional application directories only. No registry changes,
/// browser process access, arbitrary profiles.ini paths or history reads.
pub fn detect() -> Vec<Source> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    discover(local.as_deref(), roaming.as_deref())
}

pub(super) fn discover(local: Option<&Path>, roaming: Option<&Path>) -> Vec<Source> {
    use Browser::*;
    let mut found = Vec::new();
    for (base, relative, browser) in [
        (
            local,
            "Packages/TheBrowserCompany.Arc_ttt1ap7aakyb4/LocalCache/Local/Arc/User Data",
            Arc,
        ),
        (local, "Google/Chrome/User Data", Chrome),
        (local, "Microsoft/Edge/User Data", Edge),
        (local, "BraveSoftware/Brave-Browser/User Data", Brave),
        (local, "Vivaldi/User Data", Vivaldi),
        (local, "Chromium/User Data", Chromium),
        (roaming, "Mozilla/Firefox/Profiles", Firefox),
        (roaming, "zen/Profiles", Zen),
        (roaming, "Opera Software/Opera Stable", Opera),
        (roaming, "Opera Software/Opera GX Stable", OperaGx),
    ] {
        let Some(base) = base else { continue };
        let root = base.join(relative);
        if !checked(&root).is_ok_and(|info| info.is_dir()) {
            continue;
        }
        if matches!(browser, Opera | OperaGx) {
            add(&mut found, browser, root.clone(), "Main");
        }
        let Ok(dirs) = fs::read_dir(root) else {
            continue;
        };
        for entry in dirs.take(512).flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !browser.is_gecko()
                && name != "Default"
                && !name
                    .strip_prefix("Profile ")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
            {
                continue;
            }
            add(&mut found, browser, entry.path(), name);
        }
    }
    found.sort_by(|a, b| (a.browser, &a.label).cmp(&(b.browser, &b.label)));
    found
}

fn add(found: &mut Vec<Source>, browser: Browser, folder: PathBuf, name: &str) {
    if clean_title(name) != name || name.is_empty() {
        return;
    }
    let has = |name| checked(&folder.join(name)).is_ok_and(|m| m.is_file());
    let available = if browser.is_gecko() {
        let places = has("places.sqlite");
        Selection {
            bookmarks: places,
            history: places,
        }
    } else {
        Selection {
            bookmarks: has("Bookmarks"),
            history: has("History"),
        }
    };
    if available != Selection::default() {
        found.push(Source {
            browser,
            folder,
            label: name.to_owned(),
            available,
        });
    }
}
