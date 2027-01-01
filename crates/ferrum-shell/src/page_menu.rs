//! The menu for a place on a web page. It lists only what can be done there.
use crate::app::{Msg, Shell};
use crate::menu::{Item, Menu};
use ferrum_contract::{Command, Media, PageAction, PageMenu};
use ferrum_core::bangs;
use ferrum_ui::Id;
use ferrum_ui::geom::rect;
use ferrum_ui::scene::Side;
use ferrum_ui::shape::Icon;

impl Shell {
    pub fn page_menu(&self, page: &PageMenu) -> Menu {
        let act = |action| Msg::Do(Command::InPage(action));
        let item = |icon, label: &str, keys, action| Item::new(icon, label, keys, act(action));
        let plain = |label: &str, action| Item::plain(label, act(action));
        let mut groups: Vec<Vec<Item>> = Vec::new();
        if page.link {
            let mut group = Vec::new();
            if page.open_link {
                group.push(item(
                    Icon::Open,
                    "Open link in new tab",
                    "",
                    PageAction::OpenLink,
                ));
                group.push(plain(
                    "Open link in background tab",
                    PageAction::OpenLinkInBackground,
                ));
                group.push(item(Icon::Download, "Save link", "", PageAction::SaveLink));
            }
            group.push(item(Icon::Copy, "Copy link", "", PageAction::CopyLink));
            groups.push(group);
        }
        if let Some(media) = page.media {
            let (open, save, copy) = match media {
                Media::Image => ("Open image in new tab", "Save image", "Copy image address"),
                Media::Video => ("Open video in new tab", "Save video", "Copy video address"),
                Media::Audio => ("Open audio in new tab", "Save audio", "Copy audio address"),
            };
            let mut group = Vec::new();
            if page.save_media {
                group.push(plain(open, PageAction::OpenMedia));
                group.push(item(Icon::Download, save, "", PageAction::SaveMedia));
            }
            group.push(item(Icon::Copy, copy, "", PageAction::CopyMediaAddress));
            groups.push(group);
        }
        let undo = [
            (page.undo, "Undo", "Ctrl+Z", PageAction::Undo),
            (page.redo, "Redo", "Ctrl+Y", PageAction::Redo),
        ];
        let bare = !page.link && page.media.is_none() && !page.editable;
        let edit = [
            (page.cut, "Cut", "Ctrl+X", PageAction::Cut),
            (
                page.copy && (page.editable || page.selection.is_some()),
                "Copy",
                "Ctrl+C",
                PageAction::Copy,
            ),
            (page.paste, "Paste", "Ctrl+V", PageAction::Paste),
            (
                page.paste,
                "Paste without formatting",
                "Ctrl+Shift+V",
                PageAction::PastePlain,
            ),
            (
                page.select_all && (page.editable || page.selection.is_some()),
                "Select all",
                "Ctrl+A",
                PageAction::SelectAll,
            ),
        ];
        for list in [&undo[..], &edit[..]] {
            let entries = list.iter().filter(|e| e.0);
            groups.push(
                entries
                    .map(|&(_, label, keys, action)| match action {
                        PageAction::Copy => item(Icon::Copy, label, keys, action),
                        _ => Item::keyed(label, keys, act(action)),
                    })
                    .collect(),
            );
        }
        if let Some(text) = &page.selection {
            let engine = bangs::name(self.view.settings.search, &self.view.search_template);
            let label = format!("Search {engine} for “{text}”");
            groups.push(vec![item(Icon::Search, &label, "", PageAction::Search)]);
        }
        if bare && page.selection.is_none() {
            let tab = self.selected();
            let send =
                |icon, label: &str, keys, command| Item::new(icon, label, keys, Msg::Do(command));
            let mut group = Vec::new();
            if tab.is_some_and(|t| t.can_go_back) {
                group.push(send(Icon::Back, "Back", "Alt+Left", Command::Back));
            }
            if tab.is_some_and(|t| t.can_go_forward) {
                group.push(send(
                    Icon::Forward,
                    "Forward",
                    "Alt+Right",
                    Command::Forward,
                ));
            }
            group.push(send(Icon::Reload, "Reload", "Ctrl+R", Command::Reload));
            groups.push(group);
            let mut group = vec![
                send(Icon::Search, "Find on page", "Ctrl+F", Command::ShowFind),
                send(Icon::Print, "Print…", "Ctrl+P", Command::Print),
            ];
            if self.view.fills_screen() {
                group.push(send(
                    Icon::Window,
                    "Leave full screen",
                    "F11",
                    Command::ToggleFullscreen,
                ));
            }
            groups.push(group);
        }
        groups.push(vec![Item::keyed("Inspect", "", act(PageAction::Inspect))]);
        let mut items = Vec::new();
        for group in groups.into_iter().filter(|g| !g.is_empty()) {
            if !items.is_empty() {
                items.push(Item::Line);
            }
            items.extend(group);
        }
        let at = self.frame.content;
        Menu {
            label: "Page menu",
            items,
            anchor: rect(at.x + page.x as f32, at.y + page.y as f32, 0.0, 0.0),
            side: Side::Bottom,
            origin: Id::NONE,
        }
    }
}
