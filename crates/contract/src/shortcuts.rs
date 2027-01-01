use crate::{Command, Page, Panel};

/// Windows virtual key codes. AltGr and system shortcuts must pass through.
pub fn shortcut(key: u32, ctrl: bool, shift: bool, alt: bool) -> Option<Command> {
    use Command::*;
    Some(match (ctrl, shift, alt, key) {
        (true, false, false, 0x4c) | (false, false, false, 0x75) | (false, false, true, 0x44) => {
            FocusAddress
        }
        (false, false, false, 0x79) | (false, false, true, 0x46) => ShowMenu,
        (false, false, false, 0x7b) | (true, true, false, 0x49) => ToggleTools,
        (false, false, false, 0x7a) => ToggleFullscreen,
        (true, false, false, 0x54) => NewTab,
        (true, false, false, 0x46) => ShowFind,
        (false, _, false, 0x72) => FindNext { forward: !shift },
        (true, true, false, 0x54) => Reopen,
        (true, true, false, 0x4e) => NewPrivateWindow,
        (true, false, false, 0x57 | 0x73) => CloseActive,
        (true, false, false, 0x09 | 0x22) => Cycle(1),
        (true, true, false, 0x09) | (true, false, false, 0x21) => Cycle(-1),
        (true, false, false, 0x31..=0x38) => SelectIndex((key - 0x31) as usize),
        (true, false, false, 0x39) => SelectIndex(usize::MAX),
        (true, false, false, 0x52) | (false, false, false, 0x74) => Reload,
        (true, true, false, 0x52) | (true, false, false, 0x74) => ReloadIgnoringCache,
        (false, false, true, 0x25) => Back,
        (false, false, true, 0x27) => Forward,
        (true, false, false, 0x44) => ToggleBookmark,
        (true, false, false, 0x4a) => Open(Page::Downloads),
        (true, false, false, 0x48) => Open(Page::History),
        (true, true, false, 0x4f) => Open(Page::Bookmarks),
        (true, false, false, 0xbc) => Open(Page::Settings),
        (true, true, false, 0x41) => Show(Panel::TabSearch),
        (true, true, false, 0xbc) => ToggleLayout,
        (true, false, false, 0x50) => Print,
        (true, _, false, 0xbb | 0x6b) => ZoomIn,
        (true, false, false, 0xbd | 0x6d) => ZoomOut,
        (true, false, false, 0x30 | 0x60) => ZoomReset,
        (true, true, false, 0x2e) => Show(Panel::ClearData),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn respects_keyboard_layouts_and_os_commands() {
        for key in 0..=255 {
            assert!(shortcut(key, true, false, true).is_none());
        }
        assert_eq!(shortcut(0x73, false, false, true), None);
        assert_eq!(
            shortcut(0x4c, true, false, false),
            Some(Command::FocusAddress)
        );
        assert_eq!(shortcut(0x54, true, true, false), Some(Command::Reopen));
        assert_eq!(shortcut(0x79, false, false, false), Some(Command::ShowMenu));
        assert_eq!(shortcut(0x79, false, true, false), None);
        assert_eq!(shortcut(0x46, true, false, false), Some(Command::ShowFind));
        assert_eq!(
            shortcut(0x72, false, true, false),
            Some(Command::FindNext { forward: false })
        );
        assert_eq!(
            shortcut(0x39, true, false, false),
            Some(Command::SelectIndex(usize::MAX))
        );
    }
}
