//! Offline renderer probe. The page must execute JS and complete a clean close.
use cef::*;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

static READY: AtomicBool = AtomicBool::new(false);
static FOUND: AtomicBool = AtomicBool::new(false);

wrap_client! {
    struct ProbeClient;
    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(ProbeLife::new())
        }
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(ProbeDisplay::new())
        }
        fn load_handler(&self) -> Option<LoadHandler> { Some(ProbeLoad::new()) }
        fn find_handler(&self) -> Option<FindHandler> { Some(ProbeFind::new()) }
    }
}

wrap_load_handler! {
    struct ProbeLoad;
    impl LoadHandler {
        fn on_load_end(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, _status: i32) {
            if frame.is_some_and(|frame| frame.is_main() != 0)
                && let Some(host) = browser.and_then(|b| b.host()) {
                host.find(Some(&CefString::from("FerrumMarker")), 1, 1, 0);
            }
        }
    }
}

wrap_find_handler! {
    struct ProbeFind;
    impl FindHandler {
        fn on_find_result(&self, _browser: Option<&mut Browser>, _identifier: i32, count: i32,
            _rect: Option<&Rect>, _active: i32, _final_update: i32) {
            if count == 2 { FOUND.store(true, Ordering::Release); }
        }
    }
}

wrap_life_span_handler! {
    struct ProbeLife;
    impl LifeSpanHandler {
        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            quit_message_loop();
        }
    }
}

wrap_display_handler! {
    struct ProbeDisplay;
    impl DisplayHandler {
        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            if title.is_some_and(|title| title.to_string() == "Ferrum-rendered") {
                READY.store(true, Ordering::Release);
                post_delayed_task(ThreadId::UI, Some(&mut CloseProbe::new()), 4500);
            }
        }
    }
}

thread_local! {
    static PAGE: std::cell::RefCell<Option<Browser>> = const { std::cell::RefCell::new(None) };
}

wrap_task! {
    struct CloseProbe;
    impl Task {
        fn execute(&self) {
            if let Some(browser) = PAGE.take()
                && let Some(host) = browser.host() {
                host.close_browser(1);
            }
        }
    }
}

pub(super) fn run() -> i32 {
    // SAFETY: Use a system window class, valid UTF-16 literals, default instance
    // and no custom user data. The parent stays on this thread until CEF closes.
    let parent = unsafe {
        CreateWindowExW(
            0,
            w!("STATIC"),
            w!("Ferrum engine probe"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            0,
            0,
            800,
            600,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if parent.is_null() {
        return 5;
    }
    let info = WindowInfo {
        runtime_style: RuntimeStyle::ALLOY,
        ..Default::default()
    }
    .set_as_child(
        sys::HWND(parent.cast()),
        &Rect {
            x: 0,
            y: 0,
            width: 700,
            height: 500,
        },
    );
    let content = concat!(
        "data:text/html,%3Cscript%3Edocument.title%3D%27Ferrum-rendered%27%3C%2Fscript%3E",
        "%3Cp%3EFerrumMarker%20ferrummarker%20FerrumMarker%3C%2Fp%3E"
    );
    let browser = browser_host_create_browser_sync(
        Some(&info),
        Some(&mut ProbeClient::new()),
        Some(&CefString::from(content)),
        Some(&BrowserSettings::default()),
        None,
        None,
    );
    let result = if let Some(browser) = browser {
        PAGE.set(Some(browser));
        post_delayed_task(ThreadId::UI, Some(&mut CloseProbe::new()), 15000);
        run_message_loop();
        if !READY.load(Ordering::Acquire) {
            7
        } else if !FOUND.load(Ordering::Acquire) {
            10
        } else {
            0
        }
    } else {
        6
    };
    // SAFETY: The hidden parent is owned by this UI thread. The CEF child is
    // gone or creation failed, so teardown cannot preempt a live browser.
    unsafe { DestroyWindow(parent) };
    result
}
