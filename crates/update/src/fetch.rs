//! Downloads through WinHTTP: no cookies, no sign-in, nothing that tells this computer from
//! another one. The caller runs on a thread of its own.
use crate::Problem;
use crate::crypto::{hex, sha256_of};
use crate::manifest::{FILE, Package, SIGNATURE_FILE, Version};
use crate::wide;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use url::Url;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

/// The same for everybody.
const AGENT: &str = "Ferrum-Updater";
const RELEASES: &str = "https://github.com/duckyeu/Ferrum/releases";
/// Where GitHub keeps the files of releases.
const STORES: [&str; 2] = [
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];
const MAX_REDIRECTS: usize = 5;
const MAX_ADDRESS: usize = 8 * 1024;
/// Milliseconds to find, reach, ask and hear the server.
const PATIENCE: [i32; 4] = [15_000, 15_000, 15_000, 30_000];
const PART: usize = 128 * 1024;

/// The one place that updates come from.
#[derive(Clone, Debug)]
pub struct Source {
    base: Url,
    /// A server of a test on this computer.
    local: bool,
}

impl Source {
    pub fn github() -> Self {
        Self {
            base: Url::parse(RELEASES).expect("a fixed address"),
            local: false,
        }
    }

    /// Only for tests, and only on this computer. Builds for users do not contain this.
    #[cfg(debug_assertions)]
    pub fn local(base: &str) -> Option<Self> {
        let base = Url::parse(base).ok()?;
        (base.scheme() == "http" && base.host_str() == Some("127.0.0.1"))
            .then_some(Self { base, local: true })
    }

    /// GitHub, or the server of a test.
    pub fn of_build() -> Self {
        #[cfg(debug_assertions)]
        if let Ok(base) = std::env::var("FERRUM_TEST_UPDATE_URL") {
            return Self::local(&base).expect("tests only use this computer");
        }
        Self::github()
    }

    fn at(&self, path: &str) -> Url {
        let mut url = self.base.clone();
        url.set_path(&format!("{}/{path}", self.base.path()));
        url
    }

    pub fn manifest(&self) -> Url {
        self.at(&format!("latest/download/{FILE}"))
    }

    pub fn signature(&self) -> Url {
        self.at(&format!("latest/download/{SIGNATURE_FILE}"))
    }

    /// From the release itself, because "latest" can change between two requests.
    pub fn package(&self, version: Version, package: &Package) -> Url {
        self.at(&format!("download/v{version}/{}", package.name))
    }

    /// Whether Ferrum may ask this address, first or after a redirect.
    fn allows(&self, url: &Url) -> bool {
        if !url.username().is_empty()
            || url.password().is_some()
            || url.as_str().len() > MAX_ADDRESS
        {
            return false;
        }
        let below = url
            .path()
            .strip_prefix(self.base.path())
            .is_some_and(|rest| rest.starts_with('/'));
        if self.local {
            return url.origin() == self.base.origin() && below;
        }
        url.scheme() == "https"
            && url.port().is_none()
            && match url.host_str() {
                Some("github.com") => below,
                Some(host) => STORES.contains(&host),
                None => false,
            }
    }
}

struct Handle(*mut std::ffi::c_void);

impl Handle {
    fn new(handle: *mut std::ffi::c_void) -> Result<Self, Problem> {
        if handle.is_null() {
            return Err(failure());
        }
        Ok(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: The handle is ours and closed once, requests before their connections.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn failure() -> Problem {
    // SAFETY: Reads a value of this thread.
    match unsafe { GetLastError() } {
        ERROR_WINHTTP_SECURE_FAILURE => Problem::Elsewhere,
        _ => Problem::Offline,
    }
}

fn option(handle: &Handle, option: u32, value: u32) -> Result<(), Problem> {
    // SAFETY: The value is a live local of the size that is passed.
    let set = unsafe { WinHttpSetOption(handle.0, option, (&raw const value).cast(), 4) };
    (set != 0).then_some(()).ok_or_else(failure)
}

/// The fields drop in this order.
struct Answer {
    request: Handle,
    _connection: Handle,
    _session: Handle,
}

impl Answer {
    /// Sends one request and follows nothing.
    fn to(url: &Url, from: u64) -> Result<Self, Problem> {
        let host = wide(url.host_str().ok_or(Problem::Elsewhere)?);
        let port = url.port_or_known_default().ok_or(Problem::Elsewhere)?;
        let mut object = url.path().to_owned();
        if let Some(query) = url.query() {
            object = format!("{object}?{query}");
        }
        let (agent, object) = (wide(AGENT), wide(object));
        let secure = url.scheme() == "https";
        let range = wide(format!("Range: bytes={from}-\r\n"));
        // SAFETY: All strings are alive during the calls and end with a zero. Each handle has
        // an owner before the next call.
        unsafe {
            let session = Handle::new(WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            ))?;
            let [find, reach, ask, hear] = PATIENCE;
            if WinHttpSetTimeouts(session.0, find, reach, ask, hear) == 0 {
                return Err(failure());
            }
            if secure {
                let modern = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
                let newest = modern | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
                // Windows 10 does not know the newer one.
                option(&session, WINHTTP_OPTION_SECURE_PROTOCOLS, newest)
                    .or_else(|_| option(&session, WINHTTP_OPTION_SECURE_PROTOCOLS, modern))?;
            }
            let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                null(),
                object.as_ptr(),
                null(),
                null(),
                null(),
                if secure { WINHTTP_FLAG_SECURE } else { 0 },
            ))?;
            // Redirects are followed by `open`, which looks at each address first.
            option(
                &request,
                WINHTTP_OPTION_DISABLE_FEATURE,
                WINHTTP_DISABLE_COOKIES
                    | WINHTTP_DISABLE_AUTHENTICATION
                    | WINHTTP_DISABLE_REDIRECTS,
            )?;
            let (headers, length) = if from > 0 {
                (range.as_ptr(), range.len() as u32 - 1)
            } else {
                (null(), 0)
            };
            if WinHttpSendRequest(request.0, headers, length, null(), 0, 0, 0) == 0
                || WinHttpReceiveResponse(request.0, null_mut()) == 0
            {
                return Err(failure());
            }
            Ok(Self {
                request,
                _connection: connection,
                _session: session,
            })
        }
    }

    fn status(&self) -> Result<u32, Problem> {
        let (mut status, mut size) = (0u32, 4);
        // SAFETY: The outputs are live locals and the size is theirs.
        let found = unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut size,
                null_mut(),
            )
        };
        (found != 0).then_some(status).ok_or_else(failure)
    }

    fn header(&self, what: u32) -> Option<String> {
        let mut text = vec![0u16; MAX_ADDRESS];
        let mut size = (text.len() * 2) as u32;
        // SAFETY: The buffer is alive and its size in bytes is passed.
        let found = unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                what,
                null(),
                text.as_mut_ptr().cast(),
                &mut size,
                null_mut(),
            )
        };
        text.truncate(size as usize / 2);
        (found != 0).then(|| String::from_utf16(&text).ok())?
    }

    fn read(&self, buffer: &mut [u8]) -> Result<usize, Problem> {
        let mut read = 0;
        // SAFETY: The buffer is alive and its length is passed.
        let done = unsafe {
            WinHttpReadData(
                self.request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
            )
        };
        (done != 0).then_some(read as usize).ok_or_else(failure)
    }
}

/// Asks for an address and follows redirects that the source allows. Returns whether the
/// server continues at `from`.
fn open(source: &Source, url: &Url, from: u64) -> Result<(Answer, bool), Problem> {
    let mut url = url.clone();
    for _ in 0..=MAX_REDIRECTS {
        if !source.allows(&url) {
            return Err(Problem::Elsewhere);
        }
        let answer = Answer::to(&url, from)?;
        match answer.status()? {
            200 => return Ok((answer, false)),
            206 if from > 0 => {
                let range = answer.header(WINHTTP_QUERY_CONTENT_RANGE);
                let continues = range.is_some_and(|r| r.starts_with(&format!("bytes {from}-")));
                return if continues {
                    Ok((answer, true))
                } else {
                    Err(Problem::Server(206))
                };
            }
            301 | 302 | 303 | 307 | 308 => {
                let to = answer.header(WINHTTP_QUERY_LOCATION);
                url = to
                    .and_then(|to| url.join(&to).ok())
                    .ok_or(Problem::Elsewhere)?;
            }
            status => return Err(Problem::Server(status)),
        }
    }
    Err(Problem::Elsewhere)
}

fn go_on(stop: &AtomicBool) -> Result<(), Problem> {
    (!stop.load(Ordering::Acquire))
        .then_some(())
        .ok_or(Problem::Stopped)
}

/// A small file, at most `limit` bytes.
pub fn get(
    source: &Source,
    url: &Url,
    limit: usize,
    stop: &AtomicBool,
) -> Result<Vec<u8>, Problem> {
    let (answer, _) = open(source, url, 0)?;
    let mut bytes = vec![0; limit + 1];
    let mut used = 0;
    while used < bytes.len() {
        go_on(stop)?;
        match answer.read(&mut bytes[used..])? {
            0 => break,
            n => used += n,
        }
    }
    if used > limit {
        return Err(Problem::Unknown);
    }
    bytes.truncate(used);
    Ok(bytes)
}

fn is_whole(file: &Path, package: &Package) -> bool {
    let read = File::open(file).and_then(sha256_of);
    read.is_ok_and(|(hash, size)| size == package.size && hex(&hash) == package.sha256)
}

/// Downloads a package to a file of its own and compares it. What an interrupted download
/// left is continued, whoever it came from: only the hash of the whole file counts.
pub fn package(
    source: &Source,
    url: &Url,
    package: &Package,
    file: &Path,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<(), Problem> {
    let mut out = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file)?;
    let mut done = out.metadata()?.len();
    if done == package.size && is_whole(file, package) {
        return Ok(());
    }
    if done >= package.size {
        done = 0;
    }
    let (answer, continues) = open(source, url, done)?;
    if !continues {
        done = 0;
    }
    out.set_len(done)?;
    out.seek(SeekFrom::Start(done))?;
    let length = answer.header(WINHTTP_QUERY_CONTENT_LENGTH);
    if length.is_some_and(|l| l.parse() != Ok(package.size - done)) {
        out.set_len(0)?;
        return Err(Problem::Damaged);
    }
    let mut buffer = vec![0; PART];
    loop {
        go_on(stop)?;
        let n = answer.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > package.size {
            out.set_len(0)?;
            return Err(Problem::Damaged);
        }
        out.write_all(&buffer[..n])?;
        progress(done);
    }
    drop(out);
    if done < package.size {
        // The rest comes the next time.
        return Err(Problem::Offline);
    }
    if !is_whole(file, package) {
        fs::remove_file(file)?;
        return Err(Problem::Damaged);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn addresses_are_fixed_and_leave_only_to_the_store_of_github() {
        let github = Source::github();
        assert_eq!(
            github.manifest().as_str(),
            "https://github.com/duckyeu/Ferrum/releases/latest/download/ferrum-stable.json"
        );
        let manifest = crate::manifest::tests::sample("0.2.0");
        assert_eq!(
            github
                .package(Version(0, 2, 0), &manifest.packages[0])
                .as_str(),
            "https://github.com/duckyeu/Ferrum/releases/download/v0.2.0/ferrum-app-abababababababab.pkg"
        );
        for good in [
            github.manifest().as_str(),
            "https://github.com/duckyeu/Ferrum/releases/download/v0.2.0/x",
            "https://release-assets.githubusercontent.com/a/b?sig=c",
            "https://objects.githubusercontent.com/a",
        ] {
            assert!(github.allows(&url(good)), "{good}");
        }
        for bad in [
            "http://github.com/duckyeu/Ferrum/releases/latest/download/x",
            "https://github.com/other/Ferrum/releases/x",
            "https://github.com/duckyeu/Ferrum/releases/../../../other/x",
            "https://github.com/duckyeu/Ferrum/releasesX/x",
            "https://github.com.evil.test/duckyeu/Ferrum/releases/x",
            "https://user@github.com/duckyeu/Ferrum/releases/x",
            "https://github.com:444/duckyeu/Ferrum/releases/x",
            "https://raw.githubusercontent.com/duckyeu/Ferrum/main/x",
            "https://objects.githubusercontent.com.evil.test/x",
            "http://objects.githubusercontent.com/x",
            "http://127.0.0.1/duckyeu/Ferrum/releases/x",
            "file:///C:/x",
        ] {
            assert!(!github.allows(&url(bad)), "{bad}");
        }
        let long = format!("https://objects.githubusercontent.com/{}", "a".repeat(9000));
        assert!(!github.allows(&url(&long)));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_test_server_is_always_on_this_computer() {
        assert!(Source::local("http://127.0.0.1:80/releases").is_some());
        for bad in [
            "http://127.0.0.2/releases",
            "http://localhost/releases",
            "https://127.0.0.1/releases",
            "http://example.test/releases",
        ] {
            assert!(Source::local(bad).is_none());
        }
    }
}
