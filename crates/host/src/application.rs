mod asks;
mod passwords;
mod rest;

pub use passwords::Outcome as Vaulted;

use crate::{
    context::{Context, Wish},
    downloads::{Ask, Downloads, Transfer},
    erase::{self, Clearing, Part, Report},
    events::{Event, Events, Key, Notice},
    files::{self, Outcome},
    imports::{self, Found, Imports},
    monitor::{self, Monitor, Pace},
    permissions,
    prefs::Prefs,
    shield, sound,
    tools::{self, Tools},
    updates::{self, Updates},
    web::{Closing, WebView},
};
use ferrum_contract::{
    ClearData, Command, DownloadAction, DownloadId, Layout, Lifecycle, Page, PageAction, Panel,
    Reading, Reason, TabId, UpdateAction,
};
use ferrum_core::{
    bangs,
    navigation::{WebUrl, origin},
    profile::{Profile, Writer},
    tabs::{Effect, Tabs},
};
use ferrum_shell::Window;
use ferrum_update::install::Installed;
use std::cell::Cell;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};

pub struct Application {
    bus: Events,
    tabs: Tabs,
    views: HashMap<TabId, WebView>,
    /// Browsers of closed tabs whose downloads still run.
    retired: Vec<WebView>,
    downloads: Downloads,
    imports: Imports,
    /// The place of the last page menu.
    context: Option<(Key, Box<Context>)>,
    generation: u64,
    window: Window,
    monitor: Option<Monitor>,
    writer: Option<Writer>,
    save_pending: bool,
    shutdown: bool,
    exited: bool,
    start: Instant,
    rest: rest::Rest,
    /// Folder of Chromium in this profile.
    root: PathBuf,
    prefs: Prefs,
    clearing: Option<Clearing>,
    /// What to clear after Chromium has ended.
    last: Rc<Cell<ClearData>>,
    sound: sound::Ears,
    updates: Updates,
    /// Whether the settings were on the screen the last time.
    in_settings: bool,
    /// Starts the browser again after this end. Shared, because the caller decides on it last.
    restart: Rc<Cell<bool>>,
    passwords: passwords::Keeper,
}

/// What is left to do after Chromium has ended.
pub struct End {
    pub clear: ClearData,
    pub restart: bool,
}

/// An empty page that only exists to reach the storage of Chromium.
const CLEANER: TabId = TabId(0);

/// Shows the window. Chromium need not be ready, and nothing here waits for it.
pub fn open(
    start: Instant,
    tabs: Tabs,
    profile: Option<Profile>,
    root: PathBuf,
    installed: Option<Installed>,
) -> io::Result<Application> {
    let bus = Events::default();
    let private = tabs.snapshot().private;
    let ui = bus.clone();
    let window = Window::create(
        tabs.snapshot(),
        Arc::new(move |cmd| ui.send(Event::Shell(cmd))),
    )?;
    let home = profile.as_ref().map(ferrum_vault::Home::from_profile);
    let disk = bus.clone();
    let writer = profile
        .map(|p| p.writer(move || disk.send(Event::WriteFailed)))
        .transpose()?;
    let last = Rc::new(Cell::new(ClearData::default()));
    let mut app = Application {
        bus: bus.clone(),
        tabs,
        views: HashMap::new(),
        retired: Vec::new(),
        downloads: Downloads::new(bus.clone(), window.hwnd(), private),
        imports: Imports::default(),
        context: None,
        generation: 0,
        window,
        writer,
        monitor: None,
        save_pending: false,
        shutdown: false,
        exited: false,
        start,
        rest: rest::Rest::default(),
        root,
        prefs: Prefs::default(),
        clearing: None,
        last: last.clone(),
        sound: sound::Ears::default(),
        updates: Updates::new(bus.clone(), installed, private),
        in_settings: false,
        restart: Rc::default(),
        passwords: passwords::Keeper::new(home),
    };
    app.show_update();
    if let Some(installed) = app.updates.installed() {
        let profile = &app.tabs.snapshot().profile;
        let launcher = installed.root.launcher();
        ferrum_update::shell::describe_window(app.window.hwnd() as _, &launcher, profile);
    }
    app.window.show();
    app.tabs.metrics_mut().startup_ms = Reading::Measured(monitor::elapsed(start));
    Ok(app)
}

/// Loads the first page and works until the window is closed.
pub fn run(mut app: Application, address: Option<String>) -> End {
    let bus = app.bus.clone();
    let (last, restart) = (app.last.clone(), app.restart.clone());
    app.protect();
    app.updates.begin();
    if let Some(address) = address {
        let selected = app.tabs.active();
        if app
            .tabs
            .tab(selected)
            .is_some_and(|t| t.page != Page::NewTab)
        {
            app.tabs.dispatch(Command::NewTab);
            if app.tabs.active() != selected && app.tabs.recovery_url(selected).is_some() {
                app.tabs.discard_confirmed(selected);
            }
        }
        // A full collection must never cause a command-line URL to replace the user's tab.
        if app
            .tabs
            .snapshot()
            .selected()
            .is_some_and(|t| t.page == Page::NewTab)
        {
            app.command(Command::Submit(address));
        } else {
            app.sync(true);
        }
    } else {
        app.sync(true);
    }
    bus.run(move |event| app.handle(event));
    End {
        clear: last.get(),
        restart: restart.get(),
    }
}

/// Chromium did not start.
pub fn abandon(mut app: Application) {
    app.window.destroy();
}

impl Application {
    fn handle(&mut self, event: Event) {
        if self.exited {
            return;
        }
        match event {
            Event::Save => {
                self.save();
                return;
            }
            Event::WriteFailed => self.tabs.set_status(
                "Ferrum could not save this profile. Check free space and permissions.",
            ),
            Event::Files(Outcome::Imported(Ok(import))) => self.tabs.import_bookmarks(import),
            Event::Files(Outcome::Imported(Err(_))) => {
                self.tabs.set_status("This file could not be read.");
            }
            Event::Files(Outcome::Exported(Ok(count))) => {
                self.tabs.set_status(format!("Exported {count} bookmarks."));
            }
            Event::Files(Outcome::Exported(Err(_))) => {
                self.tabs
                    .set_status("The bookmarks could not be written there.");
            }
            Event::Import(Found::Browsers(sources)) => {
                let list = self.imports.found(sources);
                self.tabs.set_browsers(list);
                if !self.shutdown {
                    self.sync(false);
                    self.window.show_panel(Panel::Import);
                    return;
                }
            }
            Event::Import(Found::Library(request, read)) => {
                let Some(browser) = self.imports.finish(request) else {
                    return;
                };
                let view = self.tabs.snapshot();
                let merged = read.merge(&view.bookmarks, &view.history);
                let (bookmarks, history) = (&merged.bookmarks_report, &merged.history_report);
                let text = imports::summary(&browser, bookmarks, history);
                let (some, pages) = (bookmarks.added > 0, history.added > 0);
                self.tabs.merged(
                    some.then_some(merged.bookmarks),
                    pages.then_some(merged.history),
                );
                self.tabs.set_status(text);
            }
            Event::Vault(outcome) => self.passwords_done(outcome),
            Event::PasswordFile(path) => self.password_file(path),
            Event::Cleared(report) => {
                if report.part == Part::SiteData {
                    erase::release();
                    if let Some(view) = self.views.get_mut(&CLEANER) {
                        view.request_close(Closing::Remove);
                    }
                }
                let Some(text) = self.clearing.as_mut().and_then(|c| c.report(&report)) else {
                    return;
                };
                self.clearing = None;
                self.tabs.set_status(text);
            }
            Event::Metrics(metrics, processes) => {
                let shown = |m: &ferrum_contract::Metrics| match m.private_bytes {
                    Reading::Measured(bytes) => Some(bytes >> 20),
                    _ => None,
                };
                let before = shown(&self.tabs.snapshot().metrics);
                monitor::merge(self.tabs.metrics_mut(), metrics, self.start);
                self.costs(&processes);
                if self.pace() != Pace::Fast && shown(&self.tabs.snapshot().metrics) == before {
                    return;
                }
            }
            Event::Rest(timer) => {
                self.deadline(timer);
                return;
            }
            Event::LowMemory => {
                self.low_memory();
                return;
            }
            Event::Sound(playing) => {
                self.silent(playing);
                self.heard(playing);
                self.sync(false);
                return;
            }
            Event::Update(report) => {
                if matches!(report, updates::Report::Healthy) {
                    // From now on nobody goes back to the version before.
                    self.tabs.resume_next_time(false);
                    self.sync(false);
                }
                if !self.updates.handle(report) {
                    return;
                }
                self.show_update();
            }
            Event::Weighed(bytes) => self.weighed(bytes),
            Event::Settled => {
                self.settled();
                return;
            }
            Event::Shell(Command::LayoutChanged) => {
                self.place_views();
                return;
            }
            Event::Shell(command) if !self.shutdown => {
                self.command(command);
                return;
            }
            // Closing waits for the answer about unsaved changes.
            Event::Shell(Command::Answer(id, answer)) => {
                self.answer(id, &answer);
                return;
            }
            Event::Shell(_) => return,
            Event::Tools(event) => {
                let closed = matches!(event, Tools::Closed(_));
                tools::finish(event);
                if closed && self.shutdown {
                    self.close_next();
                }
                return;
            }
            Event::Transfer(transfer) => {
                self.transfer(transfer);
                return;
            }
            Event::Engine(key, notice) => {
                if self.retired.iter().any(|v| v.key == key) {
                    self.retired_notice(key, notice);
                    return;
                }
                if self.views.get(&key.id).is_none_or(|v| v.key != key) {
                    return;
                }
                self.engine(key.id, notice);
                return;
            }
        }
        self.sync(false);
    }

    fn engine(&mut self, id: TabId, notice: Notice) {
        let selected = id == self.tabs.active();
        let closing = self.shutdown || self.views.get(&id).is_some_and(|v| v.closing.is_some());
        match notice {
            Notice::ReadyToClose if !self.shutdown && self.retire(id) => return,
            Notice::ReadyToClose => {
                if let Some(view) = self.views.get_mut(&id) {
                    view.tear_down();
                }
                return;
            }
            Notice::Closed => {
                let Some(view) = self.views.remove(&id) else {
                    return;
                };
                let reason = view.closing.unwrap_or(Closing::Remove);
                drop(view);
                match reason {
                    Closing::Remove => self.tabs.close_confirmed(id),
                    Closing::Discard => self.tabs.discard_confirmed(id),
                    Closing::Rest => {
                        self.tabs.discard_confirmed(id);
                        self.went_to_sleep();
                    }
                    Closing::Shutdown => self.tabs.shutdown_confirmed(id),
                }
                self.page_gone(id);
                if self.shutdown {
                    self.close_next();
                } else {
                    self.sync(selected);
                }
                return;
            }
            Notice::CloseCancelled => {
                let Some(view) = self.views.get_mut(&id) else {
                    return;
                };
                let Some(reason) = view.closing.take() else {
                    // A normal navigation was cancelled, not a tab or window close.
                    return;
                };
                if reason == Closing::Rest {
                    self.objected(id);
                    if self.shutdown {
                        self.close_next();
                    }
                    return;
                }
                self.shutdown = false;
                if self.restart.replace(false) {
                    self.tabs.resume_next_time(false);
                }
                self.tabs.dispatch(Command::Select(id));
            }
            // A different tab can veto shutdown. Continue tracking the committed
            // document and method while suppressing user actions and painting.
            _ if closing
                && !matches!(
                    &notice,
                    Notice::Committed(_)
                        | Notice::Loaded { .. }
                        | Notice::Loading { .. }
                        | Notice::Failed(_, _)
                        | Notice::Document
                        | Notice::Asked
                        | Notice::Reply(_, _)
                ) =>
            {
                return;
            }
            Notice::Command(command) if selected => {
                self.command(command);
                return;
            }
            Notice::Committed(visit) => {
                self.tabs.committed(id, visit);
                let count = self.views.get(&id).map(|v| v.shield.count());
                self.tabs.blocked(id, count.unwrap_or(0));
                self.page_left();
            }
            Notice::Title(title) => {
                self.tabs.title(id, &title);
                self.title_changed(id);
            }
            Notice::Favicon(serial, icon) => {
                if !self.tabs.icon(id, serial, icon) {
                    return;
                }
            }
            Notice::Hover(url) => {
                if !self.tabs.hover(id, url) {
                    return;
                }
            }
            Notice::FindResult {
                generation,
                count,
                current,
            } => {
                if !self
                    .views
                    .get(&id)
                    .is_some_and(|v| v.accepts_find_result(generation))
                    || !self.tabs.find_result(id, count, current)
                {
                    return;
                }
            }
            Notice::Loading {
                busy,
                back,
                forward,
            } => self.tabs.loading(id, busy, back, forward),
            Notice::Loaded { visit, zoom } => {
                if !self.tabs.loaded(id, visit) {
                    return;
                }
                self.tabs.set_zoom(id, zoom);
                if let Some(restore) = self.views.get_mut(&id).and_then(|v| v.restoring.take()) {
                    self.tabs.metrics_mut().last_restore_ms =
                        Reading::Measured(monitor::elapsed(restore));
                    self.came_back(id);
                }
            }
            Notice::OfferHttp => self.tabs.offer_http(id),
            Notice::Blocked => {
                let count = self.views.get(&id).map(|v| v.shield.count());
                self.tabs.blocked(id, count.unwrap_or(0));
            }
            Notice::Progress(value) => self.tabs.progress(id, value),
            Notice::Open(url, background) if selected => {
                self.tabs.open_web(url, background);
                self.sync(!background);
                return;
            }
            Notice::Asked => {
                self.asked(id);
                return;
            }
            Notice::Stuck(next) if !closing => {
                self.stuck(id, next);
                return;
            }
            Notice::Audible => {
                self.audible(id);
                self.hold(id, Reason::Audio, true);
            }
            Notice::Capture(on) => {
                self.tabs.set_capturing(id, on);
                self.hold(id, Reason::Capture, on);
            }
            Notice::Fullscreen(on) => self.tabs.set_fullscreen(id, on),
            Notice::Context(context) if selected => {
                self.window.open_page_menu(&context.menu);
                self.context = self.views.get(&id).map(|v| (v.key, context));
                return;
            }
            Notice::Failed(url, reason) => {
                self.tabs.failed(id, url, reason);
                self.page_gone(id);
            }
            Notice::Typed => return self.typed(id),
            Notice::Sent => return self.attend(),
            Notice::Document => {
                self.new_document(id);
                self.tabs.set_audible(id, false);
            }
            Notice::Process { id: process, main } => return self.owned_by(id, process, main),
            Notice::Reply(number, body) => {
                if !self.reply(id, number, body) {
                    return;
                }
            }
            Notice::Status(text) if selected => self.tabs.set_status(text),
            _ => return,
        }
        if !self.views.get(&id).is_some_and(|v| v.closing.is_some()) {
            self.sync(false);
        }
    }

    fn command(&mut self, command: Command) {
        let effect = self.tabs.dispatch(command);
        self.protect();
        let active = self.tabs.active();
        let view = self.views.get(&active);
        let mut focus = false;
        let shell: Option<fn(&mut Window)> = match effect {
            Effect::FocusAddress => Some(Window::focus_address),
            Effect::FocusFind => Some(Window::focus_find),
            Effect::ShowMenu => Some(Window::open_menu),
            _ => None,
        };
        if matches!(effect, Effect::FocusAddress | Effect::LeaveFullscreen)
            && let Some(view) = view
        {
            view.leave_fullscreen();
        }
        match effect {
            Effect::None
            | Effect::LeaveFullscreen
            | Effect::FocusAddress
            | Effect::FocusFind
            | Effect::ShowMenu => {}
            Effect::FocusContent => focus = true,
            Effect::Find {
                text,
                forward,
                match_case,
            } => {
                if let Some(view) = self.views.get_mut(&active) {
                    view.find(text, forward, match_case);
                }
            }
            Effect::FindNext(forward) => {
                if let Some(view) = view {
                    view.run_find(forward, true);
                }
            }
            Effect::StopFind => {
                if let Some(view) = self.views.get_mut(&active) {
                    view.stop_find();
                }
                focus = true;
            }
            Effect::Navigate(url) => {
                if let Some(view) = view {
                    view.load(&url);
                } else {
                    self.materialize(active, &url, false);
                }
                focus = true;
            }
            Effect::Travel(direction) => {
                if let Some(view) = view {
                    view.travel(direction);
                    focus = true;
                }
            }
            Effect::Reload { ignore_cache } => {
                if let Some(tab) = self.tabs.tab(active)
                    && tab.page == Page::Error
                    && let Some(url) = WebUrl::parse(&tab.url)
                {
                    self.command(Command::Submit(url.into_string()));
                    return;
                }
                if let Some(view) = view {
                    view.reload(ignore_cache);
                }
            }
            Effect::Stop => {
                if let Some(view) = view {
                    view.stop();
                }
            }
            Effect::Print => {
                if let Some(view) = view {
                    view.print();
                }
            }
            Effect::Zoom(delta) => {
                if let Some(percent) = view.and_then(|v| v.zoom(delta)) {
                    self.tabs.set_zoom(active, percent);
                }
            }
            Effect::NewPrivateWindow => {
                if std::env::current_exe()
                    .and_then(|exe| std::process::Command::new(exe).arg("--private").spawn())
                    .is_err()
                {
                    self.tabs.set_status("The private window could not open.");
                }
            }
            Effect::FindBrowsers => {
                if !self.imports.look(&self.bus) {
                    self.tabs
                        .set_status("Ferrum could not look for other browsers.");
                }
            }
            Effect::ImportFrom {
                browser,
                bookmarks,
                history,
            } => {
                let text = self.imports.start(&self.bus, browser, bookmarks, history);
                self.tabs.set_status(text);
            }
            Effect::ImportBookmarks => files::import(self.window.hwnd(), self.bus.clone()),
            Effect::ExportBookmarks => {
                let list = self.tabs.snapshot().bookmarks.clone();
                files::export(self.window.hwnd(), self.bus.clone(), list);
            }
            Effect::Show(panel) => {
                self.sync(false);
                self.window.show_panel(panel);
                return;
            }
            Effect::ClearSite(url) if self.clearing.is_none() => {
                let reset = origin(url.as_str()).is_some_and(|s| permissions::reset(s, None));
                self.refresh_grants();
                let host = self.any_host();
                let mut clearing =
                    Clearing::new(vec![Part::Cookies, Part::SignIns, Part::SiteData], false);
                clearing.also(reset);
                self.clearing = Some(clearing);
                erase::sign_ins(&self.bus);
                erase::cookies_of(&self.bus, url.host());
                let site = origin(url.as_str()).map(str::to_owned);
                erase::site_data(&self.bus, host, site.as_slice());
            }
            Effect::ClearSite(_) => {}
            Effect::Clear { what, origins } => self.clear(what, &origins),
            Effect::Close(id) => {
                if let Some(view) = self.views.get_mut(&id) {
                    view.request_close(Closing::Remove);
                    self.show_objection(id);
                } else {
                    self.tabs.close_confirmed(id);
                    focus = id == active;
                }
            }
            Effect::ConfirmDiscard(id) => {
                // SAFETY: Modal confirmation on the UI thread, owner is valid and
                // text is a fixed browser-controlled literal. Default to keeping the tab.
                let confirm = unsafe {
                    MessageBoxW(
                        self.window.hwnd() as _,
                        w!(
                            "Discard this background tab?\n\nFerrum will close the page and reload its address when you return. Media, calls and transfers may stop. Unsaved changes and scroll position may be lost."
                        ),
                        w!("Ferrum"),
                        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                    )
                };
                if confirm == IDYES
                    && self.tabs.can_discard(id)
                    && {
                        self.note_position(id);
                        true
                    }
                    && let Some(view) = self.views.get_mut(&id)
                {
                    view.request_close(Closing::Discard);
                }
            }
            Effect::FreeMemory => self.free_memory(),
            Effect::ToggleTools => {
                if let Some(view) = view {
                    view.toggle_tools();
                }
            }
            Effect::Answer(id, answer) => focus = self.answer(id, &answer),
            Effect::ResetPermission(what) => self.reset_permission(what),
            Effect::Copy(text) => self.window.copy(&text),
            Effect::Passwords(action) => self.act_on_passwords(action),
            Effect::InPage(action) => focus = self.act_on_page(action),
            Effect::Download(id, action) => self.act_on_download(id, action),
            Effect::ClearDownloads => {
                self.downloads.clear();
                self.show_downloads();
            }
            Effect::Update(UpdateAction::Check) => {
                self.updates.look(true);
                self.show_update();
            }
            Effect::Update(UpdateAction::Automatic(on)) => {
                self.updates.set_automatic(on);
                self.show_update();
            }
            Effect::Update(UpdateAction::Restart) => {
                if self.passwords.is_busy() {
                    // The next version could find the vault still in use.
                    self.tabs
                        .set_status("Finish with your passwords first, then restart.");
                    self.sync(false);
                    return;
                }
                // Another window may have gone back meanwhile.
                self.updates.refresh();
                self.show_update();
                if !self.updates.is_ready() {
                    self.sync(false);
                    return;
                }
                if !self.may_restart() || !self.may_abandon_downloads() {
                    return;
                }
                self.restart.set(true);
                self.tabs.resume_next_time(true);
                self.shutdown = true;
                self.close_next();
                return;
            }
            Effect::CloseWindow => {
                if !self.may_abandon_downloads() {
                    return;
                }
                self.shutdown = true;
                self.close_next();
                return;
            }
        }
        self.sync(focus);
        if let Some(focus) = shell {
            focus(&mut self.window);
        }
    }

    fn materialize(&mut self, id: TabId, url: &WebUrl, restore: bool) {
        self.generation += 1;
        let key = Key {
            id,
            generation: self.generation,
        };
        if let Some(view) = WebView::create(
            key,
            self.window.hwnd(),
            self.bus.clone(),
            self.window.content_bounds(),
            url.as_str(),
            restore,
        ) {
            self.views.insert(id, view);
        } else {
            self.tabs.failed(
                id,
                Some(url.clone()),
                "Chromium could not create the page. Try again.",
            );
        }
    }

    fn clear(&mut self, what: ClearData, origins: &[String]) {
        if self.clearing.is_some() {
            self.tabs
                .set_status("Ferrum is still clearing. Try again in a moment.");
            return;
        }
        let mut parts = Vec::new();
        for (on, part) in [
            (what.history, Part::History),
            (what.cookies, Part::Cookies),
            (what.cookies, Part::SignIns),
            (what.cookies, Part::SiteData),
            (what.cache, Part::Cache),
        ] {
            if on {
                parts.push(part);
            }
        }
        let kept = self.writer.is_some();
        let marked = !kept || erase::schedule(&self.root, what.history, what.cookies).is_ok();
        self.clearing = Some(Clearing::new(parts, what.cookies && kept));
        self.tabs.set_status("Clearing browsing data…");
        if what.history {
            self.imports.history_cleared();
            self.clear_history(marked);
        }
        if what.cookies {
            let reset = permissions::reset_all();
            if let Some(clearing) = &mut self.clearing {
                clearing.also(reset);
            }
            self.refresh_grants();
            erase::sign_ins(&self.bus);
            erase::cookies(&self.bus);
            let host = (!origins.is_empty()).then(|| self.any_host()).flatten();
            erase::site_data(&self.bus, host, origins);
        }
        if what.cache {
            erase::cache(&self.bus);
        }
    }

    fn clear_history(&mut self, marked: bool) {
        let bus = self.bus.clone();
        let answer = move |success| {
            bus.send(Event::Cleared(Report {
                part: Part::History,
                success,
                count: 0,
            }));
        };
        let Some(writer) = &self.writer else {
            return answer(true);
        };
        let failed = answer.clone();
        let saved = self.tabs.take_save().is_some_and(|data| {
            writer
                .save_then(data, move |ok| answer(ok && marked))
                .is_ok()
        });
        if !saved {
            failed(false);
        }
    }

    /// A page to reach the storage of Chromium. All pages of a window share it.
    fn any_host(&mut self) -> Option<cef::BrowserHost> {
        let live = self.views.values().filter(|v| v.closing.is_none());
        if let Some(host) = live.filter_map(WebView::host).next() {
            return Some(host);
        }
        if self.views.contains_key(&CLEANER) {
            return None;
        }
        self.generation += 1;
        let key = Key {
            id: CLEANER,
            generation: self.generation,
        };
        let bounds = Default::default();
        let window = self.window.hwnd();
        let view = WebView::create(key, window, self.bus.clone(), bounds, "about:blank", false)?;
        let host = view.host();
        self.views.insert(CLEANER, view);
        host
    }

    fn place_views(&mut self) {
        let active = self.tabs.active();
        let bounds = self.window.content_bounds();
        for (id, view) in &mut self.views {
            if let Some(tab) = self.tabs.tab(*id) {
                view.position(bounds, *id == active && tab.page == Page::Web, tab.muted);
                view.show_find(tab.find.is_some());
                if *id != active {
                    view.leave_fullscreen();
                }
            }
        }
        self.attend();
    }

    fn pace(&self) -> Pace {
        let view = self.tabs.snapshot();
        let settings = &view.settings;
        if view.selected().is_some_and(|t| t.page == Page::Performance) {
            Pace::Fast
        } else if settings.layout != Layout::Horizontal && !settings.sidebar_collapsed {
            Pace::Slow
        } else {
            Pace::Off
        }
    }

    /// Hands the privacy settings to Chromium. Only changes reach it.
    fn protect(&mut self) {
        let view = self.tabs.snapshot();
        shield::set_rules(view.settings.block_trackers, self.tabs.unprotected());
        self.prefs.apply(&view.settings, &view.dns_template);
    }

    fn sync(&mut self, focus: bool) {
        if self.shutdown || self.exited {
            return;
        }
        let active = self.tabs.active();
        if !self.views.contains_key(&active)
            && let Some(tab) = self.tabs.tab(active)
            && tab.page == Page::Web
            && let Some(url) = self.tabs.recovery_url(active)
        {
            self.materialize(active, &url, tab.lifecycle == Lifecycle::Restoring);
        }
        let page = self.tabs.tab(active).map(|t| t.page);
        let pace = self.pace();
        if pace != Pace::Off && self.monitor.is_none() {
            self.monitor = Monitor::start(self.bus.clone()).ok();
            if self.monitor.is_none() && pace == Pace::Fast {
                self.tabs
                    .set_status("Windows process measurements are unavailable.");
            }
        }
        if let Some(monitor) = &mut self.monitor {
            monitor.pace(pace);
        }
        if page == Some(Page::Downloads) && self.downloads.see() {
            self.show_downloads();
        }
        self.follow_passwords(page);
        let settings = page == Some(Page::Settings);
        if settings && !self.in_settings {
            self.updates.refresh();
            self.show_update();
        }
        self.in_settings = settings;
        self.window.update(self.tabs.snapshot());
        self.place_views();
        self.listen();
        if focus {
            let view = self.views.get(&active);
            let waits = |v: &WebView| v.asks().first().is_some_and(|q| q.holds_page());
            if page != Some(Page::Web) || view.is_some_and(waits) {
                self.window.focus_content();
            } else if let Some(view) = view {
                view.focus();
            }
        }
        if self.writer.is_some() && self.tabs.needs_save() && !self.save_pending {
            self.save_pending = true;
            self.bus.save_later();
        }
    }

    fn save(&mut self) {
        self.save_pending = false;
        if let Some(writer) = &self.writer
            && let Some(data) = self.tabs.take_save()
            && writer.save(data).is_err()
        {
            self.bus.send(Event::WriteFailed);
        }
    }

    /// Request one unload decision at a time. A refusal aborts shutdown. Keep
    /// already closed page records dormant so they remain selectable on cancellation.
    fn close_next(&mut self) {
        if let Some(view) = self.views.values().find(|v| v.closing.is_some()) {
            return self.show_objection(view.key.id);
        }
        if self.views.is_empty() && !self.close_retired() {
            return;
        }
        // Prefer recoverable pages. If another page vetoes shutdown, unrepeatable
        // requests still have the best chance to retain their live documents.
        if let Some(view) = self
            .views
            .values_mut()
            .min_by_key(|v| (self.tabs.recovery_url(v.key.id).is_none(), v.key.id.0))
        {
            view.request_close(Closing::Shutdown);
            let id = view.key.id;
            return self.show_objection(id);
        }
        // Chromium must not shut down while a window of it is open.
        if !tools::close_all() {
            return;
        }
        self.exited = true;
        self.updates.end();
        if !self.restart.get() {
            self.tabs.resume_next_time(false);
        }
        let last = self.tabs.snapshot().settings.clear_on_exit;
        self.last.set(last);
        if last.history {
            self.tabs.dispatch(Command::ClearHistory);
        }
        self.downloads.clean_up();
        self.passwords.finish();
        self.save();
        self.monitor.take();
        if let Some(mut writer) = self.writer.take()
            && writer.finish().is_err()
        {
            // SAFETY: The shell is still live on the calling thread.
            unsafe {
                MessageBoxW(
                    self.window.hwnd() as _,
                    w!("The latest changes could not be saved."),
                    w!("Ferrum"),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
        self.window.destroy();
        cef::quit_message_loop();
    }
}

impl Application {
    /// Carries out a choice from the menu of a page, unless that page is gone. Returns
    /// whether another page gets the keyboard.
    fn act_on_page(&mut self, action: PageAction) -> bool {
        let active = self.tabs.active();
        let Some((key, context)) = self.context.take() else {
            return false;
        };
        use PageAction::{Cut, Paste, PastePlain, Redo, Undo};
        if matches!(action, Cut | Paste | PastePlain | Redo | Undo) {
            // The menu edits without a key that Chromium would report.
            self.typed(active);
        }
        let Some(view) = self.views.get(&active).filter(|v| v.key == key) else {
            return false;
        };
        let (url, background) = match context.act(action) {
            Wish::Nothing => return false,
            Wish::Copy(text) => {
                self.window.copy(&text);
                return false;
            }
            Wish::Inspect(at) => {
                view.inspect(Some(at));
                return false;
            }
            Wish::Save(url) => {
                view.download(url.as_str());
                return false;
            }
            Wish::Open { url, background } => (url, background),
            Wish::Search(text) => {
                let view = self.tabs.snapshot();
                let (engine, own) = (view.settings.search, &view.search_template);
                let Some(url) = bangs::search(engine, own, &text) else {
                    return false;
                };
                (url, false)
            }
        };
        self.tabs.open_web(url, background);
        !background
    }
}

/// Downloads outlive the tab that started them.
impl Application {
    fn transfer(&mut self, transfer: Transfer) {
        let begun = match &transfer {
            Transfer::Begin { key, .. } => Some(*key),
            _ => None,
        };
        let ask = self.tabs.snapshot().settings.ask_download;
        let ask = self.downloads.handle(transfer, ask);
        self.show_downloads();
        if self.shutdown {
            // A page can still refuse to close, so the list stays correct.
            return;
        }
        self.follow(ask);
        // An address that turned out to be a file leaves no empty tab behind.
        if let Some(key) = begun
            && self.tabs.is_blank(key.id)
            && let Some(view) = self.views.get_mut(&key.id)
            && view.key == key
        {
            view.request_close(Closing::Remove);
        }
        for view in &mut self.retired {
            if !self.downloads.is_running_from(view.key) {
                view.request_close(Closing::Remove);
            }
        }
        self.sync(false);
    }

    fn show_downloads(&mut self) {
        let downloads = &self.downloads;
        self.tabs
            .set_downloads(downloads.list(), |id| downloads.running_from(id));
    }

    fn follow(&mut self, ask: Ask) {
        match ask {
            Ask::Nothing => {}
            Ask::Status(text) => self.tabs.set_status(text),
            Ask::Fetch(url) => {
                let any = self.views.get(&self.tabs.active());
                match any.or_else(|| self.views.values().next()) {
                    Some(view) => view.download(url.as_str()),
                    // Without a page a new tab makes the request. It closes when the
                    // download begins.
                    None => {
                        self.tabs.open_web(url, false);
                    }
                }
            }
        }
    }

    fn act_on_download(&mut self, id: DownloadId, action: DownloadAction) {
        let (views, retired) = (&self.views, &self.retired);
        let alive = |key| views.values().chain(retired).any(|v| v.key == key);
        let ask = self.downloads.act(id, action, alive);
        self.show_downloads();
        self.follow(ask);
        for view in &mut self.retired {
            if !self.downloads.is_running_from(view.key) {
                view.request_close(Closing::Remove);
            }
        }
    }

    /// Takes a closing browser out of its tab if it still has downloads.
    fn retire(&mut self, id: TabId) -> bool {
        let running = self
            .views
            .get(&id)
            .is_some_and(|v| self.downloads.is_running_from(v.key));
        if !running {
            return false;
        }
        let Some(mut view) = self.views.remove(&id) else {
            return false;
        };
        let selected = id == self.tabs.active();
        match view.closing {
            Some(Closing::Discard | Closing::Rest) => self.tabs.discard_confirmed(id),
            _ => self.tabs.close_confirmed(id),
        }
        view.retire();
        self.retired.push(view);
        self.page_gone(id);
        self.sync(selected);
        true
    }

    fn retired_notice(&mut self, key: Key, notice: Notice) {
        match notice {
            Notice::ReadyToClose => {
                if let Some(view) = self.retired.iter_mut().find(|v| v.key == key) {
                    view.tear_down();
                }
            }
            Notice::Closed => {
                self.retired.retain(|v| v.key != key);
                if self.shutdown {
                    self.close_next();
                }
            }
            _ => {}
        }
    }

    /// True when no browser of a closed tab is left.
    fn close_retired(&mut self) -> bool {
        self.downloads.abandon();
        for view in &mut self.retired {
            view.request_close(Closing::Shutdown);
        }
        self.retired.is_empty()
    }

    fn show_update(&mut self) {
        self.tabs.set_update(self.updates.view());
    }

    /// Chromium asks for pages that want it. This asks for text that somebody typed into a
    /// page that does not care, or into a form of Ferrum.
    fn may_restart(&self) -> bool {
        if !self.has_typed_text() && !self.window.has_typed_form() {
            return true;
        }
        // SAFETY: Modal confirmation on the UI thread with a live owner and fixed text.
        let choice = unsafe {
            MessageBoxW(
                self.window.hwnd() as _,
                w!(
                    "Restart Ferrum now?\n\nYou typed something that was not sent or saved yet. Your tabs come back, but this text may be lost. Without a restart, the update waits for the next start."
                ),
                w!("Ferrum"),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            )
        };
        choice == IDYES
    }

    fn may_abandon_downloads(&mut self) -> bool {
        if !self.downloads.is_unfinished() {
            return true;
        }
        // SAFETY: Modal confirmation on the UI thread with a live owner and fixed text.
        let choice = unsafe {
            MessageBoxW(
                self.window.hwnd() as _,
                w!(
                    "Close Ferrum and cancel downloads?\n\nSome downloads still run or wait for your decision. Their files will be deleted."
                ),
                w!("Ferrum"),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            )
        };
        choice == IDYES
    }
}
