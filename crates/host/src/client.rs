//! CEF callback adapters. The only CEF references that cross the event queue are
//! answers, which stay on the UI thread.
use crate::events::{Event, Events, Key, Notice};
use crate::shield::{self, Filter, Shield};
use cef::*;
use ferrum_contract::{Command, shortcut};
use ferrum_core::find::FindRequests;
use ferrum_core::navigation::{WebUrl, clean_title};
use ferrum_core::visits::{Failure, HistoryPosition, Navigations, VisibleEntry};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};
use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};

#[derive(Clone)]
pub struct Target {
    pub key: Key,
    pub bus: Events,
    pub parent: isize,
    pub visible: Arc<AtomicBool>,
    pub find_visible: Arc<AtomicBool>,
    pub find_requests: Arc<Mutex<FindRequests>>,
    /// The browser closes this page on its own. It must not ask the user anything.
    pub quiet: Arc<AtomicBool>,
    /// Requests with a body, such as uploads, that the page has not finished.
    pub sending: Arc<AtomicUsize>,
    pub icon_requested: Arc<AtomicU64>,
    pub navigations: Arc<Mutex<Navigations>>,
    /// Addresses of downloads that answered a form.
    pub forms: Arc<Mutex<Vec<String>>>,
    /// The tab is gone. Only its downloads keep the browser alive, on an empty page.
    pub retired: Arc<AtomicBool>,
    /// The next page menu was asked for with a key.
    pub menu_key: Arc<AtomicBool>,
    /// The page fills the screen, and Escape ends that before the page can see the key.
    pub fullscreen: Arc<AtomicBool>,
    pub shield: Arc<Shield>,
}

impl Target {
    pub fn send(&self, notice: Notice) {
        self.bus.send(Event::Engine(self.key, notice));
    }

    fn visits(&self) -> MutexGuard<'_, Navigations> {
        self.navigations.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn new_page(
        &self,
        target: Option<&CefString>,
        disposition: WindowOpenDisposition,
        gesture: i32,
    ) {
        if gesture != 0
            && let Some(url) = target.and_then(|s| WebUrl::parse(&s.to_string()))
        {
            self.send(Notice::Open(
                url,
                disposition == WindowOpenDisposition::NEW_BACKGROUND_TAB,
            ));
        } else {
            self.send(Notice::Status(
                "Ferrum blocked a popup or an unsupported address.",
            ));
        }
    }
}

// CEF calls the visitor synchronously on the UI thread in the pinned build.
// Snapshot the current committed entry, never a speculative visible address.
// If a future runtime supplies no snapshot the request remains unverified.
wrap_navigation_entry_visitor! {
    struct CurrentEntry { output: Arc<Mutex<Option<VisibleEntry>>> }
    impl NavigationEntryVisitor {
        fn visit(&self, entry: Option<&mut NavigationEntry>, current: i32, index: i32, total: i32) -> i32 {
            if current != 0 && index >= 0 && index < total
                && let Some(entry) = entry.filter(|item| item.is_valid() != 0)
                && let Some(url) = WebUrl::parse(&CefString::from(&entry.url()).to_string()) {
                let snapshot = VisibleEntry {
                    url,
                    original: WebUrl::parse(&CefString::from(&entry.original_url()).to_string()),
                    has_post: entry.has_post_data() != 0,
                    position: Some(HistoryPosition { index: index as usize, total: total as usize }),
                };
                *self.output.lock().unwrap_or_else(|e| e.into_inner()) = Some(snapshot);
            }
            0
        }
    }
}

fn current_entry(browser: Option<&Browser>) -> Option<VisibleEntry> {
    let host = browser?.host()?;
    let result = Arc::new(Mutex::new(None));
    host.navigation_entries(Some(&mut CurrentEntry::new(result.clone())), 1);
    result.lock().unwrap_or_else(|e| e.into_inner()).take()
}

wrap_client! {
    pub struct PageClient { target: Target }
    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(Lifetime::new(self.target.clone())) }
        fn display_handler(&self) -> Option<DisplayHandler> { Some(Display::new(self.target.clone())) }
        fn find_handler(&self) -> Option<FindHandler> { Some(Find::new(self.target.clone())) }
        fn load_handler(&self) -> Option<LoadHandler> { Some(Loading::new(self.target.clone())) }
        fn keyboard_handler(&self) -> Option<KeyboardHandler> { Some(Keyboard::new(self.target.clone())) }
        fn request_handler(&self) -> Option<RequestHandler> {
            let filter = Filter::new(self.target.clone());
            Some(Requests::new(self.target.clone(), filter))
        }
        fn permission_handler(&self) -> Option<PermissionHandler> { Some(Permissions::new(self.target.clone())) }
        fn focus_handler(&self) -> Option<FocusHandler> { Some(Focus::new(self.target.clone())) }
        fn jsdialog_handler(&self) -> Option<JsdialogHandler> { Some(Dialogs::new(self.target.clone())) }
        fn audio_handler(&self) -> Option<AudioHandler> { Some(Audio::new(self.target.clone())) }
        fn on_process_message_received(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>,
            _source: ProcessId, message: Option<&mut ProcessMessage>) -> i32 {
            crate::renderer::read(frame, message).map_or(0, |notice| {
                self.target.send(notice);
                1
            })
        }
        fn context_menu_handler(&self) -> Option<ContextMenuHandler> { Some(crate::context::Handler::new(self.target.clone())) }
        fn download_handler(&self) -> Option<DownloadHandler> { Some(crate::downloads::Handler::new(self.target.clone())) }
    }
}

// CEF asks for capture parameters whenever a page becomes audible. Refusing them leaves
// playback alone and tells us just that.
wrap_audio_handler! {
    struct Audio { target: Target }
    impl AudioHandler {
        fn audio_parameters(&self, _browser: Option<&mut Browser>, _params: Option<&mut AudioParameters>) -> i32 {
            self.target.send(Notice::Audible);
            0
        }
    }
}

wrap_life_span_handler! {
    struct Lifetime { target: Target }
    impl LifeSpanHandler {
        fn on_before_popup(
            &self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>, _popup_id: i32,
            url: Option<&CefString>, _target_name: Option<&CefString>, disposition: WindowOpenDisposition,
            gesture: i32, _features: Option<&PopupFeatures>, _info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>, _settings: Option<&mut BrowserSettings>,
            _extra: Option<&mut Option<DictionaryValue>>, _no_js_access: Option<&mut i32>,
        ) -> i32 {
            self.target.new_page(url, disposition, gesture);
            1 // Only the controller may create child browsers.
        }

        fn do_close(&self, _browser: Option<&mut Browser>) -> i32 {
            // Prevent CEF from sending WM_CLOSE to the whole tabbed window.
            // The controller tears down only this tab's viewport on the next task.
            self.target.send(Notice::ReadyToClose);
            1
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            self.target.send(Notice::Closed);
        }
    }
}

wrap_display_handler! {
    struct Display { target: Target }
    impl DisplayHandler {
        fn on_address_change(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if let Some(frame) = frame.filter(|f| f.is_main() != 0)
                && let Some(url) = url.and_then(|url| WebUrl::parse(&url.to_string())) {
                self.target.shield.arrive(url.as_str());
                let entry = current_entry(browser.as_deref());
                let key = CefString::from(&frame.identifier()).to_string();
                let visit = self.target.visits().commit(key, url, entry);
                self.target.send(Notice::Committed(visit));
            }
        }
        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            if let Some(title) = title {
                self.target.send(Notice::Title(clean_title(&title.to_string())));
            }
        }
        fn on_status_message(&self, _browser: Option<&mut Browser>, value: Option<&CefString>) {
            if self.target.visible.load(Ordering::Acquire) {
                self.target.send(Notice::Hover(value.and_then(|s| WebUrl::parse(&s.to_string()))));
            }
        }
        fn on_favicon_urlchange(&self, browser: Option<&mut Browser>, icons: Option<&mut CefStringList>) {
            if let (Some(browser), Some(icons)) = (browser, icons) {
                crate::icons::request(&self.target, browser, icons);
            }
        }
        fn on_fullscreen_mode_change(&self, _browser: Option<&mut Browser>, fullscreen: i32) {
            self.target.fullscreen.store(fullscreen != 0, Ordering::Release);
            self.target.send(Notice::Fullscreen(fullscreen != 0));
        }
        fn on_loading_progress_change(&self, _browser: Option<&mut Browser>, progress: f64) {
            self.target.send(Notice::Progress(progress));
        }
        fn on_media_access_change(&self, _browser: Option<&mut Browser>, video: i32, audio: i32) {
            self.target.send(Notice::Capture(video != 0 || audio != 0));
        }
        fn on_console_message(&self, _browser: Option<&mut Browser>, _level: LogSeverity, _message: Option<&CefString>, _source: Option<&CefString>, _line: i32) -> i32 {
            1 // Suppress default browser-process console logging of untrusted data.
        }
    }
}

fn describe_failure(code: Errorcode) -> &'static str {
    match code {
        Errorcode::NAME_NOT_RESOLVED => {
            "The site address could not be found. Check the spelling and your connection."
        }
        Errorcode::INTERNET_DISCONNECTED => "You appear to be offline. Reconnect and try again.",
        Errorcode::CONNECTION_REFUSED => "The server refused the connection.",
        Errorcode::TIMED_OUT | Errorcode::CONNECTION_TIMED_OUT => {
            "The connection timed out. Try again later."
        }
        _ if (-299..=-200).contains(&code.get_raw()) => {
            "The site's certificate could not be verified. Ferrum blocked the connection."
        }
        _ => "The page could not be loaded. Check the address and try again.",
    }
}

pub fn zoom_percent(host: &BrowserHost) -> u16 {
    (100.0 * 1.2_f64.powf(host.zoom_level()))
        .round()
        .clamp(1.0, 1000.0) as u16
}

wrap_load_handler! {
    struct Loading { target: Target }
    impl LoadHandler {
        fn on_loading_state_change(&self, _browser: Option<&mut Browser>, loading: i32, back: i32, forward: i32) {
            self.target.send(Notice::Loading { busy: loading != 0, back: back != 0, forward: forward != 0 });
        }
        fn on_load_start(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, _transition: TransitionType) {
            if frame.is_some_and(|f| f.is_main() != 0) {
                self.target.send(Notice::Document);
            }
        }
        fn on_load_end(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, _code: i32) {
            if let Some(frame) = frame.filter(|f| f.is_main() != 0)
                && let Some(url) = WebUrl::parse(&CefString::from(&frame.url()).to_string())
                && let Some(host) = browser.as_ref().and_then(|b| b.host()) {
                let entry = current_entry(browser.as_deref());
                let key = CefString::from(&frame.identifier()).to_string();
                let visit = self.target.visits().finish(&key, &url, entry);
                if let Some(visit) = visit {
                    self.target.send(Notice::Loaded { visit, zoom: zoom_percent(&host) });
                }
            }
        }
        fn on_load_error(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, code: Errorcode,
            _text: Option<&CefString>, failed_url: Option<&CefString>) {
            if frame.is_some_and(|f| f.is_main() != 0) {
                let url = failed_url.and_then(|s| WebUrl::parse(&s.to_string()));
                if code == Errorcode::ABORTED {
                    self.target.visits().cancel(url.as_ref());
                } else {
                    let decision = self.target.visits().failure(url.as_ref());
                    if let Failure::Show { retry } = decision {
                        self.target.send(Notice::Failed(retry, describe_failure(code)));
                        // Without a name or a connection nothing would change.
                        if !(-299..=-200).contains(&code.get_raw())
                            && !matches!(code, Errorcode::NAME_NOT_RESOLVED | Errorcode::INTERNET_DISCONNECTED) {
                            self.target.send(Notice::OfferHttp);
                        }
                    }
                }
            }
        }
    }
}

wrap_request_handler! {
    struct Requests { target: Target, filter: ResourceRequestHandler }
    impl RequestHandler {
        fn resource_request_handler(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>,
            request: Option<&mut Request>, navigation: i32, _download: i32, _initiator: Option<&CefString>,
            _disable: Option<&mut i32>) -> Option<ResourceRequestHandler> {
            let filter = shield::watches(frame, navigation).then(|| self.filter.clone());
            // Requests that send something keep their page awake. Others take the short way.
            let sends = request.is_some_and(|r| {
                !matches!(CefString::from(&r.method()).to_string().as_str(), "GET" | "HEAD" | "OPTIONS")
            });
            if sends {
                return Some(Upload::new(filter, Arc::new(Sending::new(&self.target))));
            }
            filter
        }

        fn on_before_browse(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, request: Option<&mut Request>,
            _user_gesture: i32, _is_redirect: i32) -> i32 {
            let (Some(frame), Some(request)) = (frame, request) else { return 1 };
            let raw = CefString::from(&request.url()).to_string();
            let main = frame.is_main() != 0;
            if main && self.target.retired.load(Ordering::Acquire) {
                return i32::from(raw != "about:blank");
            }
            if !crate::prefs::ready() && raw != "about:blank" {
                if main {
                    self.target.send(Notice::Status("Chromium could not apply the privacy settings. Check cookies and secure DNS before browsing."));
                }
                return 1;
            }
            if !main && (matches!(raw.as_str(), "about:blank" | "about:srcdoc")
                || raw.starts_with("blob:") || raw.starts_with("data:")) {
                return 0;
            }
            let Some(url) = WebUrl::parse(&raw) else {
                if main { self.target.send(Notice::Status("Web pages cannot open this kind of address.")); }
                return 1;
            };
            if main {
                let get = CefString::from(&request.method()).to_string() == "GET" && request.post_data().is_none();
                self.target.shield.begin(url.as_str());
                self.target.visits().begin(url, get);
            }
            0
        }

        fn on_open_urlfrom_tab(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            url: Option<&CefString>, disposition: WindowOpenDisposition, gesture: i32) -> i32 {
            if disposition == WindowOpenDisposition::CURRENT_TAB {
                return i32::from(url.and_then(|v| WebUrl::parse(&v.to_string())).is_none());
            }
            self.target.new_page(url, disposition, gesture);
            1
        }

        fn on_certificate_error(&self, _browser: Option<&mut Browser>, _error: Errorcode, _url: Option<&CefString>,
            _ssl_info: Option<&mut Sslinfo>, _callback: Option<&mut Callback>) -> i32 {
            0 // CEF cancels when a certificate error is not handled. No exception path.
        }

        fn on_render_process_terminated(&self, _browser: Option<&mut Browser>, _status: TerminationStatus,
            _code: i32, _error: Option<&CefString>) {
            let retry = self.target.visits().renderer_stopped();
            let explanation = if retry.is_some() {
                "The page process stopped. Reload this tab to recover."
            } else {
                "The page process stopped. Ferrum can't safely repeat its last request."
            };
            self.target.send(Notice::Failed(retry, explanation));
        }
    }
}

/// A request with a body that is under way. Chromium holds its handler until the end.
struct Sending {
    target: Target,
    ended: AtomicBool,
}

impl Sending {
    fn new(target: &Target) -> Self {
        target.sending.fetch_add(1, Ordering::AcqRel);
        Self {
            target: target.clone(),
            ended: AtomicBool::new(false),
        }
    }

    fn end(&self) {
        if !self.ended.swap(true, Ordering::AcqRel)
            && self.target.sending.fetch_sub(1, Ordering::AcqRel) == 1
        {
            self.target.send(Notice::Sent);
        }
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.end();
    }
}

wrap_resource_request_handler! {
    struct Upload { filter: Option<ResourceRequestHandler>, sending: Arc<Sending> }
    impl ResourceRequestHandler {
        fn on_before_resource_load(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>,
            request: Option<&mut Request>, callback: Option<&mut Callback>) -> ReturnValue {
            // The default of the binding cancels.
            self.filter.as_ref().map_or(ReturnValue::CONTINUE, |filter| {
                filter.on_before_resource_load(browser, frame, request, callback)
            })
        }

        fn on_resource_response(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            _request: Option<&mut Request>, response: Option<&mut Response>) -> i32 {
            // Everything was sent. Pages often ignore a short answer, and Chromium keeps
            // the request then. An answer without a length may still be written.
            let name = CefString::from("Content-Length");
            if response.is_some_and(|r| !CefString::from(&r.header_by_name(Some(&name))).to_string().is_empty()) {
                self.sending.end();
            }
            0
        }
    }
}

wrap_permission_handler! {
    struct Permissions { target: Target }
    impl PermissionHandler {
        fn on_request_media_access_permission(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            _origin: Option<&CefString>, _requested: u32, callback: Option<&mut MediaAccessCallback>) -> i32 {
            if let Some(answer) = callback { answer.cancel(); }
            self.target.send(Notice::Status("Camera, microphone and screen capture are blocked in this build."));
            1
        }
        fn on_show_permission_prompt(&self, _browser: Option<&mut Browser>, _id: u64,
            _origin: Option<&CefString>, _requested: u32, callback: Option<&mut PermissionPromptCallback>) -> i32 {
            if let Some(answer) = callback { answer.cont(PermissionRequestResult::DENY); }
            self.target.send(Notice::Status("Site permission denied. Permission prompts are not enabled in this build."));
            1
        }
    }
}

wrap_focus_handler! {
    struct Focus { target: Target }
    impl FocusHandler {
        fn on_take_focus(&self, _browser: Option<&mut Browser>, _next: i32) {
            self.target.send(Notice::Command(Command::FocusAddress));
        }
        fn on_set_focus(&self, _browser: Option<&mut Browser>, source: FocusSource) -> i32 {
            // A navigation must not steal typing from the native address bar.
            i32::from(!self.target.visible.load(Ordering::Acquire) || source == FocusSource::NAVIGATION)
        }
    }
}

wrap_find_handler! {
    struct Find { target: Target }
    impl FindHandler {
        fn on_find_result(&self, _browser: Option<&mut Browser>, identifier: i32,
            count: i32, _rect: Option<&Rect>, current: i32, _final_update: i32) {
            let generation = self.target.find_requests.lock()
                .unwrap_or_else(|e| e.into_inner()).observe(identifier);
            if let Some(generation) = generation {
                self.target.send(Notice::FindResult { generation, count, current });
            }
        }
    }
}

wrap_keyboard_handler! {
    struct Keyboard { target: Target }
    impl KeyboardHandler {
        fn on_pre_key_event(&self, browser: Option<&mut Browser>, event: Option<&KeyEvent>,
            _os: Option<&mut cef::sys::MSG>, _is_shortcut: Option<&mut i32>) -> i32 {
            use cef::sys::cef_event_flags_t as Flag;
            let Some(event) = event else { return 0 };
            if event.type_ != KeyEventType::RAWKEYDOWN { return 0; }
            if event.windows_key_code == 0x1b && self.target.fullscreen.load(Ordering::Acquire) {
                if let Some(host) = browser.and_then(|b| b.host()) { host.exit_fullscreen(1); }
                return 1;
            }
            if event.windows_key_code == 0x1b && self.target.find_visible.load(Ordering::Acquire) {
                self.target.send(Notice::Command(Command::StopFind));
                return 1;
            }
            let key = event.windows_key_code;
            let shift = event.modifiers & Flag::EVENTFLAG_SHIFT_DOWN.0 as u32 != 0;
            self.target.menu_key.store(key == 0x5d || (key == 0x79 && shift), Ordering::Release);
            let has = |flag: Flag| event.modifiers & flag.0 as u32 != 0;
            if let Some(cmd) = shortcut(event.windows_key_code as u32, has(Flag::EVENTFLAG_CONTROL_DOWN),
                has(Flag::EVENTFLAG_SHIFT_DOWN), has(Flag::EVENTFLAG_ALT_DOWN)) {
                self.target.send(Notice::Command(cmd));
                return 1;
            }
            // Every key in a field counts, except those that only move or modify.
            if event.focus_on_editable_field != 0
                && !matches!(event.windows_key_code, 0x09 | 0x10..=0x14 | 0x1b | 0x21..=0x28 | 0x5b..=0x5d | 0x70..=0x87) {
                self.target.send(Notice::Typed);
            }
            0
        }
    }
}

wrap_jsdialog_handler! {
    struct Dialogs { target: Target }
    impl JsdialogHandler {
        fn on_before_unload_dialog(&self, _browser: Option<&mut Browser>, _message: Option<&CefString>,
            _is_reload: i32, callback: Option<&mut JsdialogCallback>) -> i32 {
            let Some(answer) = callback else { return 0 };
            if self.target.quiet.load(Ordering::Acquire) {
                self.target.send(Notice::CloseCancelled);
                answer.cont(0, None);
                return 1;
            }
            // SAFETY: Runs on the UI thread with a live top-level owner. Only host
            // literals are passed to this modal dialog. No untrusted title or URL.
            let choice = unsafe {
                MessageBoxW(self.target.parent as _, w!("Leave this page? Changes you made may not be saved."),
                    w!("Ferrum"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2)
            };
            if choice != IDYES { self.target.send(Notice::CloseCancelled); }
            answer.cont(i32::from(choice == IDYES), None);
            1
        }
    }
}
