//! Versions of Ferrum side by side in one folder:
//!
//! ```text
//! Ferrum.exe            the launcher, at a place that never changes
//! state.json            which version starts next
//! versions\<name>\      one version with all its files, never changed once it is complete
//! downloads\            parts of a package
//! ```
//!
//! Switching is the replacement of `state.json`, which Windows does in one step. Whatever
//! happens before it leaves the old version as it was.
use crate::crypto::unhex;
use crate::manifest::{Kind, Manifest, Standing, Version};
use crate::package::{self, Index};
use crate::process::{self, End};
use crate::{Problem, damaged};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub const PROGRAM: &str = "Ferrum.exe";
/// The launcher as it lies among the files of a version.
pub const LAUNCHER: &str = "Install-Ferrum.exe";
/// Raise this when the launcher has to change. Only then it is replaced.
pub const LAUNCHER_REVISION: u32 = 1;
const LIBRARY: &str = "ferrum.dll";
const VERSIONS: &str = "versions";
const DOWNLOADS: &str = "downloads";
const STATE: &str = "state.json";
const STAGING: &str = ".new-";
const MAX_STATE: u64 = 64 * 1024;
/// So often a new version may end without a word.
const TRIES: u32 = 2;
const MAX_FAILED: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub version: String,
    /// Name below `versions`.
    pub folder: String,
}

impl Entry {
    fn new(version: Version, index: &str) -> Self {
        let mark = index.get(..8).unwrap_or_default();
        Self {
            version: version.to_string(),
            folder: format!("{version}-{mark}"),
        }
    }

    /// Reads the name of a folder. Nothing else is ever started or removed.
    fn parse(folder: &str) -> Option<Self> {
        let (version, mark) = folder.split_once('-')?;
        Version::parse(version)?;
        unhex::<4>(mark)?;
        Some(Self {
            version: version.into(),
            folder: folder.into(),
        })
    }

    fn is_valid(&self) -> bool {
        Self::parse(&self.folder).as_ref() == Some(self)
    }

    fn number(&self) -> Version {
        Version::parse(&self.version).unwrap_or_default()
    }
}

/// A version that has not yet shown that it works here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trial {
    pub starts: u32,
    /// The process of the last start.
    pub process: u32,
    pub born: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub schema: u32,
    pub current: Entry,
    #[serde(default)]
    pub previous: Option<Entry>,
    #[serde(default)]
    pub trial: Option<Trial>,
    /// The highest build in any signed release that was seen here.
    #[serde(default)]
    pub highest: u64,
    /// Versions that did not start, oldest first.
    #[serde(default)]
    pub failed: Vec<String>,
    #[serde(default = "yes")]
    pub automatic: bool,
    /// When GitHub was last asked, in seconds since 1970.
    #[serde(default)]
    pub checked: u64,
    #[serde(default)]
    pub launcher: u32,
}

fn yes() -> bool {
    true
}

impl State {
    fn new(current: Entry) -> Self {
        Self {
            schema: 1,
            highest: current.number().build(),
            current,
            previous: None,
            trial: None,
            failed: Vec::new(),
            automatic: true,
            checked: 0,
            launcher: 0,
        }
    }

    pub fn standing(&self) -> Standing<'_> {
        Standing {
            current: self.current.number(),
            highest: self.highest,
            failed: &self.failed,
        }
    }

    /// The new version becomes the next one. A version that never proved itself is no
    /// reason to forget the last one that did.
    fn switch(&mut self, to: Entry) {
        let old = std::mem::replace(&mut self.current, to);
        if old == self.current {
            return;
        }
        if self.trial.is_none() {
            self.previous = Some(old);
        }
        self.trial = self.previous.is_some().then(Trial::default);
        self.highest = self.highest.max(self.current.number().build());
    }

    /// Returns false if there is nothing to go back to.
    fn go_back(&mut self) -> bool {
        self.trial = None;
        let Some(previous) = self.previous.take() else {
            return false;
        };
        let bad = std::mem::replace(&mut self.current, previous);
        self.failed.retain(|v| *v != bad.version);
        self.failed.push(bad.version);
        let extra = self.failed.len().saturating_sub(MAX_FAILED);
        self.failed.drain(..extra);
        true
    }
}

/// Replaces a file in one step. Whoever reads meanwhile sees the old or the new one.
fn replace(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = file.file_name().ok_or(ErrorKind::InvalidInput)?;
    let mut temporary = name.to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = file.with_file_name(temporary);
    let write = || {
        let mut out = File::create(&temporary)?;
        out.write_all(bytes)?;
        out.sync_all()?;
        drop(out);
        patiently(|| fs::rename(&temporary, file))
    };
    let done = write();
    if done.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    done
}

/// Security programs look at new files for a moment and hold them meanwhile.
fn patiently(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..20 {
        match action() {
            Err(e) if e.kind() == ErrorKind::PermissionDenied || e.raw_os_error() == Some(32) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
    action()
}

fn lock_file(root: &Path, name: &str) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(name))
}

/// Held by whoever downloads, unpacks or removes versions. Ends with the process.
pub struct Work(#[allow(dead_code, reason = "closing the file ends the lock")] File);

/// The folder with all versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root(PathBuf);

impl Root {
    /// The folder need not exist yet.
    pub fn at(path: PathBuf) -> Self {
        Self(path)
    }

    /// An existing installation.
    pub fn open(path: &Path) -> Option<Self> {
        let root = Self(path.to_owned());
        (path.join(VERSIONS).is_dir() && root.0.join(STATE).is_file()).then_some(root)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn launcher(&self) -> PathBuf {
        self.0.join(PROGRAM)
    }

    fn versions(&self) -> PathBuf {
        self.0.join(VERSIONS)
    }

    pub fn downloads(&self) -> PathBuf {
        self.0.join(DOWNLOADS)
    }

    fn folder(&self, entry: &Entry) -> PathBuf {
        self.versions().join(&entry.folder)
    }

    fn is_complete(&self, entry: &Entry) -> bool {
        let folder = self.folder(entry);
        folder.join(PROGRAM).is_file() && folder.join(LIBRARY).is_file()
    }

    fn read(&self) -> io::Result<State> {
        let mut bytes = Vec::new();
        File::open(self.0.join(STATE))?
            .take(MAX_STATE + 1)
            .read_to_end(&mut bytes)?;
        let state: State =
            serde_json::from_slice(&bytes).map_err(|_| damaged("Unreadable state"))?;
        let entries = [Some(&state.current), state.previous.as_ref()];
        let valid = state.schema == 1 && entries.into_iter().flatten().all(Entry::is_valid);
        valid
            .then_some(state)
            .ok_or_else(|| damaged("Unreadable state"))
    }

    /// The newest complete version, for a state that nobody can read any more.
    fn rescue(&self) -> io::Result<State> {
        let mut found: Vec<Entry> = self
            .entries()?
            .into_iter()
            .filter(|e| self.is_complete(e))
            .collect();
        found.sort_by_key(Entry::number);
        found
            .pop()
            .map(State::new)
            .ok_or(ErrorKind::NotFound.into())
    }

    pub fn state(&self) -> io::Result<State> {
        self.read().or_else(|_| self.rescue())
    }

    /// Changes the state while no other process does.
    pub fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> io::Result<T> {
        let lock = lock_file(&self.0, "state.lock")?;
        lock.lock()?;
        // What had to be guessed is always written, so it is guessed only once.
        let before = self.read().ok();
        let mut state = match &before {
            Some(state) => state.clone(),
            None => self.rescue()?,
        };
        let result = change(&mut state);
        if before.as_ref() != Some(&state) {
            self.write(&state)?;
        }
        Ok(result)
    }

    fn write(&self, state: &State) -> io::Result<()> {
        replace(&self.0.join(STATE), &serde_json::to_vec_pretty(state)?)
    }

    fn entries(&self) -> io::Result<Vec<Entry>> {
        let names = fs::read_dir(self.versions())?.flatten();
        Ok(names
            .filter_map(|e| Entry::parse(e.file_name().to_str()?))
            .collect())
    }

    /// Only one process at a time changes the versions.
    pub fn work(&self) -> Result<Work, Problem> {
        let file = lock_file(&self.0, "update.lock")?;
        match file.try_lock() {
            Ok(()) => Ok(Work(file)),
            Err(TryLockError::WouldBlock) => Err(Problem::Busy),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }

    /// A complete and undamaged engine with this list of files.
    pub fn engine(&self, index: &str, stop: &AtomicBool) -> Option<(PathBuf, Index)> {
        self.entries().ok()?.into_iter().find_map(|entry| {
            let folder = self.folder(&entry);
            let (list, hash) = package::stored_index(&folder, Kind::Engine).ok()?;
            (hash == index && package::verify(&folder, &list, stop).is_ok())
                .then_some((folder, list))
        })
    }

    /// A folder for a version that is not complete yet.
    pub fn stage(&self, _work: &Work) -> io::Result<Staging> {
        fs::create_dir_all(self.versions())?;
        for n in 0..100 {
            let name = format!("{STAGING}{}-{n}", std::process::id());
            let folder = self.versions().join(name);
            match fs::create_dir(&folder) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
                Ok(()) => return Ok(Staging { folder }),
            }
        }
        Err(ErrorKind::AlreadyExists.into())
    }

    /// Gives a complete folder its name. The files were compared with their list while they
    /// were written, and the lists belong to this release.
    pub fn complete(&self, staging: Staging, _work: &Work) -> io::Result<Entry> {
        let (index, hash) = package::stored_index(&staging.folder, Kind::App)?;
        let (engine, _) = package::stored_index(&staging.folder, Kind::Engine)?;
        let version = Version::parse(&index.version).ok_or_else(|| damaged("No version"))?;
        if [PROGRAM, LIBRARY, LAUNCHER]
            .iter()
            .any(|f| index.find(f).is_none() || engine.find(f).is_some())
        {
            return Err(damaged("A file is missing"));
        }
        let entry = Entry::new(version, &hash);
        let folder = self.folder(&entry);
        if folder.exists() {
            // Left from an attempt whose switch did not happen, or damaged since.
            self.remove(&folder)?;
        }
        patiently(|| fs::rename(&staging.folder, &folder))?;
        Ok(entry)
    }

    /// Makes a complete version the next one that starts.
    pub fn switch(&self, entry: Entry, _work: &Work) -> io::Result<()> {
        if !entry.is_valid() || !self.is_complete(&entry) {
            return Err(damaged("This version is not complete"));
        }
        if self.0.join(STATE).is_file() {
            return self.change(|state| state.switch(entry));
        }
        self.write(&State::new(entry))
    }

    /// Windows lets nobody write to a program that runs.
    fn is_used(folder: &Path) -> bool {
        [LIBRARY, PROGRAM].iter().any(|name| {
            let open = OpenOptions::new().write(true).open(folder.join(name));
            open.is_err_and(|e| e.kind() != ErrorKind::NotFound)
        })
    }

    pub fn is_running(&self) -> bool {
        let entries = self.entries().unwrap_or_default();
        entries.iter().any(|e| Self::is_used(&self.folder(e)))
    }

    fn remove(&self, folder: &Path) -> io::Result<()> {
        // The library exists only once, and every process of this version has it open.
        if Self::is_used(folder) {
            return Err(ErrorKind::ResourceBusy.into());
        }
        for name in [LIBRARY, PROGRAM] {
            match fs::remove_file(folder.join(name)) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        fs::remove_dir_all(folder)
    }

    /// Removes what nobody needs: versions before the previous one, unless they run, and
    /// what broken attempts left.
    pub fn tidy(&self, _work: &Work) -> io::Result<()> {
        let state = self.read()?;
        let kept = [Some(&state.current), state.previous.as_ref()];
        for entry in fs::read_dir(self.versions())?.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let old = Entry::parse(name).is_some_and(|e| !kept.contains(&Some(&e)));
            if old || name.starts_with(STAGING) {
                let _ = self.remove(&entry.path());
            }
        }
        // Another process may be about to replace the state with such a file.
        let lock = lock_file(&self.0, "state.lock")?;
        lock.lock()?;
        for entry in fs::read_dir(&self.0)?.flatten() {
            let name = entry.file_name();
            let name = name.to_str().unwrap_or_default();
            if name.starts_with(&format!("{PROGRAM}.old-")) || name.ends_with(".tmp") {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }

    /// Puts the launcher of a version in place if the present one is older. It may run.
    pub fn refresh_launcher(&self, entry: &Entry, _work: &Work) -> io::Result<()> {
        let present = self.launcher();
        let revision = self.state().map_or(0, |s| s.launcher);
        if present.is_file() && revision >= LAUNCHER_REVISION {
            return Ok(());
        }
        let new = self.0.join(format!("{PROGRAM}.new.tmp"));
        fs::copy(self.folder(entry).join(LAUNCHER), &new)?;
        OpenOptions::new().write(true).open(&new)?.sync_all()?;
        // Windows replaces a running program only if its file has a second name.
        for n in 0..100 {
            let old = self.0.join(format!("{PROGRAM}.old-{n}"));
            match fs::hard_link(&present, old) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                _ => break,
            }
        }
        patiently(|| fs::rename(&new, &present))?;
        self.change(|state| state.launcher = LAUNCHER_REVISION)
    }
}

/// Removed again unless it was completed.
pub struct Staging {
    folder: PathBuf,
}

impl Staging {
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Checks that the version inside is the announced one.
    pub fn fits(&self, manifest: &Manifest) -> io::Result<()> {
        let (index, _) = package::stored_index(&self.folder, Kind::App)?;
        (index.version == manifest.version)
            .then_some(())
            .ok_or_else(|| damaged("This is another version"))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// The version that this process belongs to.
#[derive(Clone, Debug)]
pub struct Installed {
    pub root: Root,
    pub entry: Entry,
}

impl Installed {
    /// Only a program inside of `versions` with its own list of files is installed. Any other
    /// copy, such as a folder that somebody unpacked, never changes itself.
    pub fn from_program(program: &Path) -> Option<Self> {
        let folder = program.parent()?;
        let entry = Entry::parse(folder.file_name()?.to_str()?)?;
        let versions = folder.parent()?;
        if !versions.file_name()?.eq_ignore_ascii_case(VERSIONS) {
            return None;
        }
        let root = Root::open(versions.parent()?)?;
        let (index, _) = package::stored_index(folder, Kind::App).ok()?;
        (index.version == entry.version).then_some(Self { root, entry })
    }

    pub fn engine_version(&self) -> Option<String> {
        let folder = self.root.folder(&self.entry);
        Some(package::stored_index(&folder, Kind::Engine).ok()?.0.version)
    }

    fn folder(&self) -> PathBuf {
        self.root.folder(&self.entry)
    }

    /// The start went well. Returns whether this is news.
    pub fn proved(&self) -> io::Result<bool> {
        let news = match self.root.state() {
            Ok(state) if state.trial.is_none() => Ok(false),
            _ => self
                .root
                .change(|state| state.current == self.entry && state.trial.take().is_some()),
        };
        process::tell_started();
        news
    }

    /// The browser ends at once for a reason that has nothing to do with its version.
    pub fn excuse(&self) {
        let _ = self.root.change(|state| {
            if state.current == self.entry
                && let Some(trial) = &mut state.trial
            {
                trial.starts = trial.starts.saturating_sub(1);
                trial.process = 0;
            }
        });
        process::tell_started();
    }

    pub fn on_trial(&self) -> bool {
        self.root
            .state()
            .is_ok_and(|s| s.current == self.entry && s.trial.is_some())
    }

    /// Files that nobody needs any more, and a newer launcher.
    pub fn settle(&self) -> Result<(), Problem> {
        let work = self.root.work()?;
        if self.root.state()?.current == self.entry && self.folder().is_dir() {
            self.root.refresh_launcher(&self.entry, &work)?;
        }
        self.root.tidy(&work)?;
        Ok(())
    }
}

/// Starts programs for the launcher. Tests have their own.
pub trait Starter {
    /// Number and time of birth of the new process.
    fn start(&mut self, program: &Path) -> io::Result<(u32, u64)>;
    /// Waits for the last process.
    fn wait(&mut self) -> End;
}

/// Starts the current version. Watches only the first starts of a new one, and goes back to
/// the last one if it ends twice without a word.
pub fn launch(root: &Root, starter: &mut impl Starter) -> io::Result<()> {
    // Each round counts a start or removes a version, so this ends.
    for _ in 0..10 {
        let (entry, trial) = root.change(|state| {
            if !root.is_complete(&state.current) {
                // Somebody deleted it, or a security program did.
                let old = state.previous.clone().filter(|e| root.is_complete(e));
                if old.is_some() {
                    state.go_back();
                } else if let Ok(saved) = root.rescue() {
                    state.current = saved.current;
                    state.previous = None;
                    state.trial = None;
                }
            }
            if let Some(trial) = &state.trial {
                if process::is_alive((trial.process, trial.born)) {
                    // Another window of a start that is not decided yet.
                    return (state.current.clone(), false);
                }
                if trial.starts >= TRIES {
                    state.go_back();
                }
            }
            if let Some(trial) = &mut state.trial {
                trial.starts += 1;
                trial.process = 0;
            }
            (state.current.clone(), state.trial.is_some())
        })?;
        if !root.is_complete(&entry) {
            return Err(ErrorKind::NotFound.into());
        }
        let started = starter.start(&root.folder(&entry).join(PROGRAM));
        if !trial {
            return started.map(|_| ());
        }
        let Ok((process, born)) = started else {
            continue;
        };
        root.change(|state| {
            if state.current == entry
                && let Some(trial) = &mut state.trial
            {
                (trial.process, trial.born) = (process, born);
            }
        })?;
        if starter.wait() != End::Gone || !root.state()?.current.eq(&entry) {
            return Ok(());
        }
        if root.state()?.trial.is_none() {
            return Ok(());
        }
    }
    Err(ErrorKind::NotFound.into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::crypto::{hex, sha256};
    use std::collections::VecDeque;

    pub static GO: AtomicBool = AtomicBool::new(false);

    /// Writes the files of a version as a package would leave them.
    pub fn fill(folder: &Path, version: &str, engine: &str) {
        fs::create_dir_all(folder.join("locales")).unwrap();
        for name in [PROGRAM, LIBRARY, LAUNCHER] {
            fs::write(folder.join(name), format!("{name} {version}")).unwrap();
        }
        fs::write(folder.join("libcef.dll"), format!("engine {engine}")).unwrap();
        fs::write(folder.join("locales/en-US.pak"), b"words").unwrap();
        let app = [PROGRAM, LIBRARY, LAUNCHER].map(String::from).to_vec();
        let rest = ["libcef.dll", "locales/en-US.pak"]
            .map(String::from)
            .to_vec();
        for (kind, version, files) in [(Kind::App, version, app), (Kind::Engine, engine, rest)] {
            let index = Index::of(folder, kind, version, files).unwrap();
            fs::write(
                folder.join(package::index_name(kind)),
                index.bytes().unwrap(),
            )
            .unwrap();
        }
    }

    pub fn add(root: &Root, version: &str) -> Entry {
        let work = root.work().unwrap();
        let staging = root.stage(&work).unwrap();
        fill(staging.folder(), version, "158.0.1");
        let entry = root.complete(staging, &work).unwrap();
        root.switch(entry.clone(), &work).unwrap();
        entry
    }

    pub fn fresh(folder: &tempfile::TempDir) -> Root {
        Root::at(folder.path().join("Programs")).prepared()
    }

    impl Root {
        fn prepared(self) -> Self {
            fs::create_dir_all(&self.0).unwrap();
            self
        }

        fn installed(&self, entry: &Entry) -> Installed {
            Installed::from_program(&self.folder(entry).join(PROGRAM)).unwrap()
        }
    }

    /// Pretends to start programs and ends them as the test wants.
    #[derive(Default)]
    struct Actor {
        ends: VecDeque<End>,
        started: Vec<String>,
        /// Called while the process runs.
        during: Option<Box<dyn Fn()>>,
        broken: bool,
        alive: bool,
    }

    impl Starter for Actor {
        fn start(&mut self, program: &Path) -> io::Result<(u32, u64)> {
            let folder = program.parent().unwrap().file_name().unwrap();
            let version = folder.to_str().unwrap().split_once('-').unwrap().0;
            self.started.push(version.into());
            if self.broken {
                return Err(ErrorKind::PermissionDenied.into());
            }
            if let Some(during) = &self.during {
                during();
            }
            // Zero never belongs to a process that can be opened.
            Ok(if self.alive { own() } else { (0, 1) })
        }

        fn wait(&mut self) -> End {
            self.ends.pop_front().unwrap_or(End::Gone)
        }
    }

    fn own() -> (u32, u64) {
        // A child of the test would need a program. This process is one that lives.
        let id = std::process::id();
        // SAFETY: The pseudo handle of this process needs no closing.
        let handle = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() };
        (id, process::born(handle))
    }

    #[test]
    fn switching_keeps_the_last_version_that_worked() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        let one = add(&root, "0.1.0");
        let state = root.state().unwrap();
        assert_eq!((&state.current, &state.previous), (&one, &None));
        assert_eq!(
            state.trial, None,
            "a first version has nothing to go back to"
        );
        let two = add(&root, "0.2.0");
        let state = root.state().unwrap();
        assert_eq!(
            (&state.current, &state.previous),
            (&two, &Some(one.clone()))
        );
        assert!(state.trial.is_some());
        assert_eq!(state.highest, 2000);
        // The second one never ran, so the first one stays the one to go back to.
        let three = add(&root, "0.3.0");
        let state = root.state().unwrap();
        assert_eq!((&state.current, &state.previous), (&three, &Some(one)));
        assert!(root.installed(&three).proved().unwrap());
        assert!(!root.installed(&three).proved().unwrap());
        assert!(!root.installed(&two).proved().unwrap());
        add(&root, "0.4.0");
        assert_eq!(root.state().unwrap().previous, Some(three));
    }

    #[test]
    fn a_healthy_version_starts_and_is_watched_only_once() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        add(&root, "0.1.0");
        let two = add(&root, "0.2.0");
        let installed = root.installed(&two);
        let mut actor = Actor {
            ends: [End::Told].into(),
            during: Some(Box::new(move || {
                installed.proved().unwrap();
            })),
            ..Actor::default()
        };
        launch(&root, &mut actor).unwrap();
        assert_eq!(actor.started, ["0.2.0"]);
        assert_eq!(root.state().unwrap().trial, None);
        launch(&root, &mut actor).unwrap();
        assert_eq!(actor.started, ["0.2.0", "0.2.0"]);
        assert!(actor.ends.is_empty());
    }

    #[test]
    fn a_version_that_ends_twice_is_left_and_not_tried_again() {
        for broken in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let root = fresh(&folder);
            let one = add(&root, "0.1.0");
            add(&root, "0.2.0");
            let mut actor = Actor {
                broken,
                ..Actor::default()
            };
            // The old version does not start in the second round either, which is another matter.
            assert_eq!(launch(&root, &mut actor).is_err(), broken);
            assert_eq!(actor.started, ["0.2.0", "0.2.0", "0.1.0"]);
            let state = root.state().unwrap();
            assert_eq!((&state.current, &state.previous), (&one, &None));
            assert_eq!(state.failed, ["0.2.0"]);
            assert_eq!(state.highest, 2000);
            let manifest = crate::manifest::tests::sample("0.2.0");
            let verdict = manifest.judge(&state.standing(), manifest.released);
            assert_eq!(verdict, Err(Problem::FailedBefore("0.2.0".into())));
            // The next one gets its chance, with the good one behind it.
            add(&root, "0.3.0");
            assert_eq!(root.state().unwrap().previous, Some(one));
        }
    }

    /// Two starts that each end, with the user starting Ferrum again in between.
    #[test]
    fn failures_count_over_several_launches() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        add(&root, "0.1.0");
        add(&root, "0.2.0");
        // It hangs, and the user ends it after the launcher is gone.
        for expected in [&["0.2.0"][..], &["0.2.0"], &["0.1.0"]] {
            let mut actor = Actor {
                ends: [End::Silent].into(),
                ..Actor::default()
            };
            launch(&root, &mut actor).unwrap();
            assert_eq!(actor.started, expected);
        }
    }

    #[test]
    fn a_second_window_during_the_first_start_is_no_failure() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        add(&root, "0.1.0");
        add(&root, "0.2.0");
        let mut actor = Actor {
            ends: [End::Silent].into(),
            alive: true,
            ..Actor::default()
        };
        for _ in 0..5 {
            launch(&root, &mut actor).unwrap();
        }
        assert_eq!(actor.started, ["0.2.0"; 5]);
        assert_eq!(root.state().unwrap().trial.unwrap().starts, 1);
    }

    #[test]
    fn a_profile_that_is_in_use_says_nothing_about_the_version() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        add(&root, "0.1.0");
        let two = add(&root, "0.2.0");
        for _ in 0..5 {
            let installed = root.installed(&two);
            let mut actor = Actor {
                ends: [End::Told].into(),
                during: Some(Box::new(move || installed.excuse())),
                ..Actor::default()
            };
            launch(&root, &mut actor).unwrap();
            assert_eq!(actor.started, ["0.2.0"]);
        }
        assert!(root.installed(&two).on_trial());
    }

    #[test]
    fn a_missing_version_or_state_does_not_stop_the_start() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        let one = add(&root, "0.1.0");
        let two = add(&root, "0.2.0");
        root.installed(&two).proved().unwrap();
        fs::remove_file(root.folder(&two).join(LIBRARY)).unwrap();
        let mut actor = Actor::default();
        launch(&root, &mut actor).unwrap();
        assert_eq!(actor.started, ["0.1.0"]);
        for state in [
            "",
            "{}",
            "{\"schema\":1,\"current\":{\"version\":\"0.1.0\",\"folder\":\"..\"}}",
        ] {
            fs::write(root.0.join(STATE), state).unwrap();
            let mut actor = Actor::default();
            launch(&root, &mut actor).unwrap();
            assert_eq!(actor.started, ["0.1.0"]);
            assert_eq!(root.read().unwrap().current, one);
        }
        fs::remove_dir_all(root.folder(&one)).unwrap();
        assert!(launch(&root, &mut Actor::default()).is_err());
    }

    #[test]
    fn tidying_keeps_two_versions_and_never_touches_one_in_use() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        let all: Vec<Entry> = ["0.1.0", "0.2.0", "0.3.0", "0.4.0"]
            .iter()
            .map(|v| {
                let entry = add(&root, v);
                root.installed(&entry).proved().unwrap();
                entry
            })
            .collect();
        fs::create_dir_all(root.versions().join(".new-1-0/locales")).unwrap();
        fs::create_dir_all(root.versions().join("something of the user")).unwrap();
        // As Windows treats a program that runs: nobody else may write.
        use std::os::windows::fs::OpenOptionsExt;
        let running = OpenOptions::new()
            .read(true)
            .share_mode(5)
            .open(root.folder(&all[0]).join(LIBRARY))
            .unwrap();
        root.installed(&all[3]).settle().unwrap();
        let left = |n: usize| root.folder(&all[n]).is_dir();
        assert_eq!(
            [left(0), left(1), left(2), left(3)],
            [true, false, true, true]
        );
        assert!(root.is_complete(&all[0]));
        assert!(root.is_running());
        assert!(!root.versions().join(".new-1-0").exists());
        assert!(root.versions().join("something of the user").exists());
        assert!(root.launcher().is_file());
        drop(running);
        root.installed(&all[3]).settle().unwrap();
        assert!(!left(0) && !root.is_running());
    }

    #[test]
    fn a_broken_attempt_leaves_the_old_version_alone() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        let one = add(&root, "0.1.0");
        let before = fs::read(root.0.join(STATE)).unwrap();
        let work = root.work().unwrap();
        assert!(matches!(root.work(), Err(Problem::Busy)));
        for missing in [LIBRARY, "app.index", "engine.index"] {
            let staging = root.stage(&work).unwrap();
            fill(staging.folder(), "0.2.0", "158.0.1");
            fs::remove_file(staging.folder().join(missing)).unwrap();
            let complete = root.complete(staging, &work);
            let switched = complete.and_then(|entry| root.switch(entry, &work));
            assert!(switched.is_err(), "{missing}");
        }
        assert!(
            root.switch(Entry::new(Version(0, 9, 0), "abcdef01"), &work)
                .is_err()
        );
        assert_eq!(fs::read(root.0.join(STATE)).unwrap(), before);
        assert!(root.is_complete(&one));
        let names = fs::read_dir(root.versions()).unwrap().flatten();
        assert!(
            !names
                .map(|e| e.file_name())
                .any(|n| { n.to_string_lossy().starts_with(STAGING) })
        );
    }

    #[test]
    fn the_engine_is_found_only_while_it_is_whole() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        let one = add(&root, "0.1.0");
        let list = fs::read(root.folder(&one).join("engine.index")).unwrap();
        let hash = hex(&sha256(&list).unwrap());
        let (from, index) = root.engine(&hash, &GO).unwrap();
        assert!(root.engine(&"0".repeat(64), &GO).is_none());
        let work = root.work().unwrap();
        let staging = root.stage(&work).unwrap();
        package::transfer(&from, staging.folder(), &index, true, &GO).unwrap();
        package::verify(staging.folder(), &index, &GO).unwrap();
        // One file with two names, so the copy takes no space.
        let link = staging.folder().join("libcef.dll");
        fs::write(&link, b"changed").unwrap();
        assert_eq!(fs::read(from.join("libcef.dll")).unwrap(), b"changed");
        assert!(root.engine(&hash, &GO).is_none());
    }

    #[test]
    fn only_a_program_in_its_place_counts_as_installed() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        let one = add(&root, "0.1.0");
        let installed = root.installed(&one);
        assert_eq!(installed.engine_version().as_deref(), Some("158.0.1"));
        let loose = folder.path().join("dist/Ferrum-0.1.0");
        fill(&loose, "0.1.0", "158.0.1");
        assert!(Installed::from_program(&loose.join(PROGRAM)).is_none());
        assert!(Installed::from_program(&root.launcher()).is_none());
        let renamed = root.versions().join("0.1.1-abcdef01");
        fill(&renamed, "0.1.0", "158.0.1");
        assert!(Installed::from_program(&renamed.join(PROGRAM)).is_none());
    }

    #[test]
    fn a_newer_launcher_replaces_an_older_one_once() {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        let one = add(&root, "0.1.0");
        fs::write(root.launcher(), b"old").unwrap();
        root.installed(&one).settle().unwrap();
        let text = fs::read_to_string(root.launcher()).unwrap();
        assert_eq!(text, format!("{LAUNCHER} 0.1.0"));
        assert_eq!(root.state().unwrap().launcher, LAUNCHER_REVISION);
        let two = add(&root, "0.2.0");
        root.installed(&two).proved().unwrap();
        root.installed(&two).settle().unwrap();
        assert_eq!(fs::read_to_string(root.launcher()).unwrap(), text);
        let names = fs::read_dir(&root.0).unwrap().flatten();
        let left = names.filter(|e| e.file_name().to_string_lossy().contains(".old-"));
        assert_eq!(left.count(), 0);
    }
}
