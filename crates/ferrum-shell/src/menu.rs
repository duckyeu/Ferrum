use crate::platform;
use ferrum_contract::{Command::*, Layout, Lifecycle, Page, Snapshot, TabId};
use windows_sys::Win32::Foundation::HWND;

pub fn open(
    hwnd: HWND,
    view: &Snapshot,
    target: Option<TabId>,
    position: (i32, i32),
) -> Option<ferrum_contract::Command> {
    let mut items = Vec::new();
    if let Some(tab) = target.and_then(|id| view.tabs.iter().find(|t| t.id == id)) {
        let id = tab.id;
        items.push(Some((
            if tab.pinned { "Unpin tab" } else { "Pin tab" },
            TogglePin(id),
        )));
        items.push(Some(("Duplicate tab", Duplicate(id))));
        if tab.page == Page::Web {
            items.push(Some((
                if tab.muted { "Unmute tab" } else { "Mute tab" },
                ToggleMute(id),
            )));
            if tab.lifecycle == Lifecycle::Background && !tab.pinned && !tab.loading {
                items.push(Some(("Discard tab…", Discard(id))));
            }
        }
        items.push(None);
        items.push(Some(("Close tab", CloseTab(id))));
    } else {
        items.extend([
            Some(("New tab\tCtrl+T", NewTab)),
            Some(("New private window\tCtrl+Shift+N", NewPrivateWindow)),
            None,
            Some(("History\tCtrl+H", Open(Page::History))),
            Some(("Bookmarks\tCtrl+Shift+O", Open(Page::Bookmarks))),
            Some(("Performance", Open(Page::Performance))),
            None,
            Some((
                if view.settings.layout == Layout::Horizontal {
                    "Vertical tabs\tCtrl+Shift+A"
                } else {
                    "Horizontal tabs\tCtrl+Shift+A"
                },
                ToggleLayout,
            )),
            Some(("Settings\tCtrl+,", Open(Page::Settings))),
        ]);
        if view.selected().is_some_and(|tab| tab.page == Page::Web) {
            items.extend([
                None,
                Some(("Zoom in\tCtrl++", ZoomIn)),
                Some(("Zoom out\tCtrl+-", ZoomOut)),
                Some(("Actual size\tCtrl+0", ZoomReset)),
                Some(("Print…\tCtrl+P", Print)),
            ]);
        }
    }
    if view.can_reopen {
        items.push(Some(("Reopen closed tab\tCtrl+Shift+T", Reopen)));
    }
    if target.is_none() {
        items.extend([None, Some(("Close window\tAlt+F4", CloseWindow))]);
    }
    platform::popup(hwnd, position, &items)
}
