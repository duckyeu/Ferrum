//! The menu for a place on a web page. Chromium says what is there, and the shell shows
//! a menu of its own. The page never learns that or what was chosen.
use crate::client::Target;
use crate::events::Notice;
use cef::sys::cef_context_menu_edit_state_flags_t as Can;
use cef::*;
use ferrum_contract::{Media, PageAction, PageMenu};
use ferrum_core::navigation::{WebUrl, clean_title};
use std::sync::atomic::Ordering;

/// Longest text that is sent to a search engine.
const LONGEST_SEARCH: usize = 1000;

pub struct Context {
    pub menu: PageMenu,
    /// As the page wrote it, which can also be a mail address.
    link: String,
    media: String,
    selection: String,
    frame: Frame,
}

/// What the application does for a choice that concerns more than the page.
pub enum Wish {
    Nothing,
    Open { url: WebUrl, background: bool },
    Copy(String),
    Save(WebUrl),
    Search(String),
    Inspect(Point),
}

impl Context {
    pub fn act(&self, action: PageAction) -> Wish {
        let frame = Some(&self.frame).filter(|f| f.is_valid() != 0);
        let edit = |run: fn(&Frame)| {
            if let Some(frame) = frame {
                run(frame);
            }
            Wish::Nothing
        };
        let web =
            |text: &str, wish: fn(WebUrl) -> Wish| WebUrl::parse(text).map_or(Wish::Nothing, wish);
        match action {
            PageAction::OpenLink | PageAction::OpenMedia => {
                let text = if action == PageAction::OpenLink {
                    &self.link
                } else {
                    &self.media
                };
                web(text, |url| Wish::Open {
                    url,
                    background: false,
                })
            }
            PageAction::OpenLinkInBackground => web(&self.link, |url| Wish::Open {
                url,
                background: true,
            }),
            PageAction::CopyLink => Wish::Copy(self.link.clone()),
            PageAction::CopyMediaAddress => Wish::Copy(self.media.clone()),
            PageAction::SaveLink => web(&self.link, Wish::Save),
            PageAction::SaveMedia => web(&self.media, Wish::Save),
            PageAction::Search => Wish::Search(self.selection.clone()),
            PageAction::Inspect => Wish::Inspect(Point {
                x: self.menu.x,
                y: self.menu.y,
            }),
            PageAction::Undo => edit(Frame::undo),
            PageAction::Redo => edit(Frame::redo),
            PageAction::Cut => edit(Frame::cut),
            PageAction::Copy => edit(Frame::copy),
            PageAction::Paste => edit(Frame::paste),
            PageAction::PastePlain => edit(Frame::paste_and_match_style),
            PageAction::SelectAll => edit(Frame::select_all),
        }
    }
}

/// One line for a menu.
fn short(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().take(12).collect();
    let line = clean_title(&words.join(" "));
    if line.is_empty() {
        return None;
    }
    let mut start: String = line.chars().take(28).collect();
    if start.len() < line.len() || text.split_whitespace().count() > words.len() {
        start.push('…');
    }
    Some(start)
}

wrap_context_menu_handler! {
    pub struct Handler { target: Target }
    impl ContextMenuHandler {
        fn on_before_context_menu(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>, model: Option<&mut MenuModel>) {
            let keyboard = self.target.menu_key.swap(false, Ordering::AcqRel);
            // Without entries Chromium shows no menu of its own.
            if let Some(model) = model { model.clear(); }
            let (Some(frame), Some(params)) = (frame, params) else { return };
            let text = |value: CefStringUserfree| CefString::from(&value).to_string();
            let link = text(params.unfiltered_link_url());
            let media = text(params.source_url());
            let selection = text(params.selection_text());
            let kind = match params.media_type() {
                ContextMenuMediaType::IMAGE if params.has_image_contents() != 0 => Some(Media::Image),
                ContextMenuMediaType::VIDEO => Some(Media::Video),
                ContextMenuMediaType::AUDIO => Some(Media::Audio),
                _ => None,
            }.filter(|_| !media.is_empty());
            let flags = params.edit_state_flags().as_ref().0;
            let can = |flag: Can| flags & flag.0 != 0;
            let editable = params.is_editable() != 0;
            let menu = PageMenu {
                x: params.xcoord(),
                y: params.ycoord(),
                keyboard,
                link: !link.is_empty(),
                open_link: WebUrl::parse(&link).is_some(),
                media: kind,
                save_media: WebUrl::parse(&media).is_some(),
                selection: short(&selection),
                editable,
                undo: editable && can(Can::CM_EDITFLAG_CAN_UNDO),
                redo: editable && can(Can::CM_EDITFLAG_CAN_REDO),
                cut: editable && can(Can::CM_EDITFLAG_CAN_CUT),
                copy: can(Can::CM_EDITFLAG_CAN_COPY),
                paste: editable && can(Can::CM_EDITFLAG_CAN_PASTE),
                select_all: can(Can::CM_EDITFLAG_CAN_SELECT_ALL),
            };
            let words = selection.split_whitespace().collect::<Vec<_>>().join(" ");
            self.target.send(Notice::Context(Box::new(Context {
                menu,
                link,
                media,
                selection: words.chars().take(LONGEST_SEARCH).collect(),
                frame: frame.clone(),
            })));
        }
    }
}
