//! What a tab shows about its page beside the page itself. The host reports all of it.
use super::Tabs;
use crate::navigation::origin;
use ferrum_contract::{Grant, Page, Question, Tab, TabId};
use std::sync::Arc;

impl Tabs {
    fn with(&mut self, id: TabId, change: impl FnOnce(&mut Tab)) {
        if let Some(index) = self.index(id) {
            change(&mut self.view.tabs[index]);
        }
    }

    pub fn set_question(&mut self, id: TabId, question: Option<Arc<Question>>) {
        self.with(id, |tab| tab.question = question);
    }

    /// A page of this site is in one of these tabs, or one that could not load.
    pub fn shows(&self, site: &str, live: impl Fn(TabId) -> bool) -> bool {
        self.view.tabs.iter().any(|t| {
            matches!(t.page, Page::Web | Page::Error) && origin(&t.url) == Some(site) && live(t.id)
        })
    }

    pub fn set_grants(&mut self, id: TabId, grants: Arc<[Grant]>) {
        self.with(id, |tab| tab.grants = grants);
    }

    pub fn set_capturing(&mut self, id: TabId, on: bool) {
        self.with(id, |tab| tab.capturing = on);
    }

    pub fn set_audible(&mut self, id: TabId, on: bool) {
        self.with(id, |tab| tab.audible = on);
    }

    /// A tab plays something that Windows can hear.
    pub fn is_audible(&self) -> bool {
        self.view.tabs.iter().any(|t| t.audible && !t.muted)
    }

    /// Windows plays nothing. That says nothing about a muted tab, which keeps its state.
    pub fn hush(&mut self) {
        for tab in self.view.tabs.iter_mut().filter(|t| !t.muted) {
            tab.audible = false;
        }
    }
}

/// The page is gone, and everything it did with it.
pub(super) fn forget_page(tab: &mut Tab) {
    tab.question = None;
    tab.grants = Arc::default();
    tab.capturing = false;
    tab.audible = false;
}
