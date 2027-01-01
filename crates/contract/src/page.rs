//! What a web page has under the pointer. Addresses stay in the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Image,
    Video,
    Audio,
}

/// Only true for what can really be done at this place now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageMenu {
    /// Device-independent pixels from the top left corner of the page.
    pub x: i32,
    pub y: i32,
    /// Opened with a key, so the first entry is highlighted.
    pub keyboard: bool,
    /// Something is linked here, and it can be opened and saved.
    pub link: bool,
    pub open_link: bool,
    pub media: Option<Media>,
    pub save_media: bool,
    /// The selected text on one line, shortened.
    pub selection: Option<String>,
    pub editable: bool,
    pub undo: bool,
    pub redo: bool,
    pub cut: bool,
    pub copy: bool,
    pub paste: bool,
    pub select_all: bool,
}

/// What the user chose for the place where the menu was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    OpenLink,
    OpenLinkInBackground,
    CopyLink,
    SaveLink,
    OpenMedia,
    CopyMediaAddress,
    SaveMedia,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PastePlain,
    SelectAll,
    Search,
    Inspect,
}
