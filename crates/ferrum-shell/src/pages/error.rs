//! A page that could not be shown.
use crate::app::{Msg, PAGE, Shell};
use crate::omnibox::readable;
use crate::theme::{BODY, LARGE, SMALL, TITLE};
use crate::widgets::{View, button};
use ferrum_contract::Command;
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::geom::Edges;
use ferrum_ui::layout::{Align, FILL};
use ferrum_ui::shape::Icon;

impl Shell {
    pub fn error_page(&mut self, ui: &mut View) {
        let c = self.c;
        let Some(tab) = self.selected() else { return };
        let area = self.frame.content;
        let width = 560.0_f32.min(area.w - 48.0).max(200.0);
        let above = (area.h * 0.22).clamp(28.0, 220.0).round();
        ui.column()
            .id(PAGE)
            .size(FILL, FILL)
            .scroll_y()
            .align(Align::Center)
            .pad(Edges::new(0.0, above, 0.0, 32.0))
            .a11y(|a| {
                a.role = Role::Main;
                a.automation = Some("page");
            })
            .children(|ui| {
                ui.column().w(width).gap(8.0).children(|ui| {
                    ui.icon(Icon::Warning, 24.0, c.warn)
                        .align_self(Align::Start)
                        .done();
                    ui.text(&tab.title, TITLE, c.text)
                        .a11y(|a| {
                            a.role = Role::Heading;
                            a.level = Some(1);
                        })
                        .done();
                    let text = tab
                        .error
                        .as_deref()
                        .unwrap_or("This page could not be loaded.");
                    ui.paragraph(text, LARGE, c.soft).done();
                    if tab.offer_http {
                        let text = "Ferrum asked for an encrypted connection. Without one, others \
                                    in the network can read and change what this site sends you.";
                        ui.paragraph(text, BODY, c.soft).done();
                    }
                    if !tab.url.is_empty() {
                        ui.paragraph(readable(&tab.url).0, SMALL, c.faint).done();
                    }
                    ui.row()
                        .gap(8.0)
                        .pad(Edges::new(0.0, 16.0, 0.0, 0.0))
                        .children(|ui| {
                            // A page that came from a form cannot be asked for again.
                            if !tab.url.is_empty() {
                                button(
                                    ui,
                                    &c,
                                    Id::new("error.retry"),
                                    "Try again",
                                    true,
                                    Msg::Do(Command::Reload),
                                );
                            }
                            if tab.offer_http {
                                button(
                                    ui,
                                    &c,
                                    Id::new("error.http"),
                                    "Open without encryption",
                                    false,
                                    Msg::Do(Command::UseHttp),
                                );
                            }
                            if tab.can_go_back {
                                button(
                                    ui,
                                    &c,
                                    Id::new("error.back"),
                                    "Go back",
                                    false,
                                    Msg::Do(Command::Back),
                                );
                            }
                            if tab.url.is_empty() && !tab.can_go_back {
                                ui.text("Enter an address to continue.", BODY, c.soft)
                                    .done();
                            }
                        });
                });
            });
    }
}
