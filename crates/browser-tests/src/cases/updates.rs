//! Installing, updating and going back, with a server of the test instead of GitHub.
//! Everything lies in the folder of the case: programs, profiles, Start menu and registry.
use crate::Test;
use crate::browser::{self, Browser};
use crate::process;
use ferrum_update::crypto::{hex, sha256, signing::PrivateKey};
use ferrum_update::install::{LAUNCHER, PROGRAM, Root, State};
use ferrum_update::manifest::{FILE, Kind, Manifest, Package, SCHEMA, SIGNATURE_FILE, Version};
use ferrum_update::package::{self, ENGINE, Index, files_in, index_name};
use ferrum_update::{CHANNEL, PLATFORM, PRODUCT, now};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::{IDNO, IDYES};

const OLD: &str = env!("CARGO_PKG_VERSION");
const NEW: &str = "0.1.1";
const CHROMIUM: &str = "158.0.8127.108";
static GO: AtomicBool = AtomicBool::new(false);

/// For work that takes longer than an answer of the window.
#[track_caller]
fn patient(what: &str, mut condition: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(100);
    while !condition() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A folder as somebody unpacks it. Links take no space.
fn unpacked(test: &Test, version: &str) -> PathBuf {
    let from = test.exe.parent().unwrap();
    let folder = test.root.join(format!("unpacked-{version}"));
    fs::create_dir_all(folder.join("locales")).unwrap();
    let locales = files_in(&from.join("locales")).unwrap();
    let locales = locales.iter().map(|name| format!("locales/{name}"));
    let engine: Vec<String> = ENGINE.iter().map(|n| (*n).into()).chain(locales).collect();
    let app = [PROGRAM, "ferrum.dll"].map(String::from);
    for name in engine.iter().chain(&app) {
        fs::hard_link(from.join(name), folder.join(name)).unwrap();
    }
    fs::hard_link(from.join("ferrum-launcher.exe"), folder.join(LAUNCHER)).unwrap();
    let app = app.into_iter().chain([LAUNCHER.into()]).collect();
    for (kind, version, files) in [(Kind::App, version, app), (Kind::Engine, CHROMIUM, engine)] {
        let index = Index::of(&folder, kind, version, files).unwrap();
        fs::write(folder.join(index_name(kind)), index.bytes().unwrap()).unwrap();
    }
    folder
}

fn root(test: &Test) -> Root {
    Root::at(test.root.join(r"Programs\Ferrum"))
}

fn state(test: &Test) -> State {
    root(test).state().expect("no installation")
}

/// Brings a version to its place as an installer does, without the rest of Windows.
fn put(test: &Test, version: &str) {
    let folder = unpacked(test, version);
    let root = root(test);
    fs::create_dir_all(root.path()).unwrap();
    let work = root.work().unwrap();
    let staging = root.stage(&work).unwrap();
    for kind in [Kind::App, Kind::Engine] {
        let (index, _) = package::stored_index(&folder, kind).unwrap();
        package::transfer(&folder, staging.folder(), &index, true, &GO).unwrap();
    }
    let entry = root.complete(staging, &work).unwrap();
    root.switch(entry.clone(), &work).unwrap();
    root.replace_launcher(&entry, &work).unwrap();
}

/// A release and the address where it lies.
struct Releases {
    folder: PathBuf,
    address: String,
    key: PrivateKey,
    seen: Arc<Mutex<Vec<String>>>,
}

fn serve(stream: &mut TcpStream, folder: &Path, seen: &Mutex<Vec<String>>) -> std::io::Result<()> {
    let mut line = String::new();
    let mut reader = BufReader::new(stream.try_clone()?);
    reader.read_line(&mut line)?;
    let mut header = String::from("-");
    while header.trim() != "" {
        header.clear();
        reader.read_line(&mut header)?;
    }
    let path = line.split(' ').nth(1).unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or_default().to_owned();
    let file = fs::read(folder.join(&name)).ok();
    seen.lock().unwrap().push(name);
    let (status, body) = match file {
        Some(body) => ("200 OK", body),
        None => ("404 Not Found", Vec::new()),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)
}

impl Releases {
    fn start(test: &Test) -> Self {
        let folder = test.root.join("releases");
        fs::create_dir(&folder).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/releases", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (files, list) = (folder.clone(), seen.clone());
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = serve(&mut stream, &files, &list);
            }
        });
        Self {
            folder,
            address,
            key: PrivateKey::generate().unwrap(),
            seen,
        }
    }

    /// Publishes a version with the engine that everybody has.
    fn publish(&self, test: &Test, version: &str) {
        let folder = unpacked(test, version);
        let (app, app_list) = package::stored_index(&folder, Kind::App).unwrap();
        let (engine, engine_list) = package::stored_index(&folder, Kind::Engine).unwrap();
        let mut packed = Vec::new();
        package::pack(&folder, &app, &mut packed).unwrap();
        let sha256 = hex(&sha256(&packed).unwrap());
        // Nobody may ask for the engine, so it does not exist.
        let missing = "ab".repeat(32);
        let package = |kind, size, sha256: String, unpacked, index| Package {
            kind,
            name: Package::file_name(kind, &sha256),
            size,
            sha256,
            unpacked,
            index,
        };
        let packages = vec![
            package(
                Kind::App,
                packed.len() as u64,
                sha256,
                app.unpacked(),
                app_list,
            ),
            package(Kind::Engine, 1000, missing, engine.unpacked(), engine_list),
        ];
        fs::write(self.folder.join(&packages[0].name), packed).unwrap();
        let manifest = Manifest {
            schema: SCHEMA,
            product: PRODUCT.into(),
            channel: CHANNEL.into(),
            platform: PLATFORM.into(),
            build: Version::parse(version).unwrap().build(),
            version: version.into(),
            released: now(),
            expires: now() + 86_400,
            packages,
        };
        let text = serde_json::to_vec(&manifest).unwrap();
        let signature = self.key.sign(&text).unwrap();
        fs::write(self.folder.join(SIGNATURE_FILE), signature).unwrap();
        fs::write(self.folder.join(FILE), text).unwrap();
    }

    fn seen(&self) -> Vec<String> {
        std::mem::take(&mut self.seen.lock().unwrap())
    }

    /// A program that believes this server and this key, and a registry that is a file.
    fn command(&self, test: &Test, program: &Path, arguments: &[&str]) -> Command {
        let mut command = test.command(arguments);
        let environment: Vec<_> = command
            .get_envs()
            .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
            .collect();
        let mut own = Command::new(program);
        own.args(arguments)
            .envs(environment)
            .env("FERRUM_TEST_UPDATE_URL", &self.address)
            .env("FERRUM_TEST_UPDATE_KEY", hex(&self.key.public()))
            .env("FERRUM_TEST_REGISTRY", test.root.join("registry.dat"));
        command = own;
        command
    }

    fn open(&self, test: &Test, arguments: &[&str], environment: &[(&str, &str)]) -> Browser {
        let launcher = root(test).launcher();
        let mut command = self.command(test, &launcher, arguments);
        command.envs(environment.iter().copied());
        browser::start(command);
        Browser::appears(None, Duration::from_secs(30))
    }
}

#[track_caller]
fn wait_text(b: &Browser, text: &str) {
    patient(&format!("the text '{text}'"), || {
        b.elements().iter().any(|e| e.name.contains(text))
    });
}

/// The version whose program a browser runs.
fn running(b: &Browser) -> String {
    let line = process::command_line(b.id()).unwrap();
    let (_, rest) = line.split_once(r"versions\").expect("not installed");
    rest.split_once('-').unwrap().0.to_owned()
}

fn is_debug(test: &Test) -> bool {
    if !test.is_debug() {
        test.note("not tested: only debug builds accept a server and a key of the test");
    }
    test.is_debug()
}

/// A copy that nobody installed says so and leaves everything alone.
pub fn folder(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open("ferrum://settings", "Settings");
    b.write("search", "updates");
    wait_text(&b, "does not update itself");
    assert!(b.elements().iter().all(|e| e.name != "Check now"));
    b.stop();
    assert!(!test.root.join("Programs").exists());
}

/// From an unpacked folder to the next version and away again.
pub fn install(test: &Test) {
    if !is_debug(test) {
        return;
    }
    let releases = Releases::start(test);
    let folder = unpacked(test, OLD);
    let installer = folder.join(LAUNCHER);
    let mut setup = releases.command(test, &installer, &["--install", "--quiet"]);
    assert!(setup.status().unwrap().success(), "not installed");
    let menu = r"roaming\Microsoft\Windows\Start Menu\Programs\Ferrum.lnk";
    assert!(test.root.join(menu).is_file());
    assert_eq!(state(test).current.version, OLD);

    let verifier = [("FERRUM_TEST_VERIFIER", "allow")];
    let mut b = releases.open(test, &["--profile", "test"], &verifier);
    assert_eq!(running(&b), OLD);
    // Without this, only the restart itself can bring the tabs back.
    b.open("ferrum://settings", "Settings");
    b.flip("Restore tabs");
    b.write("search", "updates");
    wait_text(&b, "a few times a day");
    test.picture(&b, "idle");
    b.click_named("Check now");
    wait_text(&b, "no published update");
    assert_eq!(releases.seen(), [FILE]);

    releases.publish(test, NEW);
    b.click_named("Check now");
    wait_text(&b, "Version 0.1.1 starts the next time");
    test.picture(&b, "ready");
    let asked = releases.seen();
    assert!(
        asked.len() == 3 && asked[2].starts_with("ferrum-app-"),
        "{asked:?}"
    );
    assert_eq!(state(test).current.version, NEW);
    assert_eq!(running(&b), OLD, "a running version changed");

    // The old version has to close the vault before the new one opens it.
    b.open("ferrum://passwords", "Passwords");
    b.need_named("Add…");
    super::passwords::add(&b, "vault-site.test", "synthetic-user", "synthetic-Pa55");
    b.need_named("Saved.");

    // Text that was typed into a page is not thrown away without a question.
    b.click("new-tab");
    b.wait_page("New tab");
    b.open(&test.site.url("/typed"), "Empty field");
    b.click_page(80, 80, crate::browser::Mouse::Left);
    b.key(
        windows::Win32::UI::Input::KeyboardAndMouse::VK_A,
        crate::browser::PLAIN,
    );
    b.wait_page("Typed");
    b.click("update");
    b.answer(IDNO);
    b.wait_page("Typed");
    b.click("update");
    let tabs = b.tabs().len();
    b.answer(IDYES);
    let old = b.id();
    b.wait_end();
    let b = Browser::appears(Some(old), Duration::from_secs(30));
    assert_eq!(running(&b), NEW);
    b.wait_tabs(tabs);
    b.wait_page("Empty field");
    b.open("ferrum://passwords", "Passwords");
    b.need_named("vault-site.test, synthetic-user");
    patient("the new version to prove itself", || {
        state(test).trial.is_none()
    });
    b.open("ferrum://settings", "Settings");
    b.write("search", "updates");
    b.click_named("Check now");
    wait_text(&b, "Ferrum is up to date");
    assert!(releases.seen().iter().all(|n| !n.ends_with(".pkg")));
    assert_eq!(state(test).previous.unwrap().version, OLD);
    b.stop();
    assert_eq!(test.state("test").unwrap()["resume"], false);

    let launcher = root(test).launcher();
    let mut remove = releases.command(test, &launcher, &["--uninstall", "--quiet"]);
    assert!(remove.status().unwrap().success(), "not removed");
    patient("the end of the program folder", || {
        !root(test).path().exists()
    });
    assert!(!test.root.join(menu).exists());
    assert!(test.state("test").is_some(), "the profile is gone");
}

/// An update that comes by itself and does not start.
pub fn broken(test: &Test) {
    if !is_debug(test) {
        return;
    }
    let releases = Releases::start(test);
    put(test, OLD);
    releases.publish(test, NEW);
    let soon = [("FERRUM_TEST_UPDATE_SOON", "1")];

    // Private windows never look, whoever asks.
    let b = releases.open(test, &["--private"], &soon);
    b.open("ferrum://settings", "Settings");
    b.write("search", "updates");
    wait_text(&b, "Private windows neither look");
    std::thread::sleep(Duration::from_secs(2));
    b.stop();
    assert!(releases.seen().is_empty());

    let metered = [soon[0], ("FERRUM_TEST_METERED", "1")];
    let b = releases.open(test, &["--profile", "test"], &metered);
    b.open("ferrum://settings", "Settings");
    b.write("search", "updates");
    wait_text(&b, "metered");
    b.stop();
    assert!(releases.seen().is_empty());

    let b = releases.open(test, &["--profile", "test"], &soon);
    b.open(&test.site.url("/one"), "First rendered");
    patient("the update", || state(test).current.version == NEW);
    b.stop();

    // A profile that no version can read says nothing about the new one. The old version
    // tries it as well and tells the user.
    let damaged = test.root.join("Ferrum/Profiles/damaged");
    fs::create_dir_all(&damaged).unwrap();
    fs::write(damaged.join("state.json"), b"{").unwrap();
    for _ in 0..3 {
        let launcher = root(test).launcher();
        let mut start = releases.command(test, &launcher, &["--profile", "damaged"]);
        let mut launcher = start.spawn().unwrap();
        let process = browser::message_of(Duration::from_secs(30)).expect("no message");
        let line = process::command_line(process).unwrap();
        browser::dismiss_message();
        assert!(line.contains(&format!(r"versions\{OLD}-")), "{line}");
        assert!(launcher.wait().unwrap().success());
    }
    let now = state(test);
    assert_eq!(now.current.version, NEW);
    assert!(now.failed.is_empty() && now.trial.is_some_and(|t| t.starts == 0));

    let fails = [("FERRUM_TEST_BROKEN", NEW)];
    let b = releases.open(test, &["--profile", "test"], &fails);
    assert_eq!(running(&b), OLD);
    b.wait_page("First rendered");
    let now = state(test);
    assert_eq!(
        (now.current.version.as_str(), now.failed.as_slice()),
        (OLD, &[NEW.into()][..])
    );
    b.open("ferrum://settings", "Settings");
    b.write("search", "updates");
    wait_text(&b, "Version 0.1.1 did not start here");
    test.picture(&b, "went-back");
    releases.seen();
    b.click_named("Check now");
    patient("another look", || releases.seen().len() == 2);
    wait_text(&b, "Version 0.1.1 did not start here");
    b.stop();
    assert_eq!(
        state(test).current.version,
        OLD,
        "the broken version came again"
    );
}

fn contains(file: &Path, text: &str) -> bool {
    let bytes = fs::read(file).unwrap();
    let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
        || bytes.windows(wide.len()).any(|w| w == wide)
}

/// The flag that keeps Windows from looking for libraries in the folder of the program, which
/// may be a folder full of downloads. 0x800 is LOAD_LIBRARY_SEARCH_SYSTEM32.
fn library_flags(file: &Path) -> u16 {
    let bytes = fs::read(file).unwrap();
    let long = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let short = |at: usize| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
    let header = long(0x3c) + 24;
    let table = header + usize::from(short(header - 4));
    // Entry 10 is the load configuration.
    let address = long(header + 112 + 10 * 8);
    (0..usize::from(short(header - 18)))
        .map(|n| table + 40 * n)
        .find_map(|s| {
            let offset = address.checked_sub(long(s + 12))?;
            (offset < long(s + 16)).then(|| short(long(s + 20) + offset + 78))
        })
        .unwrap_or_default()
}

/// The launcher with the browser as it was built, and nothing for tests in it.
pub fn release(test: &Test) {
    let folder = test.exe.parent().unwrap();
    for name in ["ferrum.dll", "ferrum-launcher.exe"] {
        // Debug builds have these words, which shows that this search finds them.
        let found = contains(&folder.join(name), "FERRUM_TEST_");
        assert_eq!(found, test.is_debug(), "{name}");
    }
    assert_eq!(library_flags(&folder.join("ferrum-launcher.exe")), 0x800);
    put(test, OLD);
    put(test, NEW);
    // No request leaves this computer, whatever keys this build has.
    root(test).change(|s| s.automatic = false).unwrap();
    assert!(state(test).trial.is_some());
    let launcher = root(test).launcher();
    let start = |arguments: &[&str]| {
        let mut command = Command::new(&launcher);
        let model = test.command(arguments);
        let environment = model.get_envs().filter_map(|(n, v)| Some((n, v?)));
        command.args(arguments).envs(environment);
        command
    };
    // Refused arguments are not the fault of a new version.
    for _ in 0..3 {
        assert!(start(&["--unknown"]).status().unwrap().success());
    }
    assert_eq!(state(test).current.version, NEW);
    browser::start(start(&["--profile", "work"]));
    let b = Browser::appears(None, Duration::from_secs(30));
    assert_eq!(running(&b), NEW);
    b.open(&test.site.url("/one"), "First rendered");
    patient("the new version to prove itself", || {
        state(test).trial.is_none()
    });
    b.stop();
    assert!(test.state("work").is_some());
}
