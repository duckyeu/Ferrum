//! One running browser. Everything here waits for the effect of what it does and
//! panics with a readable message when it does not come.
use crate::Test;
use crate::uia::{Automation, Element};
use ferrum_ui::win::shot::Picture;
use std::cell::Cell;
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, GetExitCodeProcess, INFINITE, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
    WaitForSingleObject,
};
use windows::Win32::UI::Accessibility::{UIA_CONTROLTYPE_ID, UIA_TabItemControlTypeId};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Owned, PCWSTR, w};

const PATIENCE: Duration = Duration::from_secs(12);

thread_local! {
    /// The browser that is tested now, for evidence after a failure.
    static CURRENT: Cell<Option<HWND>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mouse {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

pub const PLAIN: Mods = Mods {
    ctrl: false,
    shift: false,
    alt: false,
};
pub const CTRL: Mods = Mods {
    ctrl: true,
    ..PLAIN
};
pub const SHIFT: Mods = Mods {
    shift: true,
    ..PLAIN
};
pub const ALT: Mods = Mods { alt: true, ..PLAIN };
pub const CTRL_SHIFT: Mods = Mods {
    shift: true,
    ..CTRL
};

/// A browser that this program started, or that a launcher did.
struct Process {
    id: u32,
    handle: Owned<HANDLE>,
}

impl Process {
    #[track_caller]
    fn open(id: u32) -> Self {
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
        // SAFETY: The handle is closed by its owner.
        let handle = unsafe { OpenProcess(rights, false, id).map(|h| Owned::new(h)) };
        Self {
            id,
            handle: handle.expect("the browser is gone"),
        }
    }

    /// The exit code once it ended.
    fn end(&self) -> Option<u32> {
        let mut code = 0;
        // SAFETY: The handle is open and the output is a live local.
        unsafe {
            if WaitForSingleObject(*self.handle, 0) != WAIT_OBJECT_0 {
                return None;
            }
            GetExitCodeProcess(*self.handle, &mut code).ok()?;
        }
        Some(code)
    }
}

/// Starts a program that ends by itself and returns its number. Windows keeps nothing of it
/// that needs a `wait`.
pub fn start(mut command: std::process::Command) -> u32 {
    let process = command.spawn();
    process.expect("the program did not start").id()
}

pub struct Browser {
    process: Process,
    pub window: HWND,
    uia: Automation,
}

/// Waits until something becomes true.
#[track_caller]
pub fn wait(what: &str, condition: impl FnMut() -> bool) {
    assert!(soon(PATIENCE, condition), "timed out: {what}");
}

fn soon(limit: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Like `wait`, but looks every millisecond.
#[track_caller]
pub fn quickly(what: &str, mut condition: impl FnMut() -> bool) {
    let end = Instant::now() + PATIENCE;
    while !condition() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn text_of(read: impl FnOnce(&mut [u16]) -> i32) -> String {
    let mut buffer = [0u16; 1024];
    let length = read(&mut buffer).max(0) as usize;
    String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
}

fn class_of(window: HWND) -> String {
    // SAFETY: The buffer is live and its length is known to the call.
    text_of(|b| unsafe { GetClassNameW(window, b) })
}

/// Text of a control in another process.
fn title_of_control(window: HWND) -> String {
    text_of(|b| {
        let size = WPARAM(b.len());
        let to = LPARAM(b.as_mut_ptr() as isize);
        // SAFETY: The buffer is live and its length is known to the call.
        unsafe { SendMessageW(window, WM_GETTEXT, Some(size), Some(to)) }.0 as i32
    })
}

fn title_of(window: HWND) -> String {
    // SAFETY: As above.
    text_of(|b| unsafe { GetWindowTextW(window, b) })
}

/// A top-level window of a process.
fn window_of(process: u32, class: &str) -> Option<HWND> {
    let class = HSTRING::from(class);
    let mut last = None;
    // SAFETY: Enumerates windows by class without touching them.
    while let Ok(window) = unsafe { FindWindowExW(None, last, &class, PCWSTR::null()) } {
        let mut owner = 0;
        // SAFETY: The output is a live local.
        unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
        if owner == process {
            return Some(window);
        }
        last = Some(window);
    }
    None
}

/// Process and window of every browser on this desktop.
fn browser_windows() -> Vec<(u32, HWND)> {
    windows_named(w!("Ferrum.BrowserWindow"))
}

/// The process that shows a message of Windows on this desktop, whoever started it.
pub fn message_of(limit: Duration) -> Option<u32> {
    let mut found = None;
    soon(limit, || {
        found = windows_named(w!("#32770")).first().map(|w| w.0);
        found.is_some()
    });
    found
}

#[track_caller]
pub fn dismiss_message() {
    for (_, window) in windows_named(w!("#32770")) {
        post(window, WM_CLOSE, 0, 0);
    }
    wait("the end of the message", || {
        windows_named(w!("#32770")).is_empty()
    });
}

/// Visible windows of this class with their processes.
fn windows_named(class: PCWSTR) -> Vec<(u32, HWND)> {
    let (mut found, mut last) = (Vec::new(), None);
    // SAFETY: Plain queries of windows. The output is a live local.
    unsafe {
        while let Ok(next) = FindWindowExW(None, last, class, PCWSTR::null()) {
            let mut owner = 0;
            GetWindowThreadProcessId(next, Some(&mut owner));
            if IsWindowVisible(next).as_bool() {
                found.push((owner, next));
            }
            last = Some(next);
        }
    }
    found
}

/// Class and title of everything a process shows.
fn windows_of(process: u32) -> Vec<(HWND, String)> {
    let (mut found, mut last) = (Vec::new(), None);
    // SAFETY: Plain queries of windows. The output is a live local.
    unsafe {
        while let Ok(next) = FindWindowExW(None, last, PCWSTR::null(), PCWSTR::null()) {
            let mut owner = 0;
            GetWindowThreadProcessId(next, Some(&mut owner));
            if owner == process && IsWindowVisible(next).as_bool() {
                found.push((next, format!("{} '{}'", class_of(next), title_of(next))));
            }
            last = Some(next);
        }
    }
    found
}

/// Menus, lists and hints of a browser window.
fn popups(window: HWND) -> Vec<HWND> {
    let (mut found, mut last) = (Vec::new(), None);
    // SAFETY: Plain queries of windows by class and owner.
    unsafe {
        while let Ok(next) = FindWindowExW(None, last, w!("Ferrum.Popup"), PCWSTR::null()) {
            if GetWindow(next, GW_OWNER).is_ok_and(|o| o == window)
                && IsWindowVisible(next).as_bool()
            {
                found.push(next);
            }
            last = Some(next);
        }
    }
    found
}

/// Pictures of a window and of everything that is open above it.
fn save(window: HWND, folder: &Path, name: &str) {
    let all = std::iter::once(window).chain(popups(window));
    for (i, window) in all.enumerate() {
        let part = if i == 0 {
            String::new()
        } else {
            format!("-popup{i}")
        };
        if let Some(picture) = picture(window) {
            let _ = picture.save_png(&folder.join(format!("{name}{part}.png")));
        }
    }
}

fn child_of(window: HWND, class: &str, visible: bool) -> Option<HWND> {
    struct Search<'a> {
        class: &'a str,
        visible: bool,
        found: Option<HWND>,
    }
    unsafe extern "system" fn check(window: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the search below, which outlives the enumeration.
        unsafe {
            let search = &mut *(data.0 as *mut Search);
            if class_of(window) == search.class
                && (!search.visible || IsWindowVisible(window).as_bool())
            {
                search.found = Some(window);
            }
            BOOL::from(search.found.is_none())
        }
    }
    let mut search = Search {
        class,
        visible,
        found: None,
    };
    // SAFETY: The callback only runs during this call.
    let _ = unsafe { EnumChildWindows(Some(window), Some(check), LPARAM((&raw mut search) as _)) };
    search.found
}

fn post(window: HWND, message: u32, wp: usize, lp: isize) {
    // SAFETY: Posts plain values.
    unsafe { PostMessageW(Some(window), message, WPARAM(wp), LPARAM(lp)) }
        .expect("the window is gone");
}

/// Sends input to the thread of a window while it believes that exactly these modifier keys
/// are held and Caps Lock is off. Windows also tells a thread on a private desktop about the keys that the person
/// at the computer holds, when a queue starts and whenever queues are attached or detached.
fn with_modifiers(target: HWND, mods: Mods, send: impl FnOnce()) {
    const SETS: [[VIRTUAL_KEY; 3]; 3] = [
        [VK_CONTROL, VK_LCONTROL, VK_RCONTROL],
        [VK_SHIFT, VK_LSHIFT, VK_RSHIFT],
        [VK_MENU, VK_LMENU, VK_RMENU],
    ];
    // SAFETY: The attachment ends below. The state array has 256 bytes.
    unsafe {
        let (me, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(target, None));
        assert!(AttachThreadInput(me, other, true).as_bool());
        let mut keys = [0u8; 256];
        let _ = GetKeyboardState(&mut keys);
        let before = keys;
        for (on, [both, left, right]) in [mods.ctrl, mods.shift, mods.alt].into_iter().zip(SETS) {
            let state = if on { 0x80 } else { 0 };
            keys[usize::from(both.0)] = state;
            keys[usize::from(left.0)] = state;
            keys[usize::from(right.0)] = 0;
        }
        keys[usize::from(VK_CAPITAL.0)] = 0;
        let _ = SetKeyboardState(&keys);
        send();
        // The thread reads the state while it handles the input.
        std::thread::sleep(Duration::from_millis(120));
        let _ = SetKeyboardState(&before);
        let _ = AttachThreadInput(me, other, false);
    }
}

/// Screenshot and controls of a browser that did not do what a case expected.
pub fn evidence(root: &Path) {
    let Some(window) = CURRENT.get() else { return };
    save(window, root, "failure");
    let mut process = 0;
    // SAFETY: The output is a live local.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    for (i, (other, name)) in windows_of(process).into_iter().enumerate() {
        println!("window {i}: {name}");
        if other != window {
            save(other, root, &format!("window{i}"));
        }
    }
    if let Ok(list) = Automation::new().and_then(|a| a.elements(window)) {
        let lines: Vec<String> = list
            .iter()
            .map(|e| format!("{:?} '{}' #{} {:?}", e.kind, e.name, e.id, e.area))
            .collect();
        let _ = std::fs::write(root.join("failure.txt"), lines.join("\n"));
    }
}

fn picture(window: HWND) -> Option<Picture> {
    // PW_CLIENTONLY | PW_RENDERFULLCONTENT
    const FLAGS: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(3);
    // SAFETY: All objects are created and released here. The pixel buffer has exactly
    // the size that the header describes.
    unsafe {
        let mut area = RECT::default();
        GetClientRect(window, &mut area).ok()?;
        let (width, height) = (area.right.max(1), area.bottom.max(1));
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(memory, bitmap.into());
        let drawn = PrintWindow(window, memory, FLAGS).as_bool();
        SelectObject(memory, old);
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        let rows = GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        (drawn && rows == height).then_some(Picture {
            width: width as u32,
            height: height as u32,
            bgra,
        })
    }
}

impl Browser {
    #[track_caller]
    pub fn start(test: &Test, arguments: &[&str]) -> Self {
        Self::launch(test.command(arguments))
    }

    #[track_caller]
    pub fn launch(mut command: std::process::Command) -> Self {
        let mut process = command.spawn().expect("the browser did not start");
        let id = process.id();
        let mut window = None;
        wait("the browser window", || {
            if let Ok(Some(status)) = process.try_wait() {
                panic!("the browser ended during startup: {status}");
            }
            window = window_of(id, "Ferrum.BrowserWindow")
                // SAFETY: A plain query.
                .filter(|&w| unsafe { IsWindowVisible(w) }.as_bool());
            window.is_some()
        });
        Self::attach(id, window.unwrap_or_default())
    }

    /// The next browser window that appears on this desktop, whoever started it.
    #[track_caller]
    pub fn appears(except: Option<u32>, limit: Duration) -> Self {
        let mut found = None;
        let ok = soon(limit, || {
            found = browser_windows().into_iter().find(|w| Some(w.0) != except);
            found.is_some()
        });
        assert!(ok, "no browser window appeared");
        let (id, window) = found.unwrap_or_default();
        Self::attach(id, window)
    }

    #[track_caller]
    fn attach(id: u32, window: HWND) -> Self {
        CURRENT.set(Some(window));
        let browser = Self {
            process: Process::open(id),
            window,
            uia: Automation::new().expect("no UI Automation"),
        };
        // Any resize repairs the frame, so look at what a person gets at the start.
        let (mut frame, mut inside) = (RECT::default(), [POINT::default()]);
        // SAFETY: The outputs are live locals.
        unsafe {
            let _ = GetWindowRect(window, &mut frame);
            MapWindowPoints(Some(window), None, &mut inside);
        }
        assert_eq!(inside[0].y, frame.top, "Windows draws a second title bar");
        browser.resize(1120, 760);
        browser
    }

    /// Starts without any of the waiting that would hide how long it takes. Returns the
    /// milliseconds until the window is visible, gives a painted picture of itself and shows
    /// a page. The picture needs the thread of the window, which also starts Chromium, so
    /// the first frame can be on the screen long before.
    #[track_caller]
    pub fn start_timed(test: &Test, arguments: &[&str], title: &str) -> (Self, [f64; 3]) {
        let begin = Instant::now();
        let id = start(test.command(arguments));
        let mut window = HWND::default();
        let mut at = [0.0; 3];
        let elapsed = || begin.elapsed().as_secs_f64() * 1000.0;
        quickly("the window", || {
            // SAFETY: A plain query.
            let seen = window_of(id, "Ferrum.BrowserWindow")
                .filter(|&w| unsafe { IsWindowVisible(w) }.as_bool());
            window = seen.unwrap_or_default();
            seen.is_some()
        });
        at[0] = elapsed();
        CURRENT.set(Some(window));
        quickly("the first paint", || {
            picture(window).is_some_and(|p| {
                let first = p.bgra.first_chunk::<4>();
                let other = |c: &&[u8; 4]| Some(*c) != first;
                p.bgra.as_chunks::<4>().0.iter().filter(other).count() > 2000
            })
        });
        at[1] = elapsed();
        quickly("the first page", || title_of(window).starts_with(title));
        at[2] = elapsed();
        let uia = Automation::new().expect("no UI Automation");
        let browser = Self {
            process: Process::open(id),
            window,
            uia,
        };
        (browser, at)
    }

    /// Milliseconds from Ctrl and a digit until another page window is the visible one, and
    /// until the page itself was `seen` to draw.
    #[track_caller]
    pub fn switch_timed(&self, digit: u16, seen: impl Fn() -> bool) -> (f64, Option<f64>) {
        let before = self.page_window("CefBrowserWindow", true);
        let mut took = (0.0, None);
        let begin = Instant::now();
        let elapsed = || begin.elapsed().as_secs_f64() * 1000.0;
        self.key_then(VIRTUAL_KEY(VK_0.0 + digit), CTRL, || {
            quickly("the other page", || {
                let now = self.page_window("CefBrowserWindow", true);
                now.is_some() && now != before
            });
            took.0 = elapsed();
            while took.1.is_none() && elapsed() < 400.0 {
                took.1 = seen().then(elapsed);
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        took
    }

    /// Types an address without UI Automation, which would make Chromium build an
    /// accessibility tree for every page and change what is measured. Returns the
    /// milliseconds from Enter to the title.
    #[track_caller]
    pub fn type_address(&self, address: &str, title: &str) -> f64 {
        self.key(VK_L, CTRL);
        // The window ignores characters after a shortcut until another key is pressed.
        self.key(VK_F24, PLAIN);
        for unit in address.encode_utf16() {
            post(self.window, WM_CHAR, unit.into(), 1);
        }
        let mut took = 0.0;
        let begin = Instant::now();
        self.key_then(VK_RETURN, PLAIN, || {
            quickly(title, || self.title().starts_with(title));
            took = begin.elapsed().as_secs_f64() * 1000.0;
        });
        took
    }

    pub fn id(&self) -> u32 {
        self.process.id
    }

    pub fn has_ended(&mut self) -> bool {
        self.process.end().is_some()
    }

    /// Closes the window and expects a clean end.
    #[track_caller]
    pub fn stop(mut self) {
        self.close();
        self.wait_end();
    }

    /// Ends the browser without a chance to clean up.
    #[track_caller]
    pub fn crash(self) {
        // SAFETY: The handle is open and has this right.
        unsafe {
            TerminateProcess(*self.process.handle, 1).expect("the browser did not end");
            WaitForSingleObject(*self.process.handle, INFINITE);
        }
        CURRENT.set(None);
        // Its helpers hold files of the profile until they notice.
        std::thread::sleep(Duration::from_millis(1500));
    }

    pub fn close(&self) {
        post(self.window, WM_CLOSE, 0, 0);
    }

    #[track_caller]
    pub fn wait_end(&mut self) {
        let mut status = None;
        wait("the end of the browser", || {
            status = self.process.end();
            status.is_some()
        });
        CURRENT.set(None);
        let status = status.unwrap_or_default();
        assert_eq!(status, 0, "the browser ended with an error");
    }

    // The window

    pub fn scale(&self) -> f64 {
        // SAFETY: A plain query.
        f64::from(unsafe { GetDpiForWindow(self.window) }) / 96.0
    }

    pub fn resize(&self, width: i32, height: i32) {
        let px = |v: i32| (f64::from(v) * self.scale()) as i32;
        // SAFETY: Moves the test's own window without activating it.
        unsafe {
            SetWindowPos(
                self.window,
                None,
                40,
                40,
                px(width),
                px(height),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .expect("the window cannot be moved");
    }

    pub fn maximize(&self) {
        // SAFETY: Changes the test's own window.
        let _ = unsafe { ShowWindow(self.window, SW_MAXIMIZE) };
        wait("a maximized window", || self.is_maximized());
    }

    pub fn is_maximized(&self) -> bool {
        // SAFETY: A plain query.
        unsafe { IsZoomed(self.window) }.as_bool()
    }

    /// Left, top, right and bottom on the screen.
    pub fn area(&self) -> [i32; 4] {
        let mut r = RECT::default();
        // SAFETY: The output is a live local.
        let _ = unsafe { GetWindowRect(self.window, &mut r) };
        [r.left, r.top, r.right, r.bottom]
    }

    pub fn monitor(&self) -> [i32; 4] {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: The structure is live and carries its size.
        unsafe {
            let monitor = MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST);
            let _ = GetMonitorInfoW(monitor, &mut info);
        }
        let r = info.rcMonitor;
        [r.left, r.top, r.right, r.bottom]
    }

    pub fn title(&self) -> String {
        title_of(self.window)
    }

    /// Waits for the page with this title in the selected tab.
    #[track_caller]
    pub fn wait_page(&self, title: &str) {
        let start = format!("{title}  ");
        let found = soon(PATIENCE, || self.title().starts_with(&start));
        assert!(
            found,
            "timed out: the page '{title}', the window shows '{}'",
            self.title()
        );
    }

    /// The window with the developer tools.
    pub fn tools(&self) -> Option<HWND> {
        window_of(self.id(), "Ferrum.Tools")
    }

    /// False while the window is still one colour.
    pub fn saves_picture_of(&self, window: HWND, folder: &Path, name: &str) -> bool {
        let Some(picture) = picture(window) else {
            return false;
        };
        let pixels = picture.bgra.as_chunks::<4>().0;
        let _ = picture.save_png(&folder.join(format!("{name}.png")));
        pixels.iter().any(|p| p != &pixels[0])
    }

    pub fn is_in(&self, inner: HWND, outer: Option<HWND>) -> bool {
        // SAFETY: Compares two window handles.
        outer.is_some_and(|o| inner == o || unsafe { IsChild(o, inner) }.as_bool())
    }

    /// Number of windows that people can see.
    pub fn windows(&self) -> usize {
        windows_of(self.id()).len()
    }

    /// A Chromium window inside this one.
    pub fn page_window(&self, class: &str, visible: bool) -> Option<HWND> {
        child_of(self.window, class, visible)
    }

    pub fn has_page(&self, visible: bool) -> bool {
        self.page_window("CefBrowserWindow", visible).is_some()
    }

    /// Place of the visible page in the client area, in device-independent pixels.
    pub fn page_area(&self) -> Option<[f64; 4]> {
        let page = self.page_window("CefBrowserWindow", true)?;
        let mut area = RECT::default();
        // SAFETY: The output is a live local. A rectangle is two points.
        unsafe {
            GetWindowRect(page, &mut area).ok()?;
            let points = std::slice::from_raw_parts_mut((&raw mut area).cast::<POINT>(), 2);
            MapWindowPoints(None, Some(self.window), points);
        }
        let s = self.scale();
        Some([
            f64::from(area.left) / s,
            f64::from(area.top) / s,
            f64::from(area.right - area.left) / s,
            f64::from(area.bottom - area.top) / s,
        ])
    }

    pub fn capture(&self, folder: &Path, name: &str) {
        save(self.window, folder, name);
    }

    /// Whether a point of the screen has the background colour of the test pages.
    pub fn shows_page(&self, x: i32, y: i32) -> bool {
        let mut at = POINT { x, y };
        // SAFETY: Converts one live point.
        let _ = unsafe { ScreenToClient(self.window, &mut at) };
        let picture = picture(self.window).expect("the window did not paint");
        let start = (at.y as usize * picture.width as usize + at.x as usize) * 4;
        picture.bgra[start..start + 3]
            .iter()
            .zip(crate::site::BACKGROUND)
            .all(|(&seen, page)| seen.abs_diff(page) <= 2)
    }

    // Controls

    pub fn elements(&self) -> Vec<Element> {
        let mut list = Vec::new();
        // Controls can vanish while they are read.
        soon(Duration::from_secs(3), || {
            match self.uia.elements(self.window) {
                Ok(found) => list = found,
                Err(_) => return false,
            }
            true
        });
        list
    }

    pub fn find(&self, id: &str) -> Option<Element> {
        self.elements().into_iter().find(|e| e.id == id)
    }

    #[track_caller]
    pub fn need(&self, id: &str) -> Element {
        self.need_where(&format!("control '{id}'"), |e| e.id == id)
    }

    #[track_caller]
    pub fn need_named(&self, name: &str) -> Element {
        self.need_where(&format!("control named '{name}'"), |e| e.name == name)
    }

    #[track_caller]
    fn need_where(&self, what: &str, is: impl Fn(&Element) -> bool) -> Element {
        let mut found = None;
        let ok = soon(PATIENCE, || {
            found = self.elements().into_iter().find(&is);
            found.is_some()
        });
        assert!(ok, "the window has no {what}");
        found.unwrap()
    }

    pub fn names(&self, kind: UIA_CONTROLTYPE_ID) -> Vec<String> {
        let list = self.elements().into_iter();
        list.filter(|e| e.kind == kind).map(|e| e.name).collect()
    }

    pub fn tabs(&self) -> Vec<String> {
        self.names(UIA_TabItemControlTypeId)
    }

    #[track_caller]
    pub fn wait_tabs(&self, count: usize) {
        let mut seen = 0;
        let ok = soon(PATIENCE, || {
            seen = self.tabs().len();
            seen == count
        });
        assert!(ok, "there are {seen} tabs instead of {count}");
    }

    /// Waits until the address field shows an address with this end.
    #[track_caller]
    pub fn wait_address(&self, end: &str) {
        wait(&format!("an address that ends with '{end}'"), || {
            self.value("address").ends_with(end)
        });
    }

    #[track_caller]
    pub fn value(&self, id: &str) -> String {
        self.need(id).value().expect("the control has no text")
    }

    // Input

    #[track_caller]
    pub fn click(&self, id: &str) {
        self.press(&self.need(id), Mouse::Left);
    }

    #[track_caller]
    pub fn click_named(&self, name: &str) {
        self.press(&self.need_named(name), Mouse::Left);
    }

    /// Turns a switch on or off. Its label has the same name.
    #[track_caller]
    pub fn flip(&self, name: &str) {
        let is = |e: &Element| e.name == name && e.is_on().is_ok();
        let switch = self.need_where(&format!("switch '{name}'"), is);
        let before = switch.is_on().ok();
        self.press(&switch, Mouse::Left);
        wait("a different state of the switch", || {
            let now = self.elements().into_iter().find(is);
            now.is_some_and(|e| e.is_on().ok() != before)
        });
    }

    #[track_caller]
    pub fn click_switch(&self, name: &str) {
        let what = format!("switch '{name}'");
        let switch = self.need_where(&what, |e| e.name == name && e.is_on().is_ok());
        self.press(&switch, Mouse::Left);
    }

    #[track_caller]
    pub fn click_tab(&self, title: &str, button: Mouse) {
        let tab = self.need_where(&format!("tab '{title}'"), |e| {
            e.kind == UIA_TabItemControlTypeId && e.name == title
        });
        self.press(&tab, button);
    }

    pub fn press(&self, element: &Element, button: Mouse) {
        // Controls slide to their place and closed menus fade out. Positions are published
        // every 120 ms while something moves.
        let mut area = element.area;
        loop {
            std::thread::sleep(Duration::from_millis(140));
            let now = element.place().unwrap_or(area);
            if std::mem::replace(&mut area, now) == now {
                break;
            }
        }
        let at = POINT {
            x: (area.left + area.right) / 2,
            y: (area.top + area.bottom) / 2,
        };
        // Menus and lists are windows of their own.
        let popup = popups(self.window).into_iter().find(|&popup| {
            let mut r = RECT::default();
            // SAFETY: The rectangle is a live local.
            unsafe { GetWindowRect(popup, &mut r).is_ok() && PtInRect(&r, at).as_bool() }
        });
        press_at(popup.unwrap_or(self.window), at, button);
    }

    /// Presses a point of the page, in device-independent pixels.
    #[track_caller]
    pub fn click_page(&self, x: i32, y: i32, button: Mouse) {
        let page = self
            .page_window("Chrome_WidgetWin_1", true)
            .expect("no page is visible");
        let mut area = RECT::default();
        // SAFETY: The output is a live local.
        let _ = unsafe { GetWindowRect(page, &mut area) };
        let px = |v: i32| (f64::from(v) * self.scale()) as i32;
        let at = POINT {
            x: area.left + px(x),
            y: area.top + px(y),
        };
        press_at(page, at, button);
    }

    /// The window of the browser that has the keyboard.
    pub fn focused(&self) -> HWND {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: The structure is live and carries its size.
        unsafe {
            let thread = GetWindowThreadProcessId(self.window, None);
            let _ = GetGUIThreadInfo(thread, &mut info);
        }
        info.hwndFocus
    }

    /// A key goes to whatever has the keyboard, as real ones do. Modifiers are shared
    /// with the browser's thread while this thread is attached to its input.
    pub fn key(&self, code: VIRTUAL_KEY, mods: Mods) {
        self.key_then(code, mods, || ());
    }

    /// Modifiers are held until `then` returns.
    fn key_then(&self, code: VIRTUAL_KEY, mods: Mods, then: impl FnOnce()) {
        let focused = self.focused();
        let target = if focused.is_invalid() {
            self.window
        } else {
            focused
        };
        let alt = if mods.alt { 0x2000_0000 } else { 0 };
        let (down, up) = if mods.alt {
            (WM_SYSKEYDOWN, WM_SYSKEYUP)
        } else {
            (WM_KEYDOWN, WM_KEYUP)
        };
        with_modifiers(target, mods, || {
            post(target, down, code.0.into(), 1 | alt);
            post(target, up, code.0.into(), 0xc000_0001 | alt);
            then();
        });
    }

    /// Replaces the text of a field that gets the keyboard first.
    #[track_caller]
    pub fn write(&self, id: &str, text: &str) {
        let field = self.need(id);
        field.focus().expect("the field did not take the keyboard");
        wait("the keyboard in the shell", || {
            self.focused() == self.window
        });
        self.need(id)
            .set_value(text)
            .expect("the field is read-only");
        wait("the text in the field", || self.value(id) == text);
    }

    pub fn go(&self, address: &str) {
        self.write("address", address);
        self.key(VK_RETURN, PLAIN);
    }

    #[track_caller]
    pub fn open(&self, address: &str, title: &str) {
        self.go(address);
        self.wait_page(title);
    }

    // Dialogs of Windows

    pub fn dialog(&self) -> Option<HWND> {
        window_of(self.id(), "#32770")
    }

    /// Chooses a file in the open or save dialog of Windows. An empty path cancels it.
    #[track_caller]
    pub fn choose_file(&self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        // The name field of the dialog. It appears after the dialog itself.
        let field = |dialog| {
            let mut found = None;
            for class in ["ComboBoxEx32", "ComboBox", "Edit"] {
                found = child_of(found.unwrap_or(dialog), class, true);
                found?;
            }
            found
        };
        // Saving uses another arrangement, without the extended list.
        let plain =
            |dialog| child_of(dialog, "ComboBox", true).and_then(|c| child_of(c, "Edit", true));
        let mut edit = None;
        wait("a file dialog", || {
            edit = self.dialog().and_then(|d| field(d).or_else(|| plain(d)));
            edit.is_some()
        });
        let (dialog, edit) = (self.dialog().unwrap_or_default(), edit.unwrap_or_default());
        let empty = path.as_os_str().is_empty();
        if !empty {
            let text = HSTRING::from(path);
            wait("the file name", || {
                // SAFETY: The text outlives the call, which copies it.
                unsafe {
                    SendMessageW(edit, WM_SETTEXT, None, Some(LPARAM(text.as_ptr() as isize)))
                };
                title_of_control(edit) == path.to_string_lossy()
            });
        }
        let id = if empty { IDCANCEL } else { IDOK };
        // SAFETY: Looks up a button of a live dialog.
        let button = unsafe { GetDlgItem(Some(dialog), id.0) }.expect("no button");
        post(button, BM_CLICK, 0, 0);
        wait("the end of the file dialog", || self.dialog().is_none());
    }

    #[track_caller]
    pub fn answer(&self, button: MESSAGEBOX_RESULT) {
        wait("a question from the browser", || self.dialog().is_some());
        let dialog = self.dialog().unwrap_or_default();
        assert_eq!(title_of(dialog), "Ferrum");
        // SAFETY: Looks up a button of a live dialog.
        let control = unsafe { GetDlgItem(Some(dialog), button.0) }.expect("no such answer");
        post(control, BM_CLICK, 0, 0);
        wait("the end of the question", || self.dialog().is_none());
    }
}

fn press_at(window: HWND, at: POINT, button: Mouse) {
    let mut at = at;
    // SAFETY: Converts one live point.
    let _ = unsafe { ScreenToClient(window, &mut at) };
    let place = (at.y << 16 | (at.x & 0xffff)) as isize;
    let (down, held) = match button {
        Mouse::Left => (WM_LBUTTONDOWN, 1),
        Mouse::Right => (WM_RBUTTONDOWN, 2),
        Mouse::Middle => (WM_MBUTTONDOWN, 16),
    };
    with_modifiers(window, PLAIN, || {
        post(window, WM_MOUSEMOVE, 0, place);
        post(window, down, held, place);
        post(window, down + 1, 0, place);
    });
}
