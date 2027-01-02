//! Updates of an installed Ferrum: who may publish one (`manifest`, `crypto`), what it
//! contains (`package`), where it comes from (`fetch`), and how versions live side by side
//! on the disk (`install`, `setup`). Nothing here knows Chromium or the interface.
//!
//! Neither GitHub nor the connection is trusted. Only what a compiled-in key has signed is
//! read at all, and every file is compared with a hash that comes from there.
#![cfg(windows)]

pub mod crypto;
pub mod fetch;
pub mod install;
mod lzms;
pub mod manifest;
pub mod network;
pub mod package;
pub mod process;
pub mod setup;
pub mod shell;
pub mod source;
pub mod updater;

use std::io::{self, ErrorKind};

pub const PRODUCT: &str = "Ferrum";
pub const CHANNEL: &str = "stable";
pub const PLATFORM: &str = "windows-x64";

/// Why there is no update. Every reason is a sentence that a person can act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Nobody answered, or the connection broke.
    Offline,
    /// The server answered with something else than the file.
    Server(u32),
    /// Sent to a place where Ferrum does not download from, or to somebody who cannot prove
    /// to be GitHub.
    Elsewhere,
    /// No compiled-in key signed this.
    Unsigned,
    /// Signed, but not for this browser or not understood.
    Unknown,
    Expired,
    /// Older than what was seen before.
    Older,
    /// This version did not start here before.
    FailedBefore(String),
    /// Contents differ from what was signed.
    Damaged,
    Full,
    Disk,
    /// Another window is already at work.
    Busy,
    Stopped,
}

impl Problem {
    pub fn text(&self) -> String {
        match self {
            Self::Offline => "GitHub could not be reached. Check your connection.".into(),
            Self::Server(404) => "There is no published update to compare with.".into(),
            Self::Server(code) => format!("GitHub answered with error {code}. Try again later."),
            Self::Elsewhere => "The answer did not safely come from GitHub, so it was not used.".into(),
            Self::Unsigned => {
                "The update is not signed by Ferrum's developers, so it was not used.".into()
            }
            Self::Unknown => "This Ferrum cannot read the update information.".into(),
            Self::Expired => {
                "The update information is too old to be trusted. Check the clock of this computer, or try again later.".into()
            }
            Self::Older => {
                "GitHub offered an older version than it did before, so it was not used.".into()
            }
            Self::FailedBefore(version) => format!(
                "Version {version} did not start here, so Ferrum went back. It waits for a newer version."
            ),
            Self::Damaged => "The download was damaged. Ferrum will fetch it again.".into(),
            Self::Full => "There is not enough free disk space for the update.".into(),
            Self::Disk => "The update could not be saved. Check permissions and your security program.".into(),
            Self::Busy => "Another Ferrum window is already updating.".into(),
            Self::Stopped => "The update was stopped.".into(),
        }
    }
}

impl From<io::Error> for Problem {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::Full,
            ErrorKind::Interrupted => Self::Stopped,
            ErrorKind::InvalidData | ErrorKind::UnexpectedEof => Self::Damaged,
            _ => Self::Disk,
        }
    }
}

pub(crate) fn damaged(what: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, what)
}

/// Seconds since 1970.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A zero at the end, as Windows wants its strings.
pub(crate) fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.as_ref().encode_wide().chain([0]).collect()
}
