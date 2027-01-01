//! Plain text on the Windows clipboard.
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::core::{PCWSTR, Result, w};
use zeroize::Zeroizing;

pub(crate) struct Clipboard {
    pub hwnd: HWND,
    /// Text of private windows stays out of the clipboard history and the cloud.
    pub private: bool,
    /// The last text that this window copied is a secret.
    pub secret: bool,
}

const NO_HISTORY: [PCWSTR; 2] = [
    w!("CanIncludeInClipboardHistory"),
    w!("CanUploadToCloudClipboard"),
];
/// Programs that watch the clipboard leave its content alone.
const NO_MONITORS: PCWSTR = w!("ExcludeClipboardContentFromMonitorProcessing");

/// Marks the content with a format whose value is zero. The clipboard has to be open.
fn mark(name: PCWSTR) -> Result<()> {
    // SAFETY: The name is a terminated constant.
    let format = unsafe { RegisterClipboardFormatW(name) };
    if format == 0 {
        return Err(windows::core::Error::from_thread());
    }
    put(format, &[0, 0])
}

/// The clipboard has to be open. A secret is only put on it after all marks.
fn put_secret(units: &[u16]) -> Result<()> {
    for name in NO_HISTORY.into_iter().chain([NO_MONITORS]) {
        mark(name)?;
    }
    put(CF_UNICODETEXT.0.into(), units)
}

struct Open;

impl Open {
    fn new(hwnd: HWND) -> Option<Self> {
        // Another program can hold the clipboard for a moment.
        for _ in 0..5 {
            // SAFETY: The window belongs to this thread. Drop closes the clipboard.
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                return Some(Self);
            }
            std::thread::yield_now();
        }
        None
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: Only constructed after a successful OpenClipboard.
        let _ = unsafe { CloseClipboard() };
    }
}

fn put(format: u32, data: &[u16]) -> Result<()> {
    // SAFETY: The block is large enough for the slice. Ownership passes to Windows only
    // if SetClipboardData succeeds, otherwise it is freed here.
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, size_of_val(data))?;
        let target = GlobalLock(block).cast::<u16>();
        if target.is_null() {
            let _ = GlobalFree(Some(block));
            return Err(windows::core::Error::from_thread());
        }
        target.copy_from_nonoverlapping(data.as_ptr(), data.len());
        let _ = GlobalUnlock(block);
        SetClipboardData(format, Some(HANDLE(block.0))).inspect_err(|_| {
            let _ = GlobalFree(Some(block));
        })?;
    }
    Ok(())
}

impl crate::runtime::Clipboard for Clipboard {
    fn attach(&mut self, hwnd: isize) {
        self.hwnd = HWND(hwnd as _);
    }

    fn read(&mut self) -> Option<String> {
        let _open = Open::new(self.hwnd)?;
        // SAFETY: The handle is valid while the clipboard is open. GlobalSize bounds the
        // read, so text without a terminator is safe too.
        unsafe {
            let block = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0.into()).ok()?.0);
            let source = GlobalLock(block).cast::<u16>();
            if source.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(source, GlobalSize(block) / 2);
            let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            let text = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(block);
            Some(text)
        }
    }

    fn write(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let Some(_open) = Open::new(self.hwnd) else {
            return;
        };
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        // SAFETY: The clipboard is open and belongs to this window until the drop.
        unsafe {
            if EmptyClipboard().is_err() || put(CF_UNICODETEXT.0.into(), &units).is_err() {
                return;
            }
        }
        self.secret = false;
        if self.private {
            for name in NO_HISTORY {
                let _ = mark(name);
            }
        }
    }

    fn write_secret(&mut self, text: &str) -> bool {
        let Some(_open) = Open::new(self.hwnd) else {
            return false;
        };
        let mut units = Zeroizing::new(Vec::with_capacity(text.len() + 1));
        units.extend(text.encode_utf16().chain([0]));
        // SAFETY: The clipboard is open.
        if unsafe { EmptyClipboard() }.is_err() {
            return false;
        }
        self.secret = true;
        if put_secret(&units).is_err() {
            // SAFETY: The clipboard is still open. Half of the marks is not enough.
            let _ = unsafe { EmptyClipboard() };
            self.secret = false;
        }
        self.secret
    }

    fn forget_secret(&mut self) -> bool {
        if !self.secret {
            return true;
        }
        let Some(_open) = Open::new(self.hwnd) else {
            return false;
        };
        // Nobody can copy in between, because the clipboard is open.
        // SAFETY: Both calls only concern the open clipboard.
        let gone =
            unsafe { GetClipboardOwner().ok() != Some(self.hwnd) || EmptyClipboard().is_ok() };
        self.secret = !gone;
        gone
    }
}
