//! What Ferrum keeps away from the page, and the one click that stops it for a site.
use crate::app::{Msg, Shell};
use crate::menu::{Item, Menu};
use crate::theme::SMALL;
use crate::widgets::View;
use ferrum_contract::{Command, Page, Tab};
use ferrum_core::navigation::{bare_host, host};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::geom::Edges;
use ferrum_ui::runtime::Cx;
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

pub const SHIELD: Id = Id::new("shield");

impl Shell {
    fn shield_note(&self, tab: &Tab) -> String {
        if tab.unprotected {
            return "Protection is off for this site".into();
        }
        if !self.view.settings.block_trackers {
            return "Trackers are not blocked".into();
        }
        match tab.blocked {
            0 => "No trackers blocked".into(),
            1 => "1 tracker request blocked".into(),
            n => format!("{n} tracker requests blocked"),
        }
    }

    /// Part of the address field while a web page is shown.
    pub fn shield(&self, ui: &mut View, tab: &Tab, height: f32, count: bool) {
        let c = self.c;
        let fill = ui.tint(SHIELD, Color::CLEAR, c.hover, c.press);
        let note = self.shield_note(tab);
        let on = self.view.settings.block_trackers && !tab.unprotected;
        let ink = if on { c.soft } else { c.faint.fade(0.6) };
        ui.row()
            .id(SHIELD)
            .h(height)
            .min_w(28.0)
            .radius(height / 2.0)
            .pad(Edges::xy(6.0, 0.0))
            .gap(4.0)
            .fill(fill)
            .on_click(Msg::ShieldMenu)
            .hint(&note)
            .stop(true)
            .a11y(|a| {
                a.role = Role::Button;
                a.label = Some(format!("Site protection, {note}").into());
                a.automation = Some("shield");
            })
            .children(|ui| {
                ui.icon(Icon::Shield, 15.0, ink).done();
                if on && count && tab.blocked > 0 {
                    ui.text(&tab.blocked.to_string(), SMALL, c.soft).done();
                }
            });
    }

    pub fn shield_menu(&self, cx: &Cx<Msg>) -> Option<Menu> {
        let tab = self.selected().filter(|t| t.page == Page::Web)?;
        let name = bare_host(host(&tab.url)?);
        let (icon, label) = if tab.unprotected {
            (Icon::Check, format!("Protect again on {name}"))
        } else {
            (Icon::Close, format!("Turn off for {name}"))
        };
        let items = vec![
            Item::new(Icon::Shield, self.shield_note(tab), "", Msg::ToastDone(0)).enabled(false),
            Item::new(icon, label, "", Msg::Do(Command::ToggleProtection)),
            Item::Line,
            Item::new(
                Icon::Trash,
                "Clear cookies and data of this site",
                "",
                Msg::Do(Command::ClearSite),
            ),
            Item::new(
                Icon::Settings,
                "Privacy settings",
                "",
                Msg::Do(Command::Open(Page::Settings)),
            ),
        ];
        Some(Menu {
            label: "Site protection",
            items,
            anchor: cx.rect(SHIELD).unwrap_or_default(),
            side: Side::Bottom,
            origin: Id::NONE,
        })
    }
}
