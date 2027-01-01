//! Questions of pages, what sites may do, and sound.
use super::Application;
use crate::{permissions, sound};
use ferrum_contract::{Answer, Asked, Command, Page, Permission, TabId};
use ferrum_core::navigation::{WebUrl, origin};

impl Application {
    /// Shows the first question of a page, or takes it away.
    pub(super) fn asked(&mut self, id: TabId) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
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

    /// Returns whether a page gets the keyboard back.
    pub(super) fn answer(&mut self, number: u64, answer: &Answer) -> bool {
        let id = self.tabs.active();
        let Some(view) = self.views.get(&id) else {
            return false;
        };
        let Some(question) = view.asks().answer(number, answer) else {
            return false;
        };
        if question.kind == Asked::Leave && *answer != Answer::Yes {
            view.stays();
        }
        if matches!(question.kind, Asked::Permissions { .. }) {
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
        self.page_left(id);
        if id == self.tabs.active() {
            self.command(Command::Submit(next.into_string()));
        } else {
            self.sync(false);
        }
    }

    /// A page was replaced or closed.
    pub(super) fn page_left(&mut self, id: TabId) {
        self.tabs.set_audible(id, false);
        let (tabs, views) = (self.tabs.snapshot(), &self.views);
        permissions::left(|site| {
            let mut open = tabs.tabs.iter().filter(|t| views.contains_key(&t.id));
            open.any(|t| t.page == Page::Web && origin(&t.url) == Some(site))
        });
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
