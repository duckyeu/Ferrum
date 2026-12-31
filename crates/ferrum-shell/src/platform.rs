//! Windows theme, contrast and native text control resources.
use crate::scene::Palette;
use ferrum_contract::Theme;
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        Graphics::{Dwm::*, Gdi::*},
        System::Registry::*,
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
    core::w,
};

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16()
        .filter(|v| *v != 0)
        .chain(Some(0))
        .collect()
}

pub fn rgb(value: u32) -> u32 {
    (value & 0x00ff00) | ((value & 0xff0000) >> 16) | ((value & 0xff) << 16)
}

pub fn palette(theme: Theme) -> Palette {
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: Fixed registry path, DWORD-restricted read and size-initialized system structure.
    let high_contrast = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut light).cast(),
            &mut size,
        );
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&raw mut contrast).cast(),
            0,
        ) != 0
            && contrast.dwFlags & HCF_HIGHCONTRASTON != 0
    };
    let dark = match theme {
        Theme::System => light == 0,
        Theme::Dark => true,
        Theme::Light => false,
    };
    let mut c = Palette::theme(dark);
    if high_contrast {
        // SAFETY: GetSysColor returns a COLORREF for each documented color index.
        let system = |index| rgb(unsafe { GetSysColor(index) });
        c.page = system(COLOR_WINDOW);
        c.panel = c.page;
        c.bar = c.page;
        c.field = c.page;
        c.ink = system(COLOR_WINDOWTEXT);
        c.muted = c.ink;
        c.faint = system(COLOR_GRAYTEXT);
        c.line = c.ink;
        c.hover = c.field;
        c.accent = system(COLOR_HOTLIGHT);
        c.tint = c.field;
        c.danger = c.ink;
        c.dark = c.page < c.ink;
    }
    c
}

pub fn caption(hwnd: HWND, c: Palette) {
    for (attr, value) in [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(c.dark)),
        (DWMWA_CAPTION_COLOR, rgb(c.panel)),
        (DWMWA_TEXT_COLOR, rgb(c.ink)),
    ] {
        // SAFETY: All three attributes take a four-byte BOOL/COLORREF. Older
        // versions without caption-color support retain the system caption.
        unsafe {
            DwmSetWindowAttribute(hwnd, attr as u32, (&raw const value).cast(), 4);
        }
    }
}

pub struct EditStyle {
    pub font: HFONT,
    pub brush: HBRUSH,
}

impl EditStyle {
    pub fn new(dpi: u32, colors: Palette) -> Self {
        // SAFETY: Both GDI resources are owned and remain alive as long as
        // assigned to an EDIT. The font family is a valid UTF-16 literal.
        unsafe {
            let font = CreateFontW(
                -((17 * dpi as i32 + 48) / 96),
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                DEFAULT_PITCH as u32,
                w!("Segoe UI"),
            );
            Self {
                font,
                brush: CreateSolidBrush(rgb(colors.field)),
            }
        }
    }

    pub fn assign(&self, hwnd: HWND) {
        // SAFETY: Only called for live EDIT children of our window.
        unsafe {
            SendMessageW(hwnd, WM_SETFONT, self.font as usize, 1);
        }
    }

    pub fn apply(&self, dc: HDC, colors: Palette) -> isize {
        // SAFETY: Paint DC is owned by the EDIT for WM_CTLCOLOREDIT.
        unsafe {
            SetTextColor(dc, rgb(colors.ink));
            SetBkColor(dc, rgb(colors.field));
        }
        self.brush as isize
    }
}

impl Drop for EditStyle {
    fn drop(&mut self) {
        // SAFETY: The children now use replacement resources or have been destroyed.
        unsafe {
            DeleteObject(self.font);
            DeleteObject(self.brush);
        }
    }
}

pub fn edit_text(hwnd: HWND) -> String {
    // SAFETY: The live edit is on this thread. Count is in UTF-16 code units.
    unsafe {
        let n = GetWindowTextLengthW(hwnd).clamp(0, 8192) + 1;
        let mut buf = vec![0u16; n as usize];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), n);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

pub fn set_text(hwnd: HWND, text: &str) {
    let buf = wide(text);
    // SAFETY: Target window is owned by this UI thread. The text is copied synchronously.
    unsafe {
        SetWindowTextW(hwnd, buf.as_ptr());
    }
}

pub fn keyboard(key: u32) -> Option<ferrum_contract::Command> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    // SAFETY: Reads the calling UI thread's message-queue key state.
    let down = |k: u16| unsafe { GetKeyState(k as i32) < 0 };
    ferrum_contract::shortcut(key, down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU))
}

pub fn cursor() -> (i32, i32) {
    let mut pt = windows_sys::Win32::Foundation::POINT::default();
    // SAFETY: A valid output POINT is provided.
    unsafe {
        GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

pub fn prompt(hwnd: HWND, body: &str) -> bool {
    let body = wide(body);
    // SAFETY: Owner is on this thread and the text buffer remains live.
    unsafe {
        MessageBoxW(
            hwnd,
            body.as_ptr(),
            w!("Ferrum"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }
}

pub fn popup(
    hwnd: HWND,
    position: (i32, i32),
    items: &[Option<(&str, ferrum_contract::Command)>],
) -> Option<ferrum_contract::Command> {
    // SAFETY: The HMENU is private to this function. AppendMenu copies each
    // label. TPM_RETURNCMD returns an index, never untrusted message data.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for (i, item) in items.iter().enumerate() {
            if let Some((title, _)) = item {
                AppendMenuW(menu, MF_STRING, i + 1, wide(title).as_ptr());
            } else {
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
            }
        }
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            position.0,
            position.1,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        let index = usize::try_from(choice).ok()?.checked_sub(1)?;
        items.get(index)?.as_ref().map(|(_, cmd)| cmd.clone())
    }
}
