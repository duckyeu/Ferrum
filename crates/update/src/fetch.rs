//! Downloads through WinHTTP: no cookies, no sign-in, nothing that tells this computer from
//! another one. The caller runs on a thread of its own.
use crate::Problem;
use crate::crypto::{hex, sha256_of};
use crate::manifest::Package;
use crate::wide;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use url::{Host, Origin, Url};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

/// The same for everybody.
const AGENT: &str = "Ferrum-Updater";
const MAX_REDIRECTS: usize = 5;
const MAX_ADDRESS: usize = 8 * 1024;
/// Milliseconds to find, reach, ask and hear the server.
const PATIENCE: [i32; 4] = [15_000, 15_000, 15_000, 30_000];
const PART: usize = 128 * 1024;
/// The limits above start again with every byte that arrives. So a small file must be there
/// after this time, and a package must have brought `LEAST` bytes in each such time.
const PACE: Duration = Duration::from_secs(60);
const LEAST: u64 = 64 * 1024;

/// Every address that one kind of download may ask, first or after a redirect. Who downloads
/// decides on this list. Nothing else is ever asked.
#[derive(Clone, Debug)]
pub struct Allowed {
    places: Vec<(Origin, String)>,
    /// How long these servers may take. Only tests have another one.
    pub(crate) pace: Duration,
}

impl Allowed {
    /// Pairs of a host and the folder below which its addresses must lie, which is empty for
    /// the whole host. Only encrypted connections on the usual port.
    pub fn https(places: &[(&str, &str)]) -> Self {
        let origin = |host: &str| Origin::Tuple("https".into(), Host::Domain(host.into()), 443);
        Self {
            places: places
                .iter()
                .map(|(host, folder)| (origin(host), (*folder).to_owned()))
                .collect(),
            pace: PACE,
        }
    }

    /// A server of a test on this computer. Builds for users do not contain this.
    #[cfg(debug_assertions)]
    pub fn local(base: &Url) -> Option<Self> {
        (base.scheme() == "http" && base.host_str() == Some("127.0.0.1")).then(|| Self {
            places: vec![(base.origin(), base.path().to_owned())],
            pace: PACE,
        })
    }

    pub fn has(&self, url: &Url) -> bool {
        url.username().is_empty()
            && url.password().is_none()
            && url.as_str().len() <= MAX_ADDRESS
            && self.places.iter().any(|(origin, folder)| {
                let rest = url.path().strip_prefix(folder.as_str());
                url.origin() == *origin && rest.is_some_and(|rest| rest.starts_with('/'))
            })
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
            // All headers together, which would otherwise have 90 seconds.
            option(
                &request,
                WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT,
                hear as u32,
            )?;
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

    /// What has arrived, without waiting until the buffer is full.
    fn read(&self, buffer: &mut [u8]) -> Result<usize, Problem> {
        let (mut there, mut read) = (0, 0);
        // SAFETY: The output is a live local.
        if unsafe { WinHttpQueryDataAvailable(self.request.0, &mut there) } == 0 {
            return Err(failure());
        }
        let length = buffer.len().min(there as usize);
        if length == 0 {
            return Ok(0);
        }
        // SAFETY: The buffer is alive and has at least this length.
        let done = unsafe {
            WinHttpReadData(
                self.request.0,
                buffer.as_mut_ptr().cast(),
                length as u32,
                &mut read,
            )
        };
        (done != 0).then_some(read as usize).ok_or_else(failure)
    }
}

/// Asks for an address and follows allowed redirects. Returns whether the
/// server continues at `from`.
fn open(allowed: &Allowed, url: &Url, from: u64) -> Result<(Answer, bool), Problem> {
    let mut url = url.clone();
    for _ in 0..=MAX_REDIRECTS {
        if !allowed.has(&url) {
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

pub(crate) fn go_on(stop: &AtomicBool) -> Result<(), Problem> {
    (!stop.load(Ordering::Acquire))
        .then_some(())
        .ok_or(Problem::Stopped)
}

/// A small file, at most `limit` bytes.
pub fn get(
    allowed: &Allowed,
    url: &Url,
    limit: usize,
    stop: &AtomicBool,
) -> Result<Vec<u8>, Problem> {
    let begin = Instant::now();
    let (answer, _) = open(allowed, url, 0)?;
    let mut bytes = vec![0; limit + 1];
    let mut used = 0;
    while used < bytes.len() {
        go_on(stop)?;
        if begin.elapsed() >= allowed.pace {
            return Err(Problem::Offline);
        }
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
    allowed: &Allowed,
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
    let (answer, continues) = open(allowed, url, done)?;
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
    let (mut since, mut before) = (Instant::now(), done);
    loop {
        go_on(stop)?;
        if since.elapsed() >= allowed.pace {
            if done - before < LEAST {
                // What arrived is kept, and the next time continues there.
                return Err(Problem::Offline);
            }
            (since, before) = (Instant::now(), done);
        }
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
