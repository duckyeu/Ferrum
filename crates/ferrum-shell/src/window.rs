//! The browser window as the host sees it.
use crate::app::{Msg, Shell};
use crate::form::Subject;
use crate::theme::System;
use ferrum_contract::{Bounds, CommandSink, PageMenu, Panel, Snapshot};
use ferrum_ui::geom::size;
use ferrum_ui::win::{self, Appearance, Options, w};
use std::io;
use std::time::Duration;

/// How long a copied password stays on the clipboard.
const COPIED: Duration = Duration::from_secs(30);

pub struct Window(win::Window<Shell>);

fn appearance(app: &Shell) -> Appearance {
    Appearance {
        dark: app.c.dark,
        background: app.c.window,
    }
}

impl Window {
    pub fn create(view: &Snapshot, emit: CommandSink) -> io::Result<Self> {
        let app = Shell::new(view.clone(), emit, System::read());
        let options = Options {
            class: w!("Ferrum.BrowserWindow"),
            title: app.title(),
            appearance: appearance(&app),
            size: size(1200.0, 830.0),
            min: size(640.0, 430.0),
            at: None,
            private: view.private,
        };
        win::Window::create(app, options)
            .map(Self)
            .map_err(|e| io::Error::other(e.message()))
    }

    pub fn hwnd(&self) -> isize {
        self.0.hwnd()
    }

    pub fn show(&self) {
        self.0.show();
    }

    /// Space for the page, in physical pixels of the client area.
    pub fn content_bounds(&self) -> Bounds {
        self.0.read(|app| app.pixels(app.frame.content))
    }

    pub fn update(&mut self, view: &Snapshot) {
        let (title, look) = self.0.with(|app, cx| {
            app.show(view, cx);
            (app.title(), appearance(app))
        });
        self.0.set_fullscreen(view.fills_screen());
        self.0.set_title(&title);
        self.0.set_appearance(look);
    }

    pub fn focus_address(&mut self) {
        self.0.with(|app, cx| app.focus_address(cx));
    }

    pub fn focus_find(&mut self) {
        self.0.with(|app, cx| app.focus_find(cx));
    }

    pub fn open_menu(&mut self) {
        self.0.with(|_, cx| cx.send(Msg::AppMenu));
    }

    pub fn show_panel(&mut self, panel: Panel) {
        self.0.with(|_, cx| match panel {
            Panel::TabSearch => cx.send(Msg::TabSearch),
            Panel::Import => cx.send(Msg::Import),
            Panel::ClearData => cx.send(Msg::Form(Subject::ClearData)),
        });
    }

    pub fn open_page_menu(&mut self, page: &PageMenu) {
        self.0.with(|app, cx| {
            let menu = app.page_menu(page);
            app.open_menu_from_page(menu, page.keyboard, cx);
        });
    }

    pub fn copy(&self, text: &str) {
        self.0.copy(text);
    }

    /// Shows a password that Windows agreed to, for a short time.
    pub fn show_password(&self, id: u64, text: &str) {
        self.0.with(|app, cx| app.show_password(id, text, cx));
    }

    /// Nothing is copied, and the answer is false, if Windows could keep or upload it.
    pub fn copy_password(&self, text: &str) -> bool {
        self.0.copy_secret(text, COPIED)
    }

    /// Lends the password in the open form of an account. It is part of no command.
    pub fn typed_password<R>(&self, take: impl FnOnce(&str) -> R) -> Option<R> {
        self.0.read(|app| app.typed_password(take))
    }

    /// Whether an open form has text that was not saved, such as a new password.
    pub fn has_typed_form(&self) -> bool {
        self.0.read(|app| app.has_typed_form())
    }

    /// Writes a new password into that form.
    pub fn fill_password(&self, text: &str) {
        self.0.with(|app, _| app.fill_password(text));
    }

    /// Gives the keyboard to a page of our own.
    pub fn focus_content(&self) {
        self.0.with(|app, cx| app.focus_content(cx));
    }

    pub fn destroy(&mut self) {
        self.0.destroy();
    }
}
