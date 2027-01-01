//! Developer tools in a window of their own. Chromium connects them to the page inside
//! the browser process, so no debugging port is ever open.
use crate::client::Target;
use crate::events::{Event, Key, Notice};
use cef::*;
use ferrum_contract::{Command, shortcut};
use ferrum_core::navigation::WebUrl;
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::Once;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

/// The browser of such a window. The application waits for its end before it exits.
pub enum Tools {
    Ready(Key),
    Closed(Key),
}

struct Open {
    key: Key,
    window: Option<isize>,
    browser: Option<Browser>,
    closing: bool,
}

thread_local! {
    /// Windows with tools. Only the UI thread knows them.
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

fn browser_in(window: HWND) -> Option<Browser> {
    OPEN.with_borrow(|all| {
        all.iter()
            .find(|o| o.window == Some(window as isize))?
            .browser
            .clone()
    })
}

fn window_for(key: Key) -> Option<HWND> {
    OPEN.with_borrow(|all| Some(all.iter().find(|o| o.key == key && !o.closing)?.window? as HWND))
}

/// Shows the tools for a page or for a place on it. Chromium itself would open a window
/// of its own kind, which can open further browser windows that Ferrum does not know.
pub fn show(host: &BrowserHost, target: Target, at: Option<Point>) {
    if let Some(window) = window_for(target.key) {
        host.show_dev_tools(None, None, None, at.as_ref());
        // SAFETY: The window is alive while it is in the list.
        unsafe {
            if IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            SetForegroundWindow(window);
        }
        return;
    }
    // The old instance can still be waiting for OnBeforeClose. Do not let
    // its callback destroy a new window for the same tab generation.
    if OPEN.with_borrow(|all| all.iter().any(|o| o.key == target.key)) {
        return;
    }
    let Some(window) = create() else { return };
    OPEN.with_borrow_mut(|all| {
        all.push(Open {
            key: target.key,
            window: Some(window as isize),
            browser: None,
            closing: false,
        });
    });
    let mut area = Default::default();
    // SAFETY: The window was just created, and the output is a live local.
    unsafe { GetClientRect(window, &mut area) };
    let info = WindowInfo {
        runtime_style: RuntimeStyle::ALLOY,
        ..Default::default()
    }
    .set_as_child(
        sys::HWND(window.cast()),
        &Rect {
            x: 0,
            y: 0,
            width: area.right,
            height: area.bottom,
        },
    );
    host.show_dev_tools(
        Some(&info),
        Some(&mut ToolsClient::new(target)),
        Some(&BrowserSettings::default()),
        at.as_ref(),
    );
}

/// Starts to close every window. Returns true if there is none.
pub fn close_all() -> bool {
    let all: Vec<Option<Browser>> = OPEN.with_borrow_mut(|all| {
        all.iter_mut()
            .map(|o| {
                o.closing = true;
                o.browser.clone()
            })
            .collect()
    });
    for host in all.iter().flatten().filter_map(|b| b.host()) {
        host.close_browser(1);
    }
    all.is_empty()
}

/// Removes a window. Chromium has let go of it, or does so when its parent is gone.
pub fn finish(event: Tools) {
    let window = match event {
        Tools::Ready(key) => OPEN.with_borrow_mut(|all| {
            let open = all.iter_mut().find(|o| o.key == key)?;
            open.closing = true;
            open.window.take().map(|handle| handle as HWND)
        }),
        Tools::Closed(key) => OPEN.with_borrow_mut(|all| {
            let index = all.iter().position(|o| o.key == key)?;
            all.swap_remove(index).window.map(|handle| handle as HWND)
        }),
    };
    if let Some(window) = window {
        // SAFETY: The first close notification consumed this thread's HWND.
        // Windows may reuse its numerical value before the next notification.
        unsafe { DestroyWindow(window) };
    }
}

fn create() -> Option<HWND> {
    static CLASS: Once = Once::new();
    const NAME: windows_sys::core::PCWSTR = w!("Ferrum.Tools");
    // SAFETY: The class is registered once with static strings. The procedure only uses
    // the list above, so the window holds no pointers.
    let window = unsafe {
        let module = GetModuleHandleW(null());
        CLASS.call_once(|| {
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: module,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: NAME,
                ..std::mem::zeroed()
            };
            RegisterClassW(&class);
        });
        CreateWindowExW(
            0,
            NAME,
            w!("Developer tools"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1100,
            760,
            null_mut(),
            null_mut(),
            module,
            null(),
        )
    };
    (!window.is_null()).then_some(window)
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let host = || browser_in(window).and_then(|b| b.host());
    match message {
        WM_SIZE => {
            if let Some(host) = host() {
                let (width, height) = ((lp & 0xffff) as i32, (lp >> 16 & 0xffff) as i32);
                let child: HWND = host.window_handle().0.cast();
                // SAFETY: The child belongs to this thread.
                unsafe {
                    SetWindowPos(
                        child,
                        null_mut(),
                        0,
                        0,
                        width,
                        height,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            0
        }
        WM_SETFOCUS => {
            if let Some(host) = host() {
                host.set_focus(1);
            }
            0
        }
        WM_CLOSE => {
            if let Some(host) = host() {
                host.close_browser(0);
            } else {
                OPEN.with_borrow_mut(|all| {
                    if let Some(open) = all.iter_mut().find(|o| o.window == Some(window as isize)) {
                        open.closing = true;
                    }
                });
            }
            0
        }
        WM_NCDESTROY => {
            OPEN.with_borrow_mut(|all| {
                if let Some(open) = all.iter_mut().find(|o| o.window == Some(window as isize)) {
                    open.closing = true;
                    open.window = None;
                }
            });
            // SAFETY: Forward the original Windows message after invalidation.
            unsafe { DefWindowProcW(window, message, wp, lp) }
        }
        // SAFETY: Forwards the arguments that Windows supplied.
        _ => unsafe { DefWindowProcW(window, message, wp, lp) },
    }
}

wrap_client! {
    struct ToolsClient { target: Target }
    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(Lifetime::new(self.target.clone())) }
        fn keyboard_handler(&self) -> Option<KeyboardHandler> { Some(Keys::new()) }
        fn request_handler(&self) -> Option<RequestHandler> { Some(Requests::new(self.target.clone())) }
        fn download_handler(&self) -> Option<DownloadHandler> { Some(crate::downloads::Handler::new(self.target.clone())) }
    }
}

impl Target {
    /// Links in the tools open as tabs of the browser window.
    fn open_from_tools(&self, url: Option<&CefString>) {
        if let Some(url) = url.and_then(|u| WebUrl::parse(&u.to_string())) {
            self.send(Notice::Open(url, false));
        }
    }
}

wrap_life_span_handler! {
    struct Lifetime { target: Target }
    impl LifeSpanHandler {
        fn on_before_popup(
            &self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>, _popup_id: i32,
            url: Option<&CefString>, _target_name: Option<&CefString>, _disposition: WindowOpenDisposition,
            gesture: i32, _features: Option<&PopupFeatures>, _info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>, _settings: Option<&mut BrowserSettings>,
            _extra: Option<&mut Option<DictionaryValue>>, _no_js_access: Option<&mut i32>,
        ) -> i32 {
            if gesture != 0 { self.target.open_from_tools(url); }
            1
        }
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return };
            let closing = OPEN.with_borrow_mut(|all| {
                if let Some(open) = all.iter_mut().find(|o| o.key == self.target.key) {
                    open.browser = Some(browser.clone());
                    return open.closing;
                }
                true
            });
            if let Some(host) = browser.host() {
                if closing { host.close_browser(1); } else { host.set_focus(1); }
            }
        }
        fn do_close(&self, _browser: Option<&mut Browser>) -> i32 {
            self.target.bus.send(Event::Tools(Tools::Ready(self.target.key)));
            1
        }
        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            self.target.bus.send(Event::Tools(Tools::Closed(self.target.key)));
        }
    }
}

/// Shortcuts with a meaning in the tools. Chromium has others for its own windows.
fn is_for_tools(key: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
    let letter = u8::try_from(key).unwrap_or(0);
    match (ctrl, alt) {
        (true, false) if shift => b"CDEFLMOPR".contains(&letter) || !letter.is_ascii_alphabetic(),
        (true, false) => !b"DHJNTUW".contains(&letter) && key != 0x09,
        (false, true) => !matches!(key, 0x24..=0x28 | 0x46 | 0x45 | 0x44),
        (false, false) => !matches!(key, 0x70 | 0x7a),
        (true, true) => true,
    }
}

wrap_keyboard_handler! {
    struct Keys;
    impl KeyboardHandler {
        fn on_pre_key_event(&self, browser: Option<&mut Browser>, event: Option<&KeyEvent>,
            _os: Option<&mut cef::sys::MSG>, _is_shortcut: Option<&mut i32>) -> i32 {
            use cef::sys::cef_event_flags_t as Flag;
            let Some(event) = event.filter(|e| e.type_ == KeyEventType::RAWKEYDOWN) else { return 0 };
            let has = |flag: Flag| event.modifiers & flag.0 as u32 != 0;
            let key = event.windows_key_code as u32;
            let (ctrl, shift, alt) = (has(Flag::EVENTFLAG_CONTROL_DOWN),
                has(Flag::EVENTFLAG_SHIFT_DOWN), has(Flag::EVENTFLAG_ALT_DOWN));
            if matches!(shortcut(key, ctrl, shift, alt), Some(Command::ToggleTools | Command::CloseActive)) {
                if let Some(host) = browser.and_then(|b| b.host()) { host.close_browser(0); }
                return 1;
            }
            i32::from(!is_for_tools(key, ctrl, shift, alt))
        }
    }
}

wrap_request_handler! {
    struct Requests { target: Target }
    impl RequestHandler {
        fn on_before_browse(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>, request: Option<&mut Request>,
            _user_gesture: i32, _is_redirect: i32) -> i32 {
            // The window never shows anything but the tools.
            let url = request.map(|r| CefString::from(&r.url()).to_string()).unwrap_or_default();
            i32::from(!url.starts_with("devtools://devtools/bundled/") && url != "about:blank")
        }
        fn on_open_urlfrom_tab(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            url: Option<&CefString>, _disposition: WindowOpenDisposition, gesture: i32) -> i32 {
            if gesture != 0 { self.target.open_from_tools(url); }
            1
        }
    }
}
