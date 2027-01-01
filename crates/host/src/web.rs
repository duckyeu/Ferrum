//! Windowed Alloy browser. Each page has a disposable native viewport so the
//! page's close sequence never destroys the application's top-level window.
use crate::shield::Shield;
use crate::{
    asks::Asks,
    client::{PageClient, Target, zoom_percent},
    events::{Events, Key, Notice},
    page::Agent,
};
use cef::*;
use ferrum_contract::Bounds;
use ferrum_core::{find::FindRequests, navigation::WebUrl, tabs::Direction};
use std::ptr::{null, null_mut};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;
use windows_sys::{
    Win32::UI::{
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
        WindowsAndMessaging::*,
    },
    core::w,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Closing {
    Remove,
    Discard,
    /// Like `Discard`, but nobody asked for it. The page stays if it objects.
    Rest,
    Shutdown,
}

pub struct WebView {
    pub shield: Arc<Shield>,
    pub key: Key,
    pub closing: Option<Closing>,
    /// Closing waits for the answer to a question about leaving that was open before.
    waits: bool,
    pub restoring: Option<Instant>,
    viewport: windows_sys::Win32::Foundation::HWND,
    browser: Browser,
    visible: Arc<AtomicBool>,
    find_visible: Arc<AtomicBool>,
    search: Option<(String, bool)>,
    find_requests: Arc<Mutex<FindRequests>>,
    bounds: Option<Bounds>,
    muted: bool,
    quiet: Arc<AtomicBool>,
    agent: Agent,
    retired: Arc<AtomicBool>,
    fullscreen: Arc<AtomicBool>,
    target: Target,
}

/// The window that Chromium draws into, inside the one that CEF made for it.
fn page_window(host: &BrowserHost) -> windows_sys::Win32::Foundation::HWND {
    // SAFETY: The browser is alive, so its window is. Null is fine for every caller.
    unsafe { GetWindow(host.window_handle().0.cast(), GW_CHILD) }
}

impl WebView {
    pub fn create(
        key: Key,
        parent: isize,
        bus: Events,
        bounds: Bounds,
        url: &str,
        restore: bool,
    ) -> Option<Self> {
        let start = restore.then(Instant::now);
        let width = bounds.width.max(1);
        let height = bounds.height.max(1);
        // SAFETY: Parent is the live native shell on this UI thread. STATIC
        // belongs to Windows and holds no application data or borrowed pointers.
        let viewport = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                w!("Web content"),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                bounds.x,
                bounds.y,
                width,
                height,
                parent as _,
                null_mut(),
                null_mut(),
                null(),
            )
        };
        if viewport.is_null() {
            return None;
        }
        // SAFETY: The new child is alive. Bars of the shell stay above every page.
        unsafe {
            SetWindowPos(
                viewport,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        let visible = Arc::new(AtomicBool::new(false));
        let find_visible = Arc::new(AtomicBool::new(false));
        let retired = Arc::new(AtomicBool::new(false));
        let fullscreen = Arc::new(AtomicBool::new(false));
        let find_requests = Arc::new(Mutex::new(FindRequests::default()));
        let shield = Arc::new(Shield::default());
        let target = Target {
            key,
            bus,
            visible: visible.clone(),
            find_visible: find_visible.clone(),
            find_requests: find_requests.clone(),
            quiet: Default::default(),
            sending: Default::default(),
            icon_requested: Default::default(),
            navigations: Default::default(),
            forms: Default::default(),
            retired: retired.clone(),
            menu_key: Default::default(),
            fullscreen: fullscreen.clone(),
            shield: shield.clone(),
            asks: Default::default(),
        };
        let quiet = target.quiet.clone();
        let agent = Agent::new(target.clone());
        let info = WindowInfo {
            runtime_style: RuntimeStyle::ALLOY,
            ..Default::default()
        }
        .set_as_child(
            sys::HWND(viewport.cast()),
            &Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
        );
        let Some(browser) = browser_host_create_browser_sync(
            Some(&info),
            Some(&mut PageClient::new(target.clone())),
            Some(&CefString::from(url)),
            Some(&BrowserSettings::default()),
            None,
            None,
        ) else {
            // SAFETY: Browser creation failed. The newly created parent is ours.
            unsafe {
                DestroyWindow(viewport);
            }
            return None;
        };
        Some(Self {
            shield,
            key,
            viewport,
            browser,
            visible,
            find_visible,
            search: None,
            find_requests,
            bounds: None,
            muted: false,
            retired,
            fullscreen,
            target,
            closing: None,
            waits: false,
            restoring: start,
            quiet,
            agent,
        })
    }

    pub fn host(&self) -> Option<BrowserHost> {
        if self.viewport.is_null() || self.browser.is_valid() == 0 {
            None
        } else {
            self.browser.host()
        }
    }

    pub fn asks(&self) -> &Asks {
        &self.target.asks
    }

    /// The user keeps the page with its unsaved changes.
    pub fn stays(&mut self) {
        self.waits = false;
        self.target.send(Notice::CloseCancelled);
    }

    pub fn position(&mut self, bounds: Bounds, show: bool, muted: bool) {
        let Some(host) = self.host() else { return };
        let show = show && bounds.width > 0 && bounds.height > 0;
        if muted != self.muted {
            host.set_audio_muted(i32::from(muted));
            self.muted = host.is_audio_muted() != 0;
        }
        let changed = self.visible.swap(show, Ordering::AcqRel) != show;
        if !show {
            if changed {
                host.set_focus(0);
                // SAFETY: The windows are alive on their creating UI thread.
                unsafe {
                    // Windows would leave the keyboard inside the hidden page.
                    if IsChild(self.viewport, GetFocus()) != 0 {
                        SetFocus(GetParent(self.viewport));
                    }
                    // First its own window, while it still counts as visible. Chromium
                    // does not notice that a window around it goes away.
                    ShowWindow(page_window(&host), SW_HIDE);
                    ShowWindow(self.viewport, SW_HIDE);
                }
            }
            return;
        }
        if self.bounds != Some(bounds) {
            let child = host.window_handle().0.cast();
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            // SAFETY: Both HWNDs are alive and belong to this UI thread. Coordinates
            // are physical pixels relative to the owning client and then viewport.
            unsafe {
                SetWindowPos(
                    self.viewport,
                    null_mut(),
                    bounds.x,
                    bounds.y,
                    bounds.width,
                    bounds.height,
                    flags,
                );
                SetWindowPos(child, null_mut(), 0, 0, bounds.width, bounds.height, flags);
            }
            host.notify_move_or_resize_started();
            self.bounds = Some(bounds);
        }
        if changed {
            // SAFETY: Positioning has completed. Focus is controlled separately.
            unsafe {
                ShowWindow(self.viewport, SW_SHOWNOACTIVATE);
                ShowWindow(page_window(&host), SW_SHOWNOACTIVATE);
            }
        }
    }

    /// Asks what closing the page would lose. The reply carries this number.
    pub fn ask(&mut self) -> Option<i32> {
        let host = self.host()?;
        self.agent.ask(&host)
    }

    pub fn freeze(&mut self, on: bool) -> Option<i32> {
        let host = self.host()?;
        self.agent.freeze(&host, on)
    }

    pub fn scroll(&mut self, to: (i32, i32)) {
        if let Some(host) = self.host() {
            self.agent.scroll(&host, to);
        }
    }

    pub fn collect_garbage(&mut self) {
        if let Some(host) = self.host() {
            self.agent.collect_garbage(&host);
        }
    }

    /// Asks every process of the browser, not only this page, to drop caches.
    pub fn press(&mut self) {
        if let Some(host) = self.host() {
            self.agent.press(&host);
        }
    }

    pub fn has_dev_tools(&self) -> bool {
        self.host().is_some_and(|host| host.has_dev_tools() != 0)
    }

    pub fn is_sending(&self) -> bool {
        self.target.sending.load(Ordering::Acquire) != 0
    }

    pub fn is_shown(&self) -> bool {
        self.visible.load(Ordering::Acquire)
    }

    pub fn focus(&self) {
        if self.visible.load(Ordering::Acquire)
            && let Some(host) = self.host()
        {
            host.set_focus(1);
        }
    }

    pub fn load(&self, url: &WebUrl) {
        if self.host().is_some()
            && let Some(frame) = self.browser.main_frame()
        {
            self.asks().move_on(&self.target);
            frame.load_url(Some(&CefString::from(url.as_str())));
        }
    }

    pub fn travel(&self, direction: Direction) {
        if self.host().is_none() {
            return;
        }
        self.asks().move_on(&self.target);
        match direction {
            Direction::Back => self.browser.go_back(),
            Direction::Forward => self.browser.go_forward(),
        }
    }

    pub fn reload(&self, ignore_cache: bool) {
        if self.host().is_none() {
            return;
        }
        self.asks().move_on(&self.target);
        if ignore_cache {
            self.browser.reload_ignore_cache();
        } else {
            self.browser.reload();
        }
    }

    pub fn stop(&self) {
        if self.host().is_some() {
            self.asks().stop(&self.target);
            self.browser.stop_load();
        }
    }

    pub fn print(&self) {
        if let Some(host) = self.host() {
            host.print();
        }
    }

    pub fn show_find(&mut self, visible: bool) {
        self.find_visible.store(visible, Ordering::Release);
        if !visible {
            self.stop_find();
        }
    }

    pub fn find(&mut self, text: String, forward: bool, match_case: bool) {
        if text.is_empty() {
            self.stop_find();
            return;
        }
        let request = (text, match_case);
        let next = self.search.as_ref() == Some(&request);
        if !next {
            // Cancel Chromium's pending old session before starting a new one.
            self.stop_find();
        }
        self.search = Some(request);
        self.run_find(forward, next);
    }

    pub fn run_find(&self, forward: bool, next: bool) {
        if let Some((text, match_case)) = &self.search
            && let Some(host) = self.host()
        {
            self.find_requests
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .begin(!next);
            // Chromium recognizes a new session by its text. The last argument asks it to
            // go to a match, which a new search needs as much as the next step.
            host.find(
                Some(&CefString::from(text.as_str())),
                forward.into(),
                (*match_case).into(),
                1,
            );
        }
    }

    pub fn accepts_find_result(&self, generation: u64) -> bool {
        self.find_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .accepts(generation)
    }

    pub fn stop_find(&mut self) {
        if self.search.take().is_some() {
            self.find_requests
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .stop();
            if let Some(host) = self.host() {
                host.stop_finding(1);
            }
        }
    }

    pub fn zoom(&self, delta: i8) -> Option<u16> {
        let host = self.host()?;
        let command = match delta.cmp(&0) {
            std::cmp::Ordering::Less => ZoomCommand::OUT,
            std::cmp::Ordering::Equal => ZoomCommand::RESET,
            std::cmp::Ordering::Greater => ZoomCommand::IN,
        };
        if host.can_zoom(command) != 0 {
            host.zoom(command);
        }
        Some(zoom_percent(&host))
    }

    /// The user leaves a page whose closing waited for that. Returns whether it did.
    pub fn leave(&mut self) -> bool {
        if !std::mem::take(&mut self.waits) {
            return false;
        }
        // What asked first does not happen, and nobody is asked twice.
        self.asks().withdraw(&self.target);
        if let Some(host) = self.host() {
            host.close_browser(1);
        }
        true
    }

    /// Goes on with closing if Chromium took back the question it waited for.
    pub fn go_on(&mut self) {
        if self.waits
            && !self.asks().is_leaving()
            && let Some(host) = self.host()
        {
            self.waits = false;
            host.close_browser(0);
        }
    }

    pub fn request_close(&mut self, reason: Closing) {
        if self.closing == Some(Closing::Rest) && reason != Closing::Rest {
            // The user decided meanwhile. The page is already closing and may ask now.
            self.closing = Some(reason);
            self.quiet.store(false, Ordering::Release);
        }
        if self.closing.is_none()
            && let Some(host) = self.host()
        {
            let asked = self.asks().is_leaving();
            if asked && reason == Closing::Rest {
                return;
            }
            self.closing = Some(reason);
            self.asks().close(&self.target);
            if asked {
                // Chromium would now close the page at once and lose the changes.
                self.waits = true;
                return;
            }
            self.quiet.store(reason == Closing::Rest, Ordering::Release);
            // Let Chromium run beforeunload. The user can cancel even manual discard.
            host.close_browser(0);
        }
    }

    /// Makes the page go away but keeps the browser, because Chromium only reports about
    /// a download while the browser that started it exists.
    pub fn retire(&mut self) {
        self.closing = None;
        self.retired.store(true, Ordering::Release);
        self.position(Bounds::default(), false, true);
        if let Some(frame) = self.browser.main_frame() {
            frame.load_url(Some(&CefString::from("about:blank")));
        }
    }

    /// Opens the developer tools for the page or for a place on it.
    pub fn inspect(&self, at: Option<Point>) {
        if let Some(host) = self.host() {
            crate::tools::show(&host, self.target.clone(), at);
        }
    }

    pub fn toggle_tools(&self) {
        match self.host() {
            Some(host) if host.has_dev_tools() != 0 => host.close_dev_tools(),
            _ => self.inspect(None),
        }
    }

    pub fn leave_fullscreen(&self) {
        if self.fullscreen.swap(false, Ordering::AcqRel)
            && let Some(host) = self.host()
        {
            host.exit_fullscreen(1);
        }
    }

    pub fn download(&self, url: &str) {
        if let Some(host) = self.host() {
            host.start_download(Some(&CefString::from(url)));
        }
    }

    /// Called only after DoClose or after an independently destroyed CEF child.
    pub fn tear_down(&mut self) {
        self.visible.store(false, Ordering::Release);
        let viewport = std::mem::replace(&mut self.viewport, null_mut());
        if !viewport.is_null() {
            // SAFETY: This UI thread owns the parent window exclusively. CEF performs
            // child destruction and will confirm it with OnBeforeClose.
            unsafe {
                DestroyWindow(viewport);
            }
        }
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        self.tear_down();
    }
}
