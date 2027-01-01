//! The connection to a site and what it may do, behind the sign before the address.
use crate::app::{Msg, Shell};
use crate::menu::{Item, Menu};
use crate::widgets::View;
use ferrum_contract::{Access, Command, Page, Security};
use ferrum_core::asks::is_this_computer;
use ferrum_core::navigation::host;
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::runtime::Cx;
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

pub const SITE: Id = Id::new("site");

impl Shell {
    fn connection(&self) -> Option<(Icon, &'static str)> {
        let tab = self.selected().filter(|t| t.page == Page::Web)?;
        Some(match tab.security {
            Security::Https => (Icon::Lock, "The connection is encrypted"),
            _ if is_this_computer(&tab.url) => (Icon::Chip, "This page is from this computer"),
            _ => (Icon::Warning, "The connection is not encrypted"),
        })
    }

    /// The sign itself, as a button.
    pub fn site_button(&self, ui: &mut View, sign: (Icon, Color), size: f32) {
        let c = self.c;
        let fill = ui.tint(SITE, Color::CLEAR, c.hover, c.press);
        let text = self.connection().map_or("", |c| c.1);
        ui.stack()
            .id(SITE)
            .size(size + 9.0, size + 9.0)
            .radius((size + 9.0) / 2.0)
            .fill(fill)
            .on_click(Msg::SiteInfo)
            .hint(&format!("About this site\n{text}"))
            .stop(true)
            .a11y(|a| {
                a.role = Role::Button;
                a.label = Some(format!("About this site. {text}").into());
                a.automation = Some("site");
            })
            .children(|ui| ui.icon(sign.0, size, sign.1).done());
    }

    pub fn site_info(&self, cx: &Cx<Msg>) -> Option<Menu> {
        let tab = self.selected().filter(|t| t.page == Page::Web)?;
        let (icon, text) = self.connection()?;
        let note = |icon, text: String| Item::new(icon, text, "", Msg::ToastDone(0)).enabled(false);
        let mut items = vec![
            note(Icon::Globe, host(&tab.url)?.into()),
            note(icon, text.into()),
        ];
        if tab.capturing {
            let text = "Uses your camera, microphone or screen now";
            items.push(note(Icon::Camera, text.into()));
        }
        items.push(Item::Line);
        for grant in tab.grants.iter() {
            let (icon, name) = crate::question::name(grant.permission);
            let state = match grant.access {
                Access::Allowed => "allowed",
                Access::AllowedNow => "allowed this time",
                Access::Blocked => "blocked",
            };
            items.push(Item::new(
                icon,
                format!("{name}: {state}. Ask again"),
                "",
                Msg::Do(Command::ResetPermission(Some(grant.permission))),
            ));
        }
        match tab.grants.len() {
            0 => items.push(note(
                Icon::Info,
                "You allowed and blocked nothing here".into(),
            )),
            1 => {}
            _ => items.push(Item::plain(
                "Ask again for everything",
                Msg::Do(Command::ResetPermission(None)),
            )),
        }
        items.push(Item::Line);
        items.push(Item::new(
            Icon::Trash,
            "Clear cookies and data of this site",
            "",
            Msg::Do(Command::ClearSite),
        ));
        Some(Menu {
            label: "About this site",
            items,
            anchor: cx.rect(SITE).unwrap_or_default(),
            side: Side::Bottom,
            origin: Id::NONE,
        })
    }
}
