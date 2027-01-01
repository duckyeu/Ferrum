//! Refuses requests of pages to known trackers. Chromium asks on its IO thread for every
//! request, so this only compares short texts and never waits for the UI thread.
use crate::client::Target;
use crate::events::Notice;
use cef::*;
use ferrum_core::navigation::{bare_host, host};
use ferrum_core::trackers::is_tracker;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, RwLock};

/// The same for all pages of this process.
struct Rules {
    on: AtomicBool,
    unprotected: RwLock<Arc<HashSet<String>>>,
}

static RULES: LazyLock<Rules> = LazyLock::new(|| Rules {
    on: AtomicBool::new(false),
    unprotected: RwLock::default(),
});

/// Takes over the settings. Running requests are not affected.
pub fn set_rules(on: bool, unprotected: &Arc<HashSet<String>>) {
    RULES.on.store(on, Ordering::Release);
    {
        let list = RULES.unprotected.read().unwrap_or_else(|e| e.into_inner());
        if Arc::ptr_eq(&list, unprotected) {
            return;
        }
    }
    // Never call a Chromium preference setter while holding an IO-thread lock.
    if !crate::prefs::cookie_exceptions(unprotected) {
        return;
    }
    *RULES.unprotected.write().unwrap_or_else(|e| e.into_inner()) = unprotected.clone();
}

/// What the page of one tab was refused.
#[derive(Default)]
pub struct Shield {
    page: RwLock<String>,
    blocked: AtomicU32,
    /// A notice is on its way. Many refusals become one repaint.
    told: AtomicBool,
}

impl Shield {
    /// A new page starts here. Its requests can arrive before the address changes.
    pub fn begin(&self, url: &str) {
        let host = host(url).unwrap_or_default();
        *self.page.write().unwrap_or_else(|e| e.into_inner()) = host.to_owned();
        self.blocked.store(0, Ordering::Release);
    }

    /// Going back can bring a page without asking first.
    pub fn arrive(&self, url: &str) {
        let same = {
            let page = self.page.read().unwrap_or_else(|e| e.into_inner());
            Some(page.as_str()) == host(url)
        };
        if !same {
            self.begin(url);
        }
    }

    pub fn count(&self) -> u32 {
        self.told.store(false, Ordering::Release);
        self.blocked.load(Ordering::Acquire)
    }

    fn refuses(&self, url: &str, rules: &Rules) -> bool {
        let Some(host) = host(url) else { return false };
        let page = self.page.read().unwrap_or_else(|e| e.into_inner());
        // A permission can change in a different tab or while this page is
        // backgrounded. Resolve exceptions against the current rules only
        // for requests that actually match the blocklist.
        is_tracker(host.trim_end_matches('.'), page.trim_end_matches('.'))
            && !rules
                .unprotected
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .contains(bare_host(&page))
    }
}

wrap_resource_request_handler! {
    pub struct Filter { target: Target }
    impl ResourceRequestHandler {
        fn on_before_resource_load(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            request: Option<&mut Request>, _callback: Option<&mut Callback>) -> ReturnValue {
            if !crate::prefs::ready() { return ReturnValue::CANCEL; }
            let shield = &self.target.shield;
            let refused = request.is_some_and(|request| {
                shield.refuses(&CefString::from(&request.url()).to_string(), &RULES)
            });
            if !refused {
                return ReturnValue::CONTINUE;
            }
            shield.blocked.fetch_add(1, Ordering::AcqRel);
            if !shield.told.swap(true, Ordering::AcqRel) {
                self.target.send(Notice::Blocked);
            }
            ReturnValue::CANCEL
        }
    }
}

/// Whether requests have to be looked at. The page itself is never refused.
pub fn watches(frame: Option<&mut Frame>, navigation: i32) -> bool {
    !crate::prefs::ready()
        || (RULES.on.load(Ordering::Acquire)
            && !(navigation != 0 && frame.is_some_and(|f| f.is_main() != 0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_tabs_see_revocation_without_a_reload() {
        let rules = Rules {
            on: AtomicBool::new(true),
            unprotected: RwLock::new(Arc::new(HashSet::from(["example.test".into()]))),
        };
        let other_tab = Shield::default();
        other_tab.begin("https://www.example.test/");
        let tracker = "https://cdn.doubleclick.net./pixel";
        assert!(!other_tab.refuses(tracker, &rules));
        *rules.unprotected.write().unwrap() = Arc::default();
        assert!(other_tab.refuses(tracker, &rules));
        assert!(!other_tab.refuses("https://asset.example.test/image", &rules));
    }
}
