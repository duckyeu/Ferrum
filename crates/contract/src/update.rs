//! What the interface shows about updates of Ferrum itself.

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Update {
    /// Version of Chromium.
    pub engine: String,
    pub state: UpdateState,
    /// Whether Ferrum looks by itself. It belongs to the installation, not to a profile.
    pub automatic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateState {
    /// Started from a folder that nobody installed. Such a copy never changes itself.
    #[default]
    NotInstalled,
    /// Built without a key, so it could not tell a real update from a false one.
    NoKey,
    /// Private windows neither look nor download.
    Private,
    /// Nobody asked yet.
    Unknown,
    Checking,
    Current,
    Downloading {
        version: String,
        percent: u8,
    },
    Preparing(String),
    /// The connection is billed by the amount of data.
    Waiting,
    /// This version starts next.
    Ready(String),
    /// Why, in a sentence.
    Failed(String),
}

impl Update {
    /// Whether the user can ask for a check now.
    pub fn can_check(&self) -> bool {
        use UpdateState::*;
        matches!(
            self.state,
            Unknown | Current | Waiting | Failed(_)
        )
    }

    /// Whether this copy can be updated at all.
    pub fn is_possible(&self) -> bool {
        use UpdateState::*;
        !matches!(self.state, NotInstalled | NoKey | Private)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateAction {
    Check,
    Automatic(bool),
    /// Closes this window and opens it again with the new version and the same tabs.
    Restart,
}
