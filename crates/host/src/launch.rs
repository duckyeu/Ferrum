//! Parse only Ferrum-owned switches, after CEF has dispatched subprocesses.
use ferrum_core::{
    navigation::{WebUrl, internal_page},
    profile::{Profile, ProfileData, ProfileName},
    tabs::Tabs,
};
use std::io;
use std::path::PathBuf;
use tempfile::TempDir;

pub struct Launch {
    pub profile: Option<Profile>,
    pub ephemeral: Option<TempDir>,
    pub root: PathBuf,
    pub cache: PathBuf,
    pub tabs: Tabs,
    pub probe: bool,
}

impl Launch {
    pub fn from_process() -> io::Result<Self> {
        let mut args = std::env::args_os().skip(1);
        let mut private = false;
        let mut probe = false;
        let mut name = None;
        let mut address = None;
        while let Some(arg) = args.next() {
            let text = arg.to_str().ok_or(io::ErrorKind::InvalidInput)?;
            match text {
                "--private" if !private => private = true,
                "--engine-probe" if !probe => probe = true,
                "--profile" if name.is_none() => {
                    let value = args.next().ok_or(io::ErrorKind::InvalidInput)?;
                    name = Some(
                        value
                            .to_str()
                            .and_then(ProfileName::parse)
                            .ok_or(io::ErrorKind::InvalidInput)?,
                    );
                }
                _ if address.is_none()
                    && (WebUrl::parse(text).is_some() || internal_page(text).is_some()) =>
                {
                    address = Some(text.to_owned());
                }
                _ => return Err(io::ErrorKind::InvalidInput.into()),
            }
        }
        if (probe && (address.is_some() || private)) || ((probe || private) && name.is_some()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let name = name.unwrap_or_default();
        let mut profile = None;
        let mut ephemeral = None;
        let mut data = ProfileData::default();
        let (root, cache) = if private || probe {
            let dir = tempfile::Builder::new()
                .prefix(if probe {
                    "ferrum-probe-"
                } else {
                    "ferrum-private-"
                })
                .tempdir()?;
            let path = dir.path().to_owned();
            ephemeral = Some(dir);
            // Empty cache path asks CEF for an off-the-record context. Its
            // separate installation root is also unique and removed on exit.
            (path, PathBuf::new())
        } else {
            let base =
                PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
                    .join("Ferrum")
                    .join("Profiles");
            let (store, record) = Profile::open(&base, &name)?;
            let root = store.directory.join("Chromium");
            data = record;
            profile = Some(store);
            let cache = root.join("Default");
            (root, cache)
        };
        if root.to_str().is_none() || cache.to_str().is_none() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut tabs = Tabs::new(name.as_str().to_string(), private, data);
        if let Some(address) = address {
            use ferrum_contract::{Command, Page};
            if tabs
                .snapshot()
                .selected()
                .is_some_and(|t| t.page != Page::NewTab)
            {
                tabs.dispatch(Command::NewTab);
            }
            tabs.dispatch(Command::Submit(address));
        }
        Ok(Self {
            profile,
            ephemeral,
            root,
            cache,
            tabs,
            probe,
        })
    }
}
