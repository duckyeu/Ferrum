//! Ferrum's own pages. They are drawn by the shell, so there is no privileged HTML and
//! nothing a web page could reach.
mod downloads;
mod error;
mod history;
pub mod library;
mod newtab;
pub mod passwords;
mod performance;
pub mod settings;
mod updates;

pub use performance::{bytes, site};

use crate::app::{PAGE, Shell};
use crate::theme::{BODY, TITLE};
use crate::widgets::View;
use ferrum_contract::Page;
use ferrum_ui::access::Role;
use ferrum_ui::geom::Edges;
use ferrum_ui::layout::{Align, FILL};

/// Space around the column of a page.
pub const TOP: f32 = 32.0;

impl Shell {
    pub fn local_page(&mut self, ui: &mut View) {
        match self.page() {
            Page::Web => {}
            Page::NewTab => self.new_tab_page(ui),
            Page::Settings => self.settings_page(ui),
            Page::History => self.history_page(ui),
            Page::Bookmarks => self.library_page(ui),
            Page::Downloads => self.downloads_page(ui),
            Page::Performance => self.performance_page(ui),
            Page::Passwords => self.passwords_page(ui),
            Page::Error => self.error_page(ui),
        }
    }

    /// A scrolling column with a readable width.
    fn column(&mut self, ui: &mut View, width: f32, build: impl FnOnce(&mut Self, &mut View)) {
        let room = (self.frame.content.w - 48.0).max(200.0);
        ui.column()
            .id(PAGE)
            .size(FILL, FILL)
            .scroll_y()
            .align(Align::Center)
            .a11y(|a| {
                a.role = Role::Main;
                a.automation = Some("page");
            })
            .children(|ui| {
                ui.column()
                    .w(width.min(room))
                    .pad(Edges::new(0.0, TOP, 0.0, 40.0))
                    .children(|ui| build(self, ui));
            });
    }

    /// Width of a group of settings, which the column gives all it has.
    fn group_width(&self) -> f32 {
        720.0_f32.min((self.frame.content.w - 48.0).max(200.0))
    }

    fn page_title(&self, ui: &mut View, title: &str, note: &str) {
        let c = self.c;
        ui.text(title, TITLE, c.text)
            .a11y(|a| {
                a.role = Role::Heading;
                a.level = Some(1);
            })
            .done();
        if !note.is_empty() {
            ui.text(note, BODY, c.soft).done();
        }
    }
}
