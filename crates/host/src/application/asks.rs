//! Questions of pages, what sites may do, and sound.
use super::Application;
use crate::{permissions, sound};
use ferrum_contract::{Answer, Asked, Command, Page, Permission, TabId};
use ferrum_core::navigation::{WebUrl, origin};

impl Application {
    /// Shows the first question of a page, or takes it away.
    pub(super) fn asked(&mut self, id: TabId) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        view.go_on();
        let question = view.asks().first();
        if let Some(question) = &question {
            view.leave_fullscreen();
            self.tabs.set_fullscreen(id, false);
            if question.kind == Asked::Leave && id != self.tabs.active() {
                // Closing waits for this answer, so it has to be visible.
                self.tabs.dispatch(Command::Select(id));
            }
        }
        self.tabs.set_question(id, question);
        self.window.update(self.tabs.snapshot());
        self.place_views();
    }

    /// A page that closes may have asked about unsaved changes before, in a tab that is
    /// not in front. Nothing else goes on until that is answered.
    pub(super) fn show_objection(&mut self, id: TabId) {
        let asks = |v: &crate::web::WebView| v.asks().first().is_some_and(|q| q.holds_page());
        if self.views.get(&id).is_some_and(asks) {
            self.asked(id);
            self.window.focus_content();
        }
    }

    /// Returns whether a page gets the keyboard back.
    pub(super) fn answer(&mut self, number: u64, answer: &Answer) -> bool {
        let id = self.tabs.active();
        let Some(view) = self.views.get_mut(&id) else {
            return false;
        };
        let first = view.asks().first();
        if *answer == Answer::Yes
            && first.is_some_and(|q| q.id == number && q.kind == Asked::Leave)
            && view.leave()
        {
            return false;
        }
        // Without one the window shows a question that is gone, and has to follow.
        let question = view.asks().answer(number, answer);
        let kind = question.as_ref().map(|q| &q.kind);
        if kind == Some(&Asked::Leave) && *answer != Answer::Yes {
            view.stays();
        }
        if matches!(kind, Some(Asked::Permissions { .. })) {
            self.refresh_grants();
        }
        self.asked(id);
        self.tabs.tab(id).is_some_and(|t| t.question.is_none())
    }

    pub(super) fn reset_permission(&mut self, what: Option<Permission>) {
        let page = self.tabs.tab(self.tabs.active());
        let url = page.filter(|t| t.page == Page::Web).map(|t| t.url.clone());
        if let Some(site) = url.as_deref().and_then(origin) {
            let text = if permissions::reset(site, what) {
                "The site has to ask again. Reload it to end what it uses now."
            } else {
                "This could not be changed."
            };
            self.refresh_grants();
            self.tabs.set_status(text);
        }
    }

    pub(super) fn refresh_grants(&mut self) {
        let pages: Vec<(TabId, Vec<_>)> = self
            .tabs
            .snapshot()
            .tabs
            .iter()
            .filter(|t| t.page == Page::Web && self.views.contains_key(&t.id))
            .map(|t| (t.id, permissions::grants(&t.url)))
            .collect();
        for (id, grants) in pages {
            self.tabs.set_grants(id, grants.into());
        }
    }

    /// Continues with a new browser, because a page that never stops holds the old one.
    /// Chromium ends the process of the old one only if no other page uses it.
    pub(super) fn stuck(&mut self, id: TabId, next: WebUrl) {
        let Some(mut view) = self.views.remove(&id) else {
            return;
        };
        view.tear_down();
        self.retired.push(view);
        self.tabs.discard_confirmed(id);
        self.page_gone(id);
        if id == self.tabs.active() {
            self.command(Command::Submit(next.into_string()));
        } else {
            self.sync(false);
        }
    }

    /// A page was closed or could not load.
    pub(super) fn page_gone(&mut self, id: TabId) {
        self.tabs.set_audible(id, false);
        self.page_left();
    }

    /// The address of a tab changed, perhaps within the same page.
    pub(super) fn page_left(&mut self) {
        let (tabs, views) = (&self.tabs, &self.views);
        permissions::left(|site| tabs.shows(site, |id| views.contains_key(&id)));
        self.refresh_grants();
    }

    /// Chromium says when a page starts to play, but not when it stops.
    pub(super) fn audible(&mut self, id: TabId) {
        self.tabs.set_audible(id, true);
    }

    pub(super) fn listen(&mut self) {
        if self.tabs.is_audible() {
            self.sound.listen(&self.bus);
        }
    }

    /// Takes the signs away once Windows plays nothing. No answer changes nothing.
    pub(super) fn silent(&mut self, playing: Option<bool>) {
        match playing {
            Some(true) => return,
            Some(false) => self.tabs.hush(),
            None => {}
        }
        self.sound = sound::Ears::default();
    }
}
