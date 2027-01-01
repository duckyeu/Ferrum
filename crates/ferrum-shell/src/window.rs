//! The browser window as the host sees it.
use crate::app::{Msg, Shell};
use crate::form::Subject;
use crate::theme::System;
use ferrum_contract::{Bounds, CommandSink, Panel, Snapshot};
use ferrum_ui::geom::size;
use ferrum_ui::win::{self, Appearance, Options, w};
use std::io;

pub struct Window(win::Window<Shell>);

fn appearance(app: &Shell) -> Appearance {
    Appearance {
        dark: app.c.dark,
        background: app.c.chrome,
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
            Panel::ClearData => cx.send(Msg::Form(Subject::ClearData)),
        });
    }

    /// Gives the keyboard to a page of our own.
    pub fn focus_content(&self) {
        self.0.with(|app, cx| app.focus_content(cx));
    }

    pub fn destroy(&mut self) {
        self.0.destroy();
    }
}
