//! Whole updates against a server on this computer, in a folder of their own.
use super::*;
use crate::crypto::signing::PrivateKey;
use crate::crypto::{hex, sha256};
use crate::install::tests::{GO, add, fill, fresh};
use crate::install::{PROGRAM, Root};
use crate::manifest::tests::sample;
use crate::package::stored_index;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};

const NOW: u64 = 1_000_100;

#[derive(Clone)]
enum Page {
    File(Vec<u8>),
    Redirect(String),
    /// Breaks the connection after so many bytes, once.
    Broken(Vec<u8>, usize),
    /// Says another length than it has.
    Liar(Vec<u8>, usize),
    Endless,
    /// One byte now and then.
    Drip(Vec<u8>),
    /// The first answer, then the second.
    Then(Vec<u8>, Vec<u8>),
    Status(u32),
}

#[derive(Default)]
struct Pages {
    pages: HashMap<String, Page>,
    /// Request lines and ranges.
    seen: Vec<String>,
    /// Everything that was ever sent here.
    headers: String,
}

struct Server {
    source: Source,
    origin: String,
    shared: Arc<Mutex<Pages>>,
}

fn serve(stream: TcpStream, shared: &Mutex<Pages>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut from = 0;
    let mut all = line.clone();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? <= 2 {
            break;
        }
        all.push_str(&header);
        if let Some(range) = header.strip_prefix("Range: bytes=") {
            from = range.trim().trim_end_matches('-').parse().unwrap_or(0);
        }
    }
    let page = {
        let mut shared = shared.lock().unwrap();
        shared.headers.push_str(&all);
        shared.seen.push(if from > 0 {
            format!("{path} from {from}")
        } else {
            path.clone()
        });
        let page = shared.pages.get(&path).cloned();
        if let Some(Page::Broken(bytes, _) | Page::Then(_, bytes)) = &page {
            let whole = Page::File(bytes.clone());
            shared.pages.insert(path, whole);
        }
        page
    };
    let (bytes, length, cut) = match page {
        None => return write!(stream, "HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n"),
        Some(Page::Status(n)) => {
            return write!(stream, "HTTP/1.1 {n} No\r\nContent-Length: 0\r\n\r\n");
        }
        Some(Page::Redirect(to)) => {
            return write!(
                stream,
                "HTTP/1.1 302 Found\r\nLocation: {to}\r\nSet-Cookie: id=1\r\nContent-Length: 0\r\n\r\n"
            );
        }
        Some(Page::Endless) => {
            write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")?;
            loop {
                stream.write_all(&[b' '; 4096])?;
            }
        }
        Some(Page::Drip(bytes)) => {
            let length = bytes.len();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n"
            )?;
            for byte in bytes {
                stream.write_all(&[byte])?;
                std::thread::sleep(Duration::from_millis(50));
            }
            return Ok(());
        }
        Some(Page::File(bytes) | Page::Then(bytes, _)) => (bytes.clone(), bytes.len(), bytes.len()),
        Some(Page::Broken(bytes, cut)) => (bytes.clone(), bytes.len(), cut),
        Some(Page::Liar(bytes, length)) => (bytes.clone(), length, bytes.len()),
    };
    let status = if from > 0 {
        format!(
            "206 Part\r\nContent-Range: bytes {from}-{}/{length}",
            length - 1
        )
    } else {
        "200 OK".into()
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nSet-Cookie: id=1\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        length - from
    )?;
    stream.write_all(&bytes[from..cut.max(from)])
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let shared = Arc::new(Mutex::new(Pages::default()));
        let pages = shared.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let pages = pages.clone();
                std::thread::spawn(move || serve(stream, &pages));
            }
        });
        Self {
            source: Source::local(&format!("{origin}/releases")).unwrap(),
            origin,
            shared,
        }
    }

    fn put(&self, path: &str, page: Page) {
        let path = format!("/releases/{path}");
        self.shared.lock().unwrap().pages.insert(path, page);
    }

    fn seen(&self) -> Vec<String> {
        std::mem::take(&mut self.shared.lock().unwrap().seen)
    }
}

/// A release as the tool would make it.
struct Release {
    manifest: Manifest,
    files: Vec<(String, Vec<u8>)>,
}

fn release(folder: &Path, version: &str, engine: &str) -> Release {
    let from = folder.join(format!("build-{version}-{engine}"));
    fill(&from, version, engine);
    let mut manifest = sample(version);
    let mut files = Vec::new();
    for (kind, package) in [Kind::App, Kind::Engine]
        .into_iter()
        .zip(&mut manifest.packages)
    {
        let (index, hash) = stored_index(&from, kind).unwrap();
        let mut bytes = Vec::new();
        package::pack(&from, &index, &mut bytes).unwrap();
        package.sha256 = hex(&sha256(&bytes).unwrap());
        package.name = Package::file_name(kind, &package.sha256);
        package.size = bytes.len() as u64;
        package.unpacked = index.unpacked();
        package.index = hash;
        files.push((package.name.clone(), bytes));
    }
    Release { manifest, files }
}

impl Release {
    fn publish(&self, server: &Server, key: &PrivateKey) {
        let text = serde_json::to_vec_pretty(&self.manifest).unwrap();
        let signature = key.sign(&text).unwrap().to_vec();
        server.put("latest/download/ferrum-stable.json", Page::File(text));
        server.put(
            "latest/download/ferrum-stable.json.sig",
            Page::File(signature),
        );
        for (name, bytes) in &self.files {
            server.put(&self.path(name), Page::File(bytes.clone()));
        }
    }

    fn path(&self, name: &str) -> String {
        format!("download/v{}/{name}", self.manifest.version)
    }
}

struct Place {
    folder: tempfile::TempDir,
    root: Root,
    installed: Installed,
    server: Server,
    key: PrivateKey,
}

impl Place {
    /// Version 0.1.0 with engine 158.0.1 is installed.
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = fresh(&folder);
        let entry = add(&root, "0.1.0");
        let program = root.path().join("versions").join(&entry.folder);
        Self {
            root,
            installed: Installed::from_program(&program.join(PROGRAM)).unwrap(),
            server: Server::start(),
            key: PrivateKey::generate().unwrap(),
            folder,
        }
    }

    fn look(&self, now: u64) -> (Result<Outcome, Problem>, Vec<Step>) {
        let keys = [self.key.public()];
        let request = Request {
            source: &self.server.source,
            keys: &keys,
            now,
            stop: &GO,
        };
        let mut steps = Vec::new();
        let result = run(&self.installed, &request, &mut |step| steps.push(step));
        (result, steps)
    }

    fn current(&self) -> String {
        self.root.state().unwrap().current.version
    }

    fn read(&self, file: &str) -> Vec<u8> {
        let folder = self.root.state().unwrap().current.folder;
        fs::read(self.root.path().join("versions").join(folder).join(file)).unwrap()
    }
}

#[test]
fn an_ordinary_update_downloads_only_the_small_package() {
    let place = Place::new();
    let next = release(place.folder.path(), "0.2.0", "158.0.1");
    next.publish(&place.server, &place.key);
    let (result, steps) = place.look(NOW);
    assert_eq!(result, Ok(Outcome::Ready("0.2.0".into())));
    let app = &next.files[0];
    let size = app.1.len() as u64;
    assert_eq!(steps[0], Step::Downloading("0.2.0".into(), 0, size));
    assert_eq!(steps.last(), Some(&Step::Preparing("0.2.0".into())));
    assert_eq!(
        place.server.seen(),
        [
            "/releases/latest/download/ferrum-stable.json".to_owned(),
            "/releases/latest/download/ferrum-stable.json.sig".to_owned(),
            format!("/releases/{}", next.path(&app.0)),
        ]
    );
    let state = place.root.state().unwrap();
    assert_eq!(state.current.version, "0.2.0");
    assert_eq!(state.previous, Some(place.installed.entry.clone()));
    assert_eq!((state.highest, state.checked), (2000, NOW));
    assert!(state.trial.is_some());
    assert_eq!(place.read("ferrum.dll"), b"ferrum.dll 0.2.0");
    assert_eq!(place.read("libcef.dll"), b"engine 158.0.1");
    assert_eq!(
        fs::read_dir(place.root.downloads()).unwrap().count(),
        0,
        "the package stayed on the disk"
    );
    // The old browser still runs and looks again.
    assert_eq!(place.look(NOW).0, Ok(Outcome::Ready("0.2.0".into())));
    // Nothing tells this computer from others.
    let sent = place.server.shared.lock().unwrap().headers.to_lowercase();
    for line in sent.lines().filter(|l| !l.is_empty()) {
        let allowed = [
            "get ",
            "user-agent: ferrum-updater",
            "host: ",
            "connection: ",
        ];
        assert!(allowed.iter().any(|a| line.starts_with(a)), "{line}");
    }
}

#[test]
fn a_new_engine_comes_with_the_update() {
    let place = Place::new();
    let next = release(place.folder.path(), "0.2.0", "159.0.1");
    next.publish(&place.server, &place.key);
    assert_eq!(place.look(NOW).0, Ok(Outcome::Ready("0.2.0".into())));
    assert_eq!(place.server.seen().len(), 4);
    assert_eq!(place.read("libcef.dll"), b"engine 159.0.1");
}

/// A damaged engine on the disk must not spread into the next version.
#[test]
fn a_damaged_engine_is_downloaded_again() {
    let place = Place::new();
    let folder = place.root.path().join("versions");
    let folder = folder.join(&place.installed.entry.folder);
    fs::write(folder.join("libcef.dll"), b"engine 158.0.2").unwrap();
    let next = release(place.folder.path(), "0.2.0", "158.0.1");
    next.publish(&place.server, &place.key);
    assert_eq!(place.look(NOW).0, Ok(Outcome::Ready("0.2.0".into())));
    assert_eq!(place.server.seen().len(), 4);
    assert_eq!(place.read("libcef.dll"), b"engine 158.0.1");
}

#[test]
fn an_interrupted_download_continues() {
    let place = Place::new();
    let next = release(place.folder.path(), "0.2.0", "158.0.1");
    next.publish(&place.server, &place.key);
    let (name, bytes) = &next.files[0];
    place
        .server
        .put(&next.path(name), Page::Broken(bytes.clone(), 200));
    assert_eq!(place.look(NOW).0, Err(Problem::Offline));
    assert_eq!(place.current(), "0.1.0");
    place.server.seen();
    assert_eq!(place.look(NOW).0, Ok(Outcome::Ready("0.2.0".into())));
    let request = place.server.seen().pop().unwrap();
    assert!(request.ends_with(" from 200"), "{request}");
}

/// Bytes that arrive now and then must not hold the check, and with it all others, for days.
#[test]
fn a_server_that_drips_is_given_up() {
    let mut place = Place::new();
    place.server.source.allowed.pace = Duration::from_millis(600);
    let next = release(place.folder.path(), "0.2.0", "158.0.1");
    next.publish(&place.server, &place.key);
    let text = serde_json::to_vec_pretty(&next.manifest).unwrap();
    let (name, bytes) = &next.files[0];
    for (path, page) in [
        ("latest/download/ferrum-stable.json".to_owned(), text),
        (next.path(name), bytes.clone()),
    ] {
        place.server.put(&path, Page::Drip(page.clone()));
        let begin = std::time::Instant::now();
        assert_eq!(place.look(NOW).0, Err(Problem::Offline), "{path}");
        assert!(begin.elapsed() < Duration::from_secs(6));
        place.server.put(&path, Page::File(page));
    }
    // What had arrived of the package is not lost.
    place.server.seen();
    assert_eq!(place.look(NOW).0, Ok(Outcome::Ready("0.2.0".into())));
    let request = place.server.seen().pop().unwrap();
    assert!(request.contains(" from "), "{request}");
}

/// Two files cannot be replaced at once.
#[test]
fn a_release_between_the_two_files_is_no_forgery() {
    let place = Place::new();
    let next = release(place.folder.path(), "0.2.0", "158.0.1");
    next.publish(&place.server, &place.key);
    let text = serde_json::to_vec_pretty(&next.manifest).unwrap();
    let (old, new) = (place.key.sign(b"before").unwrap(), place.key.sign(&text));
    let page = Page::Then(old.to_vec(), new.unwrap().to_vec());
    place
        .server
        .put("latest/download/ferrum-stable.json.sig", page);
    assert_eq!(place.look(NOW).0, Ok(Outcome::Ready("0.2.0".into())));
}

#[test]
fn a_part_with_wrong_contents_is_thrown_away() {
    let place = Place::new();
    let next = release(place.folder.path(), "0.2.0", "158.0.1");
    next.publish(&place.server, &place.key);
    let app = &next.manifest.packages[0];
    fs::create_dir_all(place.root.downloads()).unwrap();
    let part = place.root.downloads().join(format!("{}.part", app.sha256));
    fs::write(&part, [0; 100]).unwrap();
    assert_eq!(place.look(NOW).0, Err(Problem::Damaged));
    assert!(!part.exists());
    assert_eq!(place.look(NOW).0, Ok(Outcome::Ready("0.2.0".into())));
}

/// What a server or somebody in between could try. The old version stays in every case.
#[test]
fn hostile_answers_change_nothing() {
    let place = Place::new();
    let next = release(place.folder.path(), "0.2.0", "158.0.1");
    next.publish(&place.server, &place.key);
    let latest = "latest/download/ferrum-stable.json";
    let text = serde_json::to_vec_pretty(&next.manifest).unwrap();
    let (name, bytes) = &next.files[0];
    let package = next.path(name);
    let mut changed = bytes.clone();
    *changed.last_mut().unwrap() ^= 1;
    let stranger = PrivateKey::generate().unwrap().sign(&text).unwrap();
    let signature = format!("{latest}.sig");
    let long = [&bytes[..], b"more"].concat();
    for (path, page, problem) in [
        (latest, Page::Status(500), Problem::Server(500)),
        (latest, Page::Status(404), Problem::Server(404)),
        (latest, Page::Endless, Problem::Unknown),
        (latest, Page::File(b"{}".to_vec()), Problem::Unsigned),
        (latest, Page::File(vec![]), Problem::Unsigned),
        (
            latest,
            Page::Redirect("https://example.invalid/x".into()),
            Problem::Elsewhere,
        ),
        (
            latest,
            Page::Redirect("http://127.0.0.2/releases/x".into()),
            Problem::Elsewhere,
        ),
        (
            latest,
            Page::Redirect("file:///C:/Windows/win.ini".into()),
            Problem::Elsewhere,
        ),
        (
            latest,
            Page::Redirect(format!("/releases/{latest}")),
            Problem::Elsewhere,
        ),
        (&signature, Page::File(stranger.to_vec()), Problem::Unsigned),
        (&signature, Page::File(vec![0; 64]), Problem::Unsigned),
        (&signature, Page::Endless, Problem::Unknown),
        (&package, Page::File(changed), Problem::Damaged),
        (&package, Page::File(long.clone()), Problem::Damaged),
        (&package, Page::Liar(long, bytes.len()), Problem::Damaged),
        (&package, Page::Endless, Problem::Damaged),
        (&package, Page::Status(404), Problem::Server(404)),
    ] {
        next.publish(&place.server, &place.key);
        place.server.put(path, page);
        let _ = fs::remove_dir_all(place.root.downloads());
        let result = place.look(NOW).0;
        // WinHTTP ends at the length that was announced, so this lie has no effect.
        if result == Ok(Outcome::Ready("0.2.0".into())) {
            assert!(path == package, "{path}");
            place
                .root
                .change(|s| {
                    s.current = place.installed.entry.clone();
                    s.previous = None;
                    s.trial = None;
                })
                .unwrap();
            continue;
        }
        assert_eq!(result, Err(problem), "{path}");
        assert_eq!(place.current(), "0.1.0");
        assert_eq!(place.root.state().unwrap().previous, None);
    }
}

#[test]
fn a_redirect_inside_of_the_releases_is_followed_without_cookies() {
    let place = Place::new();
    let next = release(place.folder.path(), "0.2.0", "158.0.1");
    next.publish(&place.server, &place.key);
    let text = serde_json::to_vec_pretty(&next.manifest).unwrap();
    place
        .server
        .put("download/v0.2.0/ferrum-stable.json", Page::File(text));
    let to = format!(
        "{}/releases/download/v0.2.0/ferrum-stable.json",
        place.server.origin
    );
    place
        .server
        .put("latest/download/ferrum-stable.json", Page::Redirect(to));
    assert_eq!(place.look(NOW).0, Ok(Outcome::Ready("0.2.0".into())));
    let sent = place.server.shared.lock().unwrap().headers.to_lowercase();
    assert!(!sent.contains("cookie"));
}

#[test]
fn old_answers_are_noticed() {
    let place = Place::new();
    release(place.folder.path(), "0.1.0", "158.0.1").publish(&place.server, &place.key);
    assert_eq!(place.look(NOW).0, Ok(Outcome::Current));
    // Somebody repeats it until it is too old.
    let late = sample("0.1.0").expires;
    assert_eq!(place.look(late).0, Err(Problem::Expired));
    let newer = release(place.folder.path(), "0.3.0", "158.0.1");
    newer.publish(&place.server, &place.key);
    let app = newer.path(&newer.files[0].0);
    place.server.put(&app, Page::Status(503));
    assert_eq!(place.look(NOW).0, Err(Problem::Server(503)));
    // 0.3.0 was seen, so 0.2.0 is a step back although it is newer than what runs.
    release(place.folder.path(), "0.2.0", "158.0.1").publish(&place.server, &place.key);
    assert_eq!(place.look(NOW).0, Err(Problem::Older));
    assert_eq!(place.current(), "0.1.0");
}

/// Signed by the right key, but the contents do not belong together.
#[test]
fn a_package_of_another_version_is_not_installed() {
    let place = Place::new();
    let mut mixed = release(place.folder.path(), "0.2.0", "158.0.1");
    let other = release(place.folder.path(), "0.3.0", "158.0.1");
    mixed.manifest.packages[0] = other.manifest.packages[0].clone();
    mixed.files[0] = other.files[0].clone();
    mixed.publish(&place.server, &place.key);
    assert_eq!(place.look(NOW).0, Err(Problem::Damaged));
    assert_eq!(place.current(), "0.1.0");
}

#[test]
fn nobody_answers_or_somebody_else_is_at_work() {
    let place = Place::new();
    let _work = place.root.work().unwrap();
    assert_eq!(place.look(NOW).0, Err(Problem::Busy));
    drop(_work);
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}/releases", closed.local_addr().unwrap());
    drop(closed);
    let request = Request {
        source: &Source::local(&origin).unwrap(),
        keys: &[],
        now: NOW,
        stop: &GO,
    };
    let result = run(&place.installed, &request, &mut |_| {});
    assert_eq!(result, Err(Problem::Offline));
}
