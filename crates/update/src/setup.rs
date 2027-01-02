//! The first installation and the removal, for one user and without an administrator.
//!
//! Every place outside of the program folder is a parameter, so tests have their own.
use crate::install::{Entry, LAUNCHER, PROGRAM, Root, Work};
use crate::manifest::{Kind, Version};
use crate::package::{self, index_name};
use crate::{PRODUCT, Problem, shell, wide};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::AtomicBool;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::*;

/// The list of installed apps of Windows.
const APPS: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Ferrum";

/// Every browser holds this file of its profile while it runs.
pub const PROFILE_LOCK: &str = "profile.lock";

#[derive(Clone, Debug)]
pub struct Places {
    /// For the program.
    pub root: PathBuf,
    /// With the profiles of the user.
    pub data: PathBuf,
    /// Programs in the Start menu.
    pub menu: PathBuf,
    registry: Registry,
}

#[derive(Clone, Debug)]
enum Registry {
    User,
    /// A file that only looks like a registry. Tests must not touch the real one.
    #[cfg(debug_assertions)]
    File(PathBuf),
}

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: The key is ours and closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

fn check(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

impl Registry {
    /// The top of the tree and the handle that keeps it open.
    fn open(&self) -> io::Result<(HKEY, Option<RegKey>)> {
        match self {
            Self::User => Ok((HKEY_CURRENT_USER, None)),
            #[cfg(debug_assertions)]
            Self::File(file) => {
                let mut key = null_mut();
                // SAFETY: The name is alive and the output is a live local.
                check(unsafe {
                    RegLoadAppKeyW(wide(file).as_ptr(), &mut key, KEY_ALL_ACCESS, 0, 0)
                })?;
                Ok((key, Some(RegKey(key))))
            }
        }
    }

    fn read(&self, name: &str) -> Option<String> {
        let (top, _open) = self.open().ok()?;
        let mut text = vec![0u16; 2048];
        let mut size = (text.len() * 2) as u32;
        // SAFETY: Names are alive, and the buffer is passed with its size in bytes.
        check(unsafe {
            RegGetValueW(
                top,
                wide(APPS).as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                text.as_mut_ptr().cast(),
                &mut size,
            )
        })
        .ok()?;
        text.truncate((size as usize / 2).saturating_sub(1));
        String::from_utf16(&text).ok()
    }

    fn write(&self, values: &[(&str, Value)]) -> io::Result<()> {
        let (top, _open) = self.open()?;
        let mut key = null_mut();
        // SAFETY: Names are alive and the output is a live local.
        check(unsafe {
            RegCreateKeyExW(
                top,
                wide(APPS).as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            )
        })?;
        let key = RegKey(key);
        for (name, value) in values {
            let (kind, bytes) = match value {
                Value::Text(text) => {
                    let units = wide(text);
                    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                    (REG_SZ, bytes)
                }
                Value::Number(n) => (REG_DWORD, n.to_le_bytes().to_vec()),
            };
            // SAFETY: Name and data are alive, and the length is that of the data.
            check(unsafe {
                RegSetValueExW(
                    key.0,
                    wide(name).as_ptr(),
                    0,
                    kind,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                )
            })?;
        }
        Ok(())
    }

    fn remove(&self) -> io::Result<()> {
        let (top, _open) = self.open()?;
        // SAFETY: A fixed name below the key of this program.
        match unsafe { RegDeleteTreeW(top, wide(APPS).as_ptr()) } {
            windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND => Ok(()),
            status => check(status),
        }
    }
}

enum Value {
    Text(OsString),
    Number(u32),
}

impl Places {
    /// The places of the person who runs this.
    pub fn of_user() -> Option<Self> {
        let variable = |name| {
            let path = PathBuf::from(std::env::var_os(name)?);
            path.is_absolute().then_some(path)
        };
        let local = variable("LOCALAPPDATA")?;
        #[cfg(debug_assertions)]
        let registry = std::env::var_os("FERRUM_TEST_REGISTRY")
            .map_or(Registry::User, |file| Registry::File(file.into()));
        #[cfg(not(debug_assertions))]
        let registry = Registry::User;
        Some(Self {
            root: local.join("Programs").join(PRODUCT),
            data: local.join(PRODUCT),
            menu: variable("APPDATA")?.join(r"Microsoft\Windows\Start Menu\Programs"),
            registry,
        })
    }

    #[cfg(test)]
    fn of_test(folder: &Path) -> Self {
        Self {
            root: folder.join(r"Programs\Ferrum"),
            data: folder.join("Ferrum"),
            menu: folder.join("Menu"),
            registry: Registry::File(folder.join("registry.dat")),
        }
    }

    fn shortcut(&self) -> PathBuf {
        self.menu.join("Ferrum.lnk")
    }

    /// Adds Ferrum to the list of apps. `size` is in bytes.
    fn register(&self, version: &str, size: u64) -> io::Result<()> {
        let launcher = self.root.join(PROGRAM);
        let quoted = |rest: &str| {
            let mut text = OsString::from("\"");
            text.push(&launcher);
            text.push("\"");
            text.push(rest);
            Value::Text(text)
        };
        self.registry.write(&[
            ("DisplayName", Value::Text(PRODUCT.into())),
            ("DisplayVersion", Value::Text(version.into())),
            ("Publisher", Value::Text("Ferrum contributors".into())),
            ("DisplayIcon", Value::Text(launcher.clone().into())),
            ("InstallLocation", Value::Text(self.root.clone().into())),
            ("UninstallString", quoted(" --uninstall")),
            ("QuietUninstallString", quoted(" --uninstall --quiet")),
            (
                "URLInfoAbout",
                Value::Text("https://github.com/duckyeu/Ferrum".into()),
            ),
            ("EstimatedSize", Value::Number((size / 1024) as u32)),
            ("NoModify", Value::Number(1)),
            ("NoRepair", Value::Number(1)),
        ])
    }

    /// Shows the new version in the list of apps. Changes nothing if this copy is not there.
    pub fn renew(&self, root: &Root, version: &str) -> io::Result<()> {
        let ours = self.registry.read("InstallLocation");
        if root.path() != self.root || ours.is_none_or(|place| Path::new(&place) != self.root) {
            return Ok(());
        }
        if self.registry.read("DisplayVersion").as_deref() == Some(version) {
            return Ok(());
        }
        self.registry
            .write(&[("DisplayVersion", Value::Text(version.into()))])
    }
}

/// Why nothing was installed or removed.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Files are missing or differ from the lists beside them.
    Incomplete,
    Newer(String),
    Running,
    Problem(Problem),
}

impl Refusal {
    pub fn text(&self) -> String {
        match self {
            Self::Incomplete => "Some files of this folder are missing or damaged. Unpack the whole download again and start the installation from there.".into(),
            Self::Newer(version) => format!("Ferrum {version} is already installed, and it is newer. Nothing was changed."),
            Self::Running => "Ferrum is still running. Close all of its windows, private ones too, and try again.".into(),
            Self::Problem(problem) => problem.text(),
        }
    }
}

impl From<Problem> for Refusal {
    fn from(problem: Problem) -> Self {
        Self::Problem(problem)
    }
}

impl From<io::Error> for Refusal {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::ResourceBusy => Self::Running,
            ErrorKind::InvalidData | ErrorKind::NotFound => Self::Incomplete,
            _ => Self::Problem(error.into()),
        }
    }
}

/// A folder that somebody unpacked, with both lists of files.
pub fn is_unpacked(folder: &Path) -> bool {
    [index_name(Kind::App), index_name(Kind::Engine), LAUNCHER]
        .iter()
        .all(|name| folder.join(name).is_file())
}

fn bring(root: &Root, from: &Path, work: &Work) -> Result<(Entry, u64), Refusal> {
    let stop = AtomicBool::new(false);
    let staging = root.stage(work)?;
    let mut size = 0;
    for kind in [Kind::App, Kind::Engine] {
        let (index, hash) = package::stored_index(from, kind)?;
        size += index.unpacked();
        // Copies, because the folder belongs to the user and may change.
        package::transfer(from, staging.folder(), &index, false, &stop)?;
        let (copied, same) = package::stored_index(staging.folder(), kind)?;
        if hash != same {
            return Err(Refusal::Incomplete);
        }
        // Looks at what arrived, not at what was there.
        package::verify(staging.folder(), &copied, &stop)?;
    }
    Ok((root.complete(staging, work)?, size))
}

/// Installs the version in a folder, or brings an older installation up to it.
pub fn install(places: &Places, from: &Path) -> Result<String, Refusal> {
    let (index, _) = package::stored_index(from, Kind::App)?;
    let version = Version::parse(&index.version).ok_or(Refusal::Incomplete)?;
    fs::create_dir_all(&places.root)?;
    let root = Root::at(places.root.clone());
    let work = root.work()?;
    let present = Root::open(&places.root).and_then(|r| r.state().ok());
    if let Some(state) = &present
        && state.standing().current > version
    {
        return Err(Refusal::Newer(state.current.version.clone()));
    }
    let (entry, size) = bring(&root, from, &work)?;
    root.switch(entry.clone(), &work)?;
    // The user asked for exactly this version, so an old failure does not count. Neither does
    // a higher number, which may come from a stolen key.
    root.change(|state| {
        state.failed.retain(|v| *v != index.version);
        state.highest = version.build();
    })?;
    // The present one may be damaged, and then nothing else repairs it.
    root.replace_launcher(&entry, &work)?;
    places.register(&index.version, size)?;
    fs::create_dir_all(&places.menu)?;
    shell::shortcut(&places.shortcut(), &root.launcher())?;
    Ok(index.version)
}

/// Takes the locks of all profiles, also against copies that run from a folder.
fn lock_profiles(folder: &Path) -> Result<Vec<File>, Refusal> {
    let list = match fs::read_dir(folder) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        list => list?,
    };
    let mut locks = Vec::new();
    for profile in list {
        let file = profile?.path().join(PROFILE_LOCK);
        let lock = match OpenOptions::new().read(true).write(true).open(file) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            lock => lock?,
        };
        match lock.try_lock() {
            Ok(()) => locks.push(lock),
            Err(TryLockError::WouldBlock) => return Err(Refusal::Running),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
    Ok(locks)
}

/// Gives a running launcher another name, which is allowed, and returns that. Whoever deletes
/// it later cannot hit a new one that was installed meanwhile.
pub fn set_aside(launcher: &Path) -> PathBuf {
    let name = format!("{PROGRAM}.old-{}", std::process::id());
    let aside = launcher.with_file_name(name);
    match fs::rename(launcher, &aside) {
        Ok(()) => aside,
        Err(_) => launcher.to_owned(),
    }
}

/// Removes the program. Profiles stay unless the user said otherwise. The launcher itself
/// is left, because a program cannot delete its own file. Can be repeated after a failure at
/// any step: the entry in the list of apps goes last.
pub fn uninstall(places: &Places, profiles: bool) -> Result<(), Refusal> {
    let root = Root::at(places.root.clone());
    let work = root.work()?;
    if root.is_running() {
        return Err(Refusal::Running);
    }
    let all = places.data.join("Profiles");
    let locks = if profiles {
        lock_profiles(&all)?
    } else {
        Vec::new()
    };
    let shortcut = places.shortcut();
    match fs::remove_file(shortcut) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    if profiles {
        // Windows does not delete an open file at once.
        drop(locks);
        match fs::remove_dir_all(all) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        // Only if nothing else is in it.
        let _ = fs::remove_dir(&places.data);
    }
    for folder in ["downloads", "versions"] {
        match fs::remove_dir_all(places.root.join(folder)) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    places.registry.remove()?;
    drop(work);
    for entry in fs::read_dir(&places.root)?.flatten() {
        // Fails for the launcher, which runs.
        let _ = fs::remove_file(entry.path());
    }
    let _ = fs::remove_dir(&places.root);
    Ok(())
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use crate::install::tests::fill;

    fn source(folder: &Path, version: &str) -> PathBuf {
        let from = folder.join(format!("unpacked-{version}"));
        fill(&from, version, "158.0.1");
        from
    }

    #[test]
    fn installs_updates_and_removes_only_its_own_things() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::of_test(folder.path());
        let profile = places.data.join(r"Profiles\default");
        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join("state.json"), b"mine").unwrap();
        fs::create_dir_all(&places.menu).unwrap();
        fs::write(places.menu.join("Other.lnk"), b"other").unwrap();
        let from = source(folder.path(), "0.1.0");
        assert!(is_unpacked(&from));
        assert_eq!(install(&places, &from).unwrap(), "0.1.0");
        let root = Root::open(&places.root).unwrap();
        assert!(root.launcher().is_file());
        assert_eq!(root.state().unwrap().current.version, "0.1.0");
        // A link holds the path as UTF-16.
        let link = fs::read(places.shortcut()).unwrap();
        let has = |text: &str| {
            let text: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            link.windows(text.len()).any(|w| w == text)
        };
        assert!(has(r"Programs\Ferrum\Ferrum.exe") && has("Ferrum.Browser"));
        assert!(!has("versions"));
        let read = |name| places.registry.read(name);
        assert_eq!(read("DisplayVersion").as_deref(), Some("0.1.0"));
        let command = format!("\"{}\" --uninstall", root.launcher().display());
        assert_eq!(read("UninstallString"), Some(command));

        // Installing a newer one by hand works like an update.
        let newer = source(folder.path(), "0.2.0");
        install(&places, &newer).unwrap();
        let state = root.state().unwrap();
        assert_eq!(state.current.version, "0.2.0");
        assert_eq!(state.previous.unwrap().version, "0.1.0");
        assert_eq!(install(&places, &from), Err(Refusal::Newer("0.2.0".into())));
        places.renew(&root, "0.3.0").unwrap();
        assert_eq!(read("DisplayVersion").as_deref(), Some("0.3.0"));

        uninstall(&places, false).unwrap();
        assert!(!places.root.exists() && !places.shortcut().exists());
        assert_eq!(read("DisplayName"), None);
        assert_eq!(fs::read(profile.join("state.json")).unwrap(), b"mine");
        assert!(places.menu.join("Other.lnk").exists());
        // The folder of the user was only read.
        assert!(is_unpacked(&from));
    }

    #[test]
    fn profiles_go_only_when_asked_and_nothing_goes_while_ferrum_runs() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = tempfile::tempdir().unwrap();
        let places = Places::of_test(folder.path());
        fs::create_dir_all(places.data.join(r"Profiles\default")).unwrap();
        fs::write(places.data.join("else.txt"), b"?").unwrap();
        install(&places, &source(folder.path(), "0.1.0")).unwrap();
        let root = Root::open(&places.root).unwrap();
        let program = places
            .root
            .join("versions")
            .join(root.state().unwrap().current.folder)
            .join(PROGRAM);
        let running = fs::OpenOptions::new()
            .read(true)
            .share_mode(5)
            .open(&program)
            .unwrap();
        assert_eq!(uninstall(&places, true), Err(Refusal::Running));
        assert!(program.exists() && places.data.join("Profiles").exists());
        assert!(places.shortcut().exists());
        // The same version again, while it runs.
        let again = install(&places, &source(folder.path(), "0.1.0"));
        assert_eq!(again, Err(Refusal::Running));
        drop(running);
        uninstall(&places, true).unwrap();
        assert!(!places.data.join("Profiles").exists());
        assert!(places.data.join("else.txt").exists());
    }

    /// A thief of the key can sign any number. Installing by hand is the way out.
    #[test]
    fn installing_by_hand_forgets_a_false_highest_number() {
        use crate::manifest::{Verdict, tests::sample};
        let folder = tempfile::tempdir().unwrap();
        let places = Places::of_test(folder.path());
        install(&places, &source(folder.path(), "0.1.0")).unwrap();
        let root = Root::open(&places.root).unwrap();
        root.change(|s| s.highest = 999_999_999).unwrap();
        install(&places, &source(folder.path(), "0.2.0")).unwrap();
        let next = sample("0.3.0");
        let state = root.state().unwrap();
        let verdict = next.judge(&state.standing(), next.released);
        assert_eq!(verdict, Ok(Verdict::New(Version(0, 3, 0))));
        let last = sample("0.1.0");
        let verdict = last.judge(&state.standing(), last.released);
        assert_eq!(verdict, Err(Problem::Older));
    }

    #[test]
    fn installing_again_repairs_the_launcher() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::of_test(folder.path());
        let from = source(folder.path(), "0.1.0");
        install(&places, &from).unwrap();
        let launcher = places.root.join(PROGRAM);
        let good = fs::read(&launcher).unwrap();
        fs::write(&launcher, b"cleaned").unwrap();
        install(&places, &from).unwrap();
        assert_eq!(fs::read(&launcher).unwrap(), good);
    }

    #[test]
    fn a_removal_that_was_interrupted_can_be_finished() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::of_test(folder.path());
        install(&places, &source(folder.path(), "0.1.0")).unwrap();
        fs::remove_dir_all(places.root.join("versions")).unwrap();
        uninstall(&places, false).unwrap();
        assert_eq!(places.registry.read("DisplayName"), None);
        assert!(!places.root.exists() && !places.shortcut().exists());
    }

    #[test]
    fn a_part_that_is_held_leaves_the_versions() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = tempfile::tempdir().unwrap();
        let places = Places::of_test(folder.path());
        install(&places, &source(folder.path(), "0.1.0")).unwrap();
        let root = Root::open(&places.root).unwrap();
        fs::create_dir_all(root.downloads()).unwrap();
        let part = root.downloads().join("x.part");
        fs::write(&part, b"x").unwrap();
        let held = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&part)
            .unwrap();
        assert!(uninstall(&places, false).is_err());
        assert!(Root::open(&places.root).is_some());
        drop(held);
        uninstall(&places, false).unwrap();
        assert!(!places.root.exists());
    }

    /// A copy that runs from a folder uses the same profiles.
    #[test]
    fn a_profile_in_use_stops_the_removal_before_anything_is_gone() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::of_test(folder.path());
        install(&places, &source(folder.path(), "0.1.0")).unwrap();
        for name in ["a", "b"] {
            let profile = places.data.join("Profiles").join(name);
            fs::create_dir_all(&profile).unwrap();
            fs::write(profile.join(PROFILE_LOCK), b"").unwrap();
            fs::write(profile.join("state.json"), b"mine").unwrap();
        }
        let used = places.data.join("Profiles/b").join(PROFILE_LOCK);
        let used = File::open(used).unwrap();
        used.try_lock().unwrap();
        assert_eq!(uninstall(&places, true), Err(Refusal::Running));
        assert!(places.shortcut().exists() && Root::open(&places.root).is_some());
        assert!(places.data.join("Profiles/a/state.json").exists());
        drop(used);
        uninstall(&places, true).unwrap();
        assert!(!places.data.exists());
    }

    #[test]
    fn a_launcher_that_waits_for_its_end_is_not_the_next_one() {
        let folder = tempfile::tempdir().unwrap();
        let launcher = folder.path().join(PROGRAM);
        fs::write(&launcher, b"old").unwrap();
        let old = set_aside(&launcher);
        fs::write(&launcher, b"new").unwrap();
        fs::remove_file(old).unwrap();
        assert_eq!(fs::read(&launcher).unwrap(), b"new");
    }

    #[test]
    fn an_incomplete_folder_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::of_test(folder.path());
        let from = source(folder.path(), "0.1.0");
        fs::write(from.join("libcef.dll"), b"engine 158.0.X").unwrap();
        assert_eq!(install(&places, &from), Err(Refusal::Incomplete));
        fs::remove_file(from.join("libcef.dll")).unwrap();
        assert_eq!(install(&places, &from), Err(Refusal::Incomplete));
        assert!(Root::open(&places.root).is_none());
        assert!(!places.shortcut().exists());
        assert_eq!(places.registry.read("DisplayName"), None);
    }
}
