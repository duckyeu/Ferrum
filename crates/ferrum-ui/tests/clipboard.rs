//! Secrets on a real clipboard. Every window station has its own, and this process moves
//! to a new one first, so the clipboard of whoever runs the tests is never touched.
#![cfg(windows)]
use ferrum_ui::color::Color;
use ferrum_ui::element::Ui;
use ferrum_ui::geom::size;
use ferrum_ui::runtime::{App, Cx};
use ferrum_ui::win::{Appearance, Options, Window, w};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::StationsAndDesktops::*;
use windows::core::PCWSTR;

struct Empty;

impl App for Empty {
    type Msg = ();
    fn view(&mut self, _: &mut Ui<()>) {}
    fn update(&mut self, (): (), _: &mut Cx<()>) {}
}

/// Returns whether this thread is somewhere else now.
fn leave_the_station() -> bool {
    const ALL: u32 = 0x37f;
    const DESKTOP: u32 = 0x1ff;
    // SAFETY: Plain calls. The handles stay open until the process ends.
    unsafe {
        let before = GetProcessWindowStation().unwrap();
        let station = CreateWindowStationW(PCWSTR::null(), 0, ALL, None).unwrap();
        SetProcessWindowStation(station).unwrap();
        let none = DESKTOP_CONTROL_FLAGS(0);
        let name = w!("FerrumTest-clipboard");
        let desktop = CreateDesktopW(name, PCWSTR::null(), None, none, DESKTOP, None).unwrap();
        SetThreadDesktop(desktop).unwrap();
        GetProcessWindowStation().unwrap() != before
    }
}

fn window() -> Window<Empty> {
    let options = Options {
        class: w!("Ferrum.TestClipboard"),
        title: "Clipboard test".into(),
        appearance: Appearance {
            dark: true,
            background: Color::hex(0x202124),
        },
        size: size(300.0, 200.0),
        min: size(300.0, 200.0),
        at: Some((0, 0)),
        private: false,
    };
    Window::create(Empty, options).unwrap()
}

/// The value of a format as text, or `None` without it.
fn read(format: u32) -> Option<Vec<u16>> {
    // SAFETY: The block belongs to the open clipboard and is copied before it closes.
    unsafe {
        OpenClipboard(None).unwrap();
        let units = GetClipboardData(format).ok().map(|data| {
            let block = HGLOBAL(data.0);
            let source = GlobalLock(block).cast::<u16>();
            let units = std::slice::from_raw_parts(source, GlobalSize(block) / 2).to_vec();
            let _ = GlobalUnlock(block);
            units
        });
        CloseClipboard().unwrap();
        units
    }
}

fn text() -> Option<String> {
    const UNICODE: u32 = 13;
    let units = read(UNICODE)?;
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    Some(String::from_utf16(&units[..end]).unwrap())
}

#[test]
fn a_secret_is_marked_and_only_removed_while_it_is_still_there() {
    assert!(leave_the_station(), "this would use the real clipboard");
    let window = window();
    let marks = [
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
        w!("ExcludeClipboardContentFromMonitorProcessing"),
    ]
    // SAFETY: The names are terminated constants.
    .map(|name| unsafe { RegisterClipboardFormatW(name) });

    assert!(window.copy_secret("synthetic \u{17c}", Duration::from_secs(600)));
    assert_eq!(text().as_deref(), Some("synthetic \u{17c}"));
    for mark in marks {
        assert_eq!(read(mark).unwrap()[..2], [0, 0]);
    }
    // Ordinary text of an ordinary window belongs into the history.
    window.copy("ordinary");
    assert_eq!(text().as_deref(), Some("ordinary"));
    assert!(marks.iter().all(|&mark| read(mark).is_none()));

    // The window goes away, and with it the secret.
    assert!(window.copy_secret("synthetic", Duration::from_secs(600)));
    drop(window);
    assert_eq!(text(), None);

    // Somebody else copied something in the meantime, which stays.
    let (first, second) = (self::window(), self::window());
    assert!(first.copy_secret("synthetic", Duration::from_secs(600)));
    second.copy("of someone else");
    drop(first);
    assert_eq!(text().as_deref(), Some("of someone else"));
    // The same for something that this window copied itself.
    assert!(second.copy_secret("synthetic", Duration::from_secs(600)));
    second.copy("mine");
    drop(second);
    assert_eq!(text().as_deref(), Some("mine"));
}
