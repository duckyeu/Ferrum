//! What the browser keeps about its use, and what it lets sites do.
use serde::{Deserialize, Serialize};

/// Kinds of browsing data that are cleared together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClearData {
    pub history: bool,
    /// Cookies and everything else that sites store.
    pub cookies: bool,
    pub cache: bool,
}

impl ClearData {
    pub fn any(self) -> bool {
        self != Self::default()
    }
}

/// Parts of the shell that have a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    ClearData,
    /// Bring bookmarks and history from another browser.
    Import,
    TabSearch,
}

/// Who learns the names of visited servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SecureDns {
    /// The DNS server of the network, without encryption.
    Off,
    /// The same server, encrypted when it offers that.
    #[default]
    Automatic,
    Cloudflare,
    Quad9,
    /// Uses `Snapshot::dns_template`.
    Custom,
}
