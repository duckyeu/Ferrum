//! Preferences of the user that every program should follow.
use crate::color::Color;
use std::time::Duration;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

pub fn dark_mode() -> bool {
    let mut value = 1u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: The output buffer has the size that is passed along.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    read.is_ok() && value == 0
}

/// The colours of an active contrast theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contrast {
    pub window: Color,
    pub text: Color,
    pub highlight: Color,
    pub highlight_text: Color,
    pub hot: Color,
    pub gray: Color,
}

pub fn contrast() -> Option<Contrast> {
    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: The structure is live and carries its size.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some((&raw mut info).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    if !info.dwFlags.contains(HCF_HIGHCONTRASTON) {
        return None;
    }
    let color = |index| {
        // SAFETY: Reads a system colour, no preconditions.
        let bgr = unsafe { GetSysColor(index) };
        Color::hex((bgr & 0xff) << 16 | (bgr & 0xff00) | (bgr >> 16) & 0xff)
    };
    Some(Contrast {
        window: color(COLOR_WINDOW),
        text: color(COLOR_WINDOWTEXT),
        highlight: color(COLOR_HIGHLIGHT),
        highlight_text: color(COLOR_HIGHLIGHTTEXT),
        hot: color(COLOR_HOTLIGHT),
        gray: color(COLOR_GRAYTEXT),
    })
}

/// False when the user turned animation effects off.
pub fn animations() -> bool {
    let mut on = BOOL(1);
    // SAFETY: The output is a live BOOL as this query requires.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_err() || on.as_bool()
}

/// The local calendar day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Today {
    /// Sunday is zero.
    pub weekday: usize,
    /// One to 31.
    pub day: u16,
    /// January is one.
    pub month: usize,
}

pub fn today() -> Today {
    // SAFETY: No preconditions.
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Today {
        weekday: now.wDayOfWeek.into(),
        day: now.wDay,
        month: now.wMonth.into(),
    }
}

/// Zero if the caret should not blink.
pub fn caret_blink() -> Duration {
    // SAFETY: No preconditions.
    match unsafe { GetCaretBlinkTime() } {
        0 | u32::MAX => Duration::ZERO,
        ms => Duration::from_millis(ms.into()),
    }
}

/// Scroll distance of one wheel notch in device-independent pixels.
pub fn wheel_step() -> f32 {
    let mut lines = 3u32;
    // SAFETY: The output is a live u32 as this query requires.
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some((&raw mut lines).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    // u32::MAX means a page per notch.
    lines.min(24) as f32 * 100.0 / 3.0
}
