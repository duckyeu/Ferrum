//! Match CEF's main-frame request, visible navigation entry and completion.
//! Never infer GET from an absent POST body alone. A stale completion cannot
//! upgrade a later document, including a POST at the very same URL.
use crate::{navigation::WebUrl, profile::MAX_TRAIL};
use std::collections::VecDeque;

#[derive(Clone)]
pub struct Visit {
    /// Unique within the owning live browser. The host checks its generation first.
    pub serial: u64,
    pub url: WebUrl,
    pub safe_get: bool,
    pub position: Option<HistoryPosition>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HistoryPosition {
    pub index: usize,
    pub total: usize,
}

pub struct VisibleEntry {
    pub url: WebUrl,
    pub original: Option<WebUrl>,
    pub has_post: bool,
    pub position: Option<HistoryPosition>,
}

pub enum Failure {
    /// An older request ended after another navigation had begun.
    Superseded,
    /// Only a proven GET can be submitted as a new browser navigation.
    Show { retry: Option<WebUrl> },
}

struct Attempt {
    url: WebUrl,
    get: bool,
}

struct Document {
    visit: Visit,
    frame: String,
}

#[derive(Default)]
pub struct Navigations {
    serial: u64,
    pending: Option<Attempt>,
    document: Option<Document>,
    // Chromium can reactivate an existing RenderFrameHost from its back-forward
    // cache without OnBeforeBrowse. Remember only previously verified documents.
    verified: VecDeque<(String, WebUrl)>,
}

impl Navigations {
    pub fn current(&self) -> Option<&Visit> {
        self.document.as_ref().map(|doc| &doc.visit)
    }

    pub fn begin(&mut self, url: WebUrl, get: bool) {
        self.pending = Some(Attempt { url, get });
    }

    pub fn cancel(&mut self, url: Option<&WebUrl>) {
        if self.pending.as_ref().is_some_and(|p| Some(&p.url) == url) {
            self.pending = None;
        }
    }

    pub fn failure(&mut self, url: Option<&WebUrl>) -> Failure {
        let retry = if let Some(attempt) = &self.pending {
            if url != Some(&attempt.url) {
                return Failure::Superseded;
            }
            let retry = attempt.get.then(|| attempt.url.clone());
            self.pending = None;
            retry
        } else {
            self.current()
                .filter(|doc| Some(&doc.url) == url && doc.safe_get)
                .map(|doc| doc.url.clone())
        };
        Failure::Show { retry }
    }

    pub fn renderer_stopped(&mut self) -> Option<WebUrl> {
        let retry = if self.pending.is_none() {
            self.current()
                .filter(|doc| doc.safe_get)
                .map(|doc| doc.url.clone())
        } else {
            None
        };
        self.pending = None;
        self.document = None;
        self.verified.clear();
        retry
    }

    pub fn commit(&mut self, frame: String, url: WebUrl, entry: Option<VisibleEntry>) -> Visit {
        self.serial += 1;
        let method_verified = if let Some(attempt) = &self.pending {
            // A server-side redirect may preserve the original request URL.
            if attempt.url == url
                || entry.as_ref().and_then(|e| e.original.as_ref()) == Some(&attempt.url)
            {
                let get = attempt.get;
                self.pending = None;
                get
            } else {
                // A different navigation is underway. Do not consume its evidence.
                false
            }
        } else {
            // Fragment navigation and pushState have no new network request.
            self.document.as_ref().is_some_and(|old| {
                old.frame == frame && old.visit.safe_get && old.visit.url.same_origin(&url)
            }) || self
                .verified
                .iter()
                .any(|(key, address)| key == &frame && address == &url)
        };
        let position = entry
            .as_ref()
            .filter(|e| e.url == url)
            .and_then(|e| e.position);
        let safe_get = method_verified
            && !frame.is_empty()
            && entry.is_some_and(|e| !e.has_post && e.url == url);
        self.verified.retain(|(key, _)| key != &frame);
        if safe_get {
            if self.verified.len() == MAX_TRAIL {
                self.verified.pop_front();
            }
            self.verified.push_back((frame.clone(), url.clone()));
        }
        let visit = Visit {
            serial: self.serial,
            url,
            safe_get,
            position,
        };
        self.document = Some(Document {
            visit: visit.clone(),
            frame,
        });
        visit
    }

    pub fn finish(
        &mut self,
        frame: &str,
        url: &WebUrl,
        entry: Option<VisibleEntry>,
    ) -> Option<Visit> {
        let doc = self.document.as_mut()?;
        if self.pending.is_some() || doc.frame != frame || doc.visit.url != *url {
            return None;
        }
        doc.visit.safe_get &= entry.is_some_and(|e| !e.has_post && e.url == *url);
        if !doc.visit.safe_get {
            self.verified.retain(|(key, _)| key != frame);
        }
        Some(doc.visit.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(path: &str) -> WebUrl {
        WebUrl::parse(&format!("https://test.example/{path}")).unwrap()
    }

    fn entry(path: &str) -> Option<VisibleEntry> {
        Some(VisibleEntry {
            url: page(path),
            original: None,
            has_post: false,
            position: None,
        })
    }

    #[test]
    fn commits_and_completions_are_bound_to_matching_entries() {
        let mut nav = Navigations::default();
        nav.begin(page("get"), true);
        let first = nav.commit("a".into(), page("get"), entry("get"));
        assert!(first.safe_get);
        nav.begin(page("post"), false);
        assert!(nav.finish("a", &first.url, entry("get")).is_none());
        let next = nav.commit("b".into(), page("post"), entry("post"));
        assert!(!next.safe_get);
        assert!(nav.finish("a", &first.url, entry("get")).is_none());
        assert!(nav.finish("a", &next.url, entry("post")).is_none());
        assert!(!nav.finish("b", &next.url, entry("post")).unwrap().safe_get);
        // Same-document address changes do not launder a form response.
        assert!(
            !nav.commit("b".into(), page("fragment"), entry("fragment"))
                .safe_get
        );
    }

    #[test]
    fn back_forward_cache_requires_the_original_frame_and_verified_url() {
        let mut nav = Navigations::default();
        nav.begin(page("first"), true);
        assert!(
            nav.commit("f1".into(), page("first"), entry("first"))
                .safe_get
        );
        nav.begin(page("second"), true);
        assert!(
            nav.commit("f2".into(), page("second"), entry("second"))
                .safe_get
        );
        assert!(
            nav.commit("f1".into(), page("first"), entry("first"))
                .safe_get
        );
        assert!(
            !nav.commit("f3".into(), page("first"), entry("first"))
                .safe_get
        );
        assert!(
            !nav.commit("f2".into(), page("other"), entry("other"))
                .safe_get
        );
        nav.begin(page("first"), false);
        assert!(
            !nav.commit("f1".into(), page("first"), entry("first"))
                .safe_get
        );
        assert!(
            !nav.commit("f1".into(), page("first"), entry("first"))
                .safe_get
        );
    }

    #[test]
    fn only_a_known_get_may_be_retried_after_failure_or_process_loss() {
        let mut nav = Navigations::default();
        let same = page("same");
        nav.begin(same.clone(), true);
        assert!(matches!(
            nav.failure(Some(&same)),
            Failure::Show { retry: Some(_) }
        ));
        nav.begin(same.clone(), false);
        assert!(matches!(
            nav.failure(Some(&page("old"))),
            Failure::Superseded
        ));
        assert!(matches!(
            nav.failure(Some(&same)),
            Failure::Show { retry: None }
        ));
        assert!(matches!(nav.failure(None), Failure::Show { retry: None }));
        nav.begin(same.clone(), true);
        nav.commit("one".into(), same.clone(), entry("same"));
        assert!(nav.renderer_stopped().is_some());
        nav.begin(same.clone(), false);
        nav.commit("two".into(), same.clone(), entry("same"));
        assert!(nav.renderer_stopped().is_none());
        nav.begin(same.clone(), true);
        nav.commit("three".into(), same.clone(), entry("same"));
        nav.begin(same, false);
        assert!(nav.renderer_stopped().is_none());
    }

    #[test]
    fn ambiguous_commits_are_ineligible_and_cannot_consume_a_new_request() {
        let mut nav = Navigations::default();
        nav.begin(page("old"), false);
        nav.begin(page("new"), true);
        assert!(!nav.commit("d".into(), page("old"), entry("old")).safe_get);
        assert!(nav.commit("e".into(), page("new"), entry("new")).safe_get);
        assert!(
            !nav.finish("e", &page("new"), entry("old"))
                .unwrap()
                .safe_get
        );
        let mut post = entry("new").unwrap();
        post.has_post = true;
        nav.begin(page("new"), true);
        assert!(!nav.commit("e".into(), page("new"), Some(post)).safe_get);
        nav.begin(page("gone"), true);
        nav.cancel(Some(&page("gone")));
        assert!(!nav.commit("e".into(), page("gone"), entry("gone")).safe_get);
    }
}
