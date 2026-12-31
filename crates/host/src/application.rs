use crate::{
    events::{Event, Events, Key, Notice},
    files::{self, Outcome},
    monitor::{self, Monitor},
    web::{Closing, WebView},
};
use ferrum_contract::{Command, Lifecycle, Page, Reading, TabId};
use ferrum_core::{
    navigation::WebUrl,
    profile::{Profile, Writer},
    tabs::{Effect, Tabs},
};
use ferrum_shell::Window;
use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::Instant;
use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};

struct Application {
    bus: Events,
    tabs: Tabs,
    views: HashMap<TabId, WebView>,
    generation: u64,
    window: Window,
    monitor: Option<Monitor>,
    writer: Option<Writer>,
    save_pending: bool,
    shutdown: bool,
    exited: bool,
    start: Instant,
}

pub fn run(
    start: Instant,
    tabs: Tabs,
    profile: Option<Profile>,
    address: Option<String>,
) -> io::Result<()> {
    let bus = Events::default();
    let ui = bus.clone();
    let window = Window::create(
        tabs.snapshot(),
        Arc::new(move |cmd| ui.send(Event::Shell(cmd))),
    )?;
    let disk = bus.clone();
    let writer = profile
        .map(|p| p.writer(move || disk.send(Event::WriteFailed)))
        .transpose()?;
    let mut app = Application {
        bus: bus.clone(),
        tabs,
        views: HashMap::new(),
        generation: 0,
        window,
        writer,
        monitor: None,
        save_pending: false,
        shutdown: false,
        exited: false,
        start,
    };
    app.window.show();
    app.tabs.metrics_mut().startup_ms = Reading::Measured(monitor::elapsed(start));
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
    Ok(())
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
            Event::Metrics(metrics) => {
                monitor::merge(self.tabs.metrics_mut(), metrics, self.start);
                if self
                    .tabs
                    .snapshot()
                    .selected()
                    .is_none_or(|t| t.page != Page::Performance)
                {
                    return;
                }
            }
            Event::Shell(Command::LayoutChanged) => {
                self.place_views();
                return;
            }
            Event::Shell(command) if !self.shutdown => {
                self.command(command);
                return;
            }
            Event::Shell(_) => return,
            Event::Engine(key, notice) => {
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
                    Closing::Shutdown => self.tabs.shutdown_confirmed(id),
                }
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
                if view.closing.take().is_none() {
                    // A normal navigation was cancelled, not a tab or window close.
                    return;
                }
                self.shutdown = false;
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
                ) =>
            {
                return;
            }
            Notice::Command(command) if selected => {
                self.command(command);
                return;
            }
            Notice::Committed(visit) => self.tabs.committed(id, visit),
            Notice::Title(title) => self.tabs.title(id, &title),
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
                }
            }
            Notice::Progress(value) => self.tabs.progress(id, value),
            Notice::Open(url, background) if selected => {
                self.tabs.open_web(url, background);
                self.sync(!background);
                return;
            }
            Notice::Failed(url, reason) => self.tabs.failed(id, url, reason),
            Notice::Status(text) if selected => self.tabs.set_status(text),
            _ => return,
        }
        if !self.views.get(&id).is_some_and(|v| v.closing.is_some()) {
            self.sync(false);
        }
    }

    fn command(&mut self, command: Command) {
        let effect = self.tabs.dispatch(command);
        let active = self.tabs.active();
        let view = self.views.get(&active);
        let mut focus = false;
        let shell: Option<fn(&mut Window)> = match effect {
            Effect::FocusAddress => Some(Window::focus_address),
            Effect::FocusFind => Some(Window::focus_find),
            Effect::ShowMenu => Some(Window::open_menu),
            _ => None,
        };
        match effect {
            Effect::None | Effect::FocusAddress | Effect::FocusFind | Effect::ShowMenu => {}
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
            Effect::ImportBookmarks => files::import(self.window.hwnd(), self.bus.clone()),
            Effect::ExportBookmarks => {
                let list = self.tabs.snapshot().bookmarks.clone();
                files::export(self.window.hwnd(), self.bus.clone(), list);
            }
            Effect::Close(id) => {
                if let Some(view) = self.views.get_mut(&id) {
                    view.request_close(Closing::Remove);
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
                    && let Some(view) = self.views.get_mut(&id)
                {
                    view.request_close(Closing::Discard);
                }
            }
            Effect::CloseWindow => {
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
            url,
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

    fn place_views(&mut self) {
        let active = self.tabs.active();
        let bounds = self.window.content_bounds();
        for (id, view) in &mut self.views {
            if let Some(tab) = self.tabs.tab(*id) {
                view.position(bounds, *id == active && tab.page == Page::Web, tab.muted);
                view.show_find(tab.find.is_some());
            }
        }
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
        if page == Some(Page::Performance) && self.monitor.is_none() {
            self.monitor = Monitor::start(self.bus.clone()).ok();
            if self.monitor.is_none() {
                self.tabs
                    .set_status("Windows process measurements are unavailable.");
            }
        }
        if let Some(monitor) = &mut self.monitor {
            monitor.visibility(page == Some(Page::Performance));
        }
        self.window.update(self.tabs.snapshot());
        self.place_views();
        if focus {
            if page == Some(Page::Web) {
                if let Some(view) = self.views.get(&active) {
                    view.focus();
                }
            } else {
                self.window.focus_content();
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
        if self.views.values().any(|v| v.closing.is_some()) {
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
            return;
        }
        self.exited = true;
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
