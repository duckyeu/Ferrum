//! Downloads as the shell shows them. Paths stay in the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct DownloadId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DownloadState {
    #[default]
    Running,
    Paused,
    /// Complete, but of a type that can harm the computer. It has no usable name until
    /// the user keeps it.
    Unconfirmed,
    Done,
    Cancelled,
    Failed(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Download {
    pub id: DownloadId,
    /// Name of the file without control characters. The extension is the real one.
    pub name: String,
    /// Host the file came from.
    pub host: String,
    pub state: DownloadState,
    pub received: u64,
    pub total: Option<u64>,
    /// Bytes per second as Chromium estimates them.
    pub speed: u64,
    /// The same request can be made again without repeating a form.
    pub can_retry: bool,
    /// The user saw the result on the downloads page.
    pub seen: bool,
}

impl Download {
    pub fn is_active(&self) -> bool {
        matches!(self.state, DownloadState::Running | DownloadState::Paused)
    }

    /// Between 0 and 1, if the server said how large the file is.
    pub fn part(&self) -> Option<f32> {
        let total = self.total.filter(|&t| t > 0)?;
        Some((self.received as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadAction {
    Pause,
    Resume,
    Cancel,
    Retry,
    /// Keeps a file of a dangerous type.
    Keep,
    /// Deletes a file that was not kept.
    Discard,
    Open,
    ShowInFolder,
    /// Removes the entry from the list. The file stays.
    Remove,
}
