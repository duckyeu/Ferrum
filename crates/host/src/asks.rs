//! Questions of a page: permissions, messages, unsaved changes and sign-in. They wait in
//! the tab and never stop the browser. Only an answer of the user says yes.
use crate::client::Target;
use crate::events::Notice;
use crate::permissions::{self, decide, remember};
use cef::*;
use ferrum_contract::{Access, Answer, Asked, Permission, Question};
use ferrum_core::asks::{Sites, entitled, plain_text};
use ferrum_core::navigation::{WebUrl, origin};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// Who waits for the answer.
enum Reply {
    Media(MediaAccessCallback, u32),
    /// With the number that Chromium gave the request.
    Prompt(PermissionPromptCallback, u64),
    Dialog(JsdialogCallback),
    Leave(JsdialogCallback),
    Login(AuthCallback),
}

struct Open {
    question: Arc<Question>,
    reply: Reply,
}

/// More requests than this can only be an attack.
const MAX_OPEN: usize = 8;

#[derive(Default)]
pub struct Asks {
    open: Mutex<VecDeque<Open>>,
    /// The page goes away, so its messages get no answer from the user.
    closing: AtomicBool,
    /// The user wants no more messages until the next page.
    silent: AtomicBool,
    /// The user goes somewhere else with this tab.
    leaving: AtomicBool,
    messages: AtomicU32,
    /// Messages nobody saw since the user left.
    unseen: AtomicU32,
    /// Where the tab goes, unless that sends a form.
    next: Mutex<Option<WebUrl>>,
    sites: Mutex<Sites>,
}

/// Messages a page may still try to show while it goes away.
const MAX_UNSEEN: u32 = 20;
static NUMBER: AtomicU64 = AtomicU64::new(1);

/// Closing waits for the answer about unsaved changes, so that is always asked.
fn kept(reply: &Reply) -> bool {
    !matches!(reply, Reply::Leave(_))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Reply {
    /// Messages and sign-in hold up the page, a permission does not.
    fn is_urgent(&self) -> bool {
        !matches!(self, Self::Media(..) | Self::Prompt(..))
    }

    fn give(self, question: &Question, answer: &Answer) {
        let yes = !matches!(answer, Answer::No | Answer::Silence);
        let wants = match &question.kind {
            Asked::Permissions { wants, .. } => wants.as_slice(),
            _ => &[],
        };
        let site = &question.site;
        match self {
            Self::Media(reply, bits) => {
                if decide(site, wants, answer) {
                    remember(site, wants, answer);
                    reply.cont(bits);
                } else {
                    if *answer == Answer::Block {
                        remember(site, wants, answer);
                    }
                    reply.cancel();
                }
            }
            Self::Prompt(reply, _) => {
                let allowed = decide(site, wants, answer);
                reply.cont(match answer {
                    _ if allowed => PermissionRequestResult::ACCEPT,
                    Answer::Block => PermissionRequestResult::DENY,
                    _ => PermissionRequestResult::DISMISS,
                });
            }
            Self::Dialog(reply) => {
                let text = match answer {
                    Answer::Text(text) => Some(CefString::from(text.as_str())),
                    _ => None,
                };
                reply.cont(yes.into(), text.as_ref());
            }
            Self::Leave(reply) => reply.cont(yes.into(), None),
            Self::Login(reply) => match answer {
                Answer::Login { name, password } => reply.cont(
                    Some(&CefString::from(name.as_str())),
                    Some(&CefString::from(password.0.as_str())),
                ),
                _ => reply.cancel(),
            },
        }
    }
}

impl Asks {
    pub fn first(&self) -> Option<Arc<Question>> {
        lock(&self.open).front().map(|o| o.question.clone())
    }

    fn add(&self, target: &Target, site: &str, kind: Asked, reply: Reply) {
        let question = Arc::new(Question {
            id: NUMBER.fetch_add(1, Ordering::Relaxed),
            site: site.to_owned(),
            kind,
        });
        let mut open = lock(&self.open);
        if open.len() >= MAX_OPEN && kept(&reply) {
            drop(open);
            return reply.give(&question, &Answer::No);
        }
        let at = if reply.is_urgent() {
            open.iter().take_while(|o| o.reply.is_urgent()).count()
        } else {
            open.len()
        };
        open.insert(at, Open { question, reply });
        drop(open);
        target.send(Notice::Asked);
    }

    /// Chromium may call back at once, so nothing is locked while it gets an answer.
    fn give(&self, which: impl Fn(&Open) -> bool, answer: &Answer) -> bool {
        let out: VecDeque<Open> = {
            let mut open = lock(&self.open);
            let (out, rest) = std::mem::take(&mut *open).into_iter().partition(which);
            *open = rest;
            out
        };
        let any = !out.is_empty();
        for open in out {
            open.reply.give(&open.question, answer);
        }
        any
    }

    /// The window must not keep a question that nobody waits for.
    fn refuse(&self, target: &Target, which: impl Fn(&Reply) -> bool) {
        if self.give(|o| which(&o.reply), &Answer::No) {
            target.send(Notice::Asked);
        }
    }

    /// Returns the question if it was still open.
    pub fn answer(&self, id: u64, answer: &Answer) -> Option<Arc<Question>> {
        let found = {
            let mut open = lock(&self.open);
            let at = open.iter().position(|o| o.question.id == id)?;
            open.remove(at)?
        };
        if *answer == Answer::Silence {
            self.silent.store(true, Ordering::Release);
        }
        if matches!(found.reply, Reply::Leave(_)) && *answer != Answer::Yes {
            self.stays();
        }
        let login = matches!(found.reply, Reply::Login(_));
        found.reply.give(&found.question, answer);
        if login {
            // One page can need it for several files.
            let same = |o: &Open| {
                matches!(o.reply, Reply::Login(_)) && o.question.kind == found.question.kind
            };
            self.give(
                |o| same(o) && o.question.site == found.question.site,
                answer,
            );
        }
        Some(found.question)
    }

    /// The user is asked about unsaved changes.
    pub fn is_leaving(&self) -> bool {
        lock(&self.open).iter().any(|o| !kept(&o.reply))
    }

    /// Nothing of what asked about unsaved changes happens.
    pub fn withdraw(&self, target: &Target) {
        self.refuse(target, |r| matches!(r, Reply::Leave(_)));
    }

    /// The browser wants to close the page. It can only ask about unsaved changes now.
    pub fn close(&self, target: &Target) {
        self.closing.store(true, Ordering::Release);
        self.refuse(target, |r| !matches!(r, Reply::Leave(_)));
    }

    fn stays(&self) {
        self.closing.store(false, Ordering::Release);
        self.arrived();
    }

    /// The user goes somewhere else, which a page that waits for an answer would block.
    pub fn move_on(&self, target: &Target) {
        self.leaving.store(true, Ordering::Release);
        self.refuse(target, |r| matches!(r, Reply::Dialog(_) | Reply::Login(_)));
    }

    /// The way ended, here or elsewhere.
    pub fn arrived(&self) {
        self.unseen.store(0, Ordering::Release);
        *lock(&self.next) = None;
        lock(&self.sites).end();
        self.leaving.store(false, Ordering::Release);
    }

    /// A script that goes on with messages after the user left would keep the next page
    /// of the same process waiting for ever. Then that page gets a browser of its own.
    fn unheard(&self, target: &Target) {
        if self.leaving.load(Ordering::Acquire)
            && self.unseen.fetch_add(1, Ordering::AcqRel) >= MAX_UNSEEN
            && let Some(next) = lock(&self.next).take()
        {
            target.send(Notice::Stuck(next));
        }
    }

    pub fn stop(&self, target: &Target) {
        self.refuse(target, |r| matches!(r, Reply::Login(_)));
    }

    /// A page is on its way. Runs for every redirect.
    pub fn arriving(&self, target: &Target, url: &WebUrl, get: bool) {
        self.stop(target);
        *lock(&self.next) = get.then(|| url.clone());
        lock(&self.sites).begin(url);
    }

    /// The tab has this address now.
    pub fn committed(&self, url: &WebUrl) {
        lock(&self.sites).commit(url);
    }

    fn page_changed(&self, target: &Target) {
        self.arrived();
        self.silent.store(false, Ordering::Release);
        self.messages.store(0, Ordering::Release);
        self.refuse(target, |r| !matches!(r, Reply::Login(_)));
    }
}

/// Called when a new document is in the tab.
pub fn page_changed(target: &Target) {
    target.asks.page_changed(target);
}

fn text(value: Option<&CefString>) -> String {
    value.map(ToString::to_string).unwrap_or_default()
}

fn page_of(browser: Option<&mut Browser>) -> String {
    let frame = browser.and_then(|b| b.main_frame());
    frame.map_or(String::new(), |f| CefString::from(&f.url()).to_string())
}

enum Before {
    Allowed,
    Refused,
    Ask,
}

/// What the user decided for this site earlier.
fn before(site: &str, wants: &[Permission]) -> Before {
    let known: Vec<_> = wants
        .iter()
        .map(|p| permissions::access(site, *p))
        .collect();
    if known.contains(&Some(Access::Blocked)) {
        Before::Refused
    } else if known.iter().all(Option::is_some) {
        Before::Allowed
    } else {
        Before::Ask
    }
}

wrap_permission_handler! {
    pub struct Permissions { target: Target }
    impl PermissionHandler {
        fn on_request_media_access_permission(&self, browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            asking: Option<&CefString>, requested: u32, callback: Option<&mut MediaAccessCallback>) -> i32 {
            let Some(reply) = callback else { return 0 };
            let site = entitled(&text(asking), &page_of(browser));
            let (Some(site), Some(wants)) = (site, permissions::media(requested)) else {
                reply.cancel();
                return 1;
            };
            if self.target.asks.closing.load(Ordering::Acquire) {
                reply.cancel();
                return 1;
            }
            match before(&site, &wants) {
                Before::Allowed => reply.cont(requested),
                Before::Refused => reply.cancel(),
                Before::Ask => {
                    let keep = !wants.contains(&Permission::Screen);
                    let kind = Asked::Permissions { wants, keep };
                    self.target.asks.add(&self.target, &site, kind, Reply::Media(reply.clone(), requested));
                }
            }
            1
        }

        fn on_show_permission_prompt(&self, browser: Option<&mut Browser>, id: u64,
            asking: Option<&CefString>, requested: u32, callback: Option<&mut PermissionPromptCallback>) -> i32 {
            let Some(reply) = callback else { return 0 };
            let site = entitled(&text(asking), &page_of(browser));
            let wants = permissions::prompted(requested);
            match (site, wants) {
                (Some(site), Some(wants)) if !self.target.asks.closing.load(Ordering::Acquire) => {
                    let kind = Asked::Permissions { wants, keep: true };
                    self.target.asks.add(&self.target, &site, kind, Reply::Prompt(reply.clone(), id));
                }
                // Not remembered, as the user was not asked.
                _ => reply.cont(PermissionRequestResult::IGNORE),
            }
            1
        }

        // Chromium no longer waits for the answer.
        fn on_dismiss_permission_prompt(&self, _browser: Option<&mut Browser>, id: u64, _result: PermissionRequestResult) {
            let gone = {
                let mut open = lock(&self.target.asks.open);
                let at = open.iter().position(|o| matches!(o.reply, Reply::Prompt(_, n) if n == id));
                at.and_then(|at| open.remove(at))
            };
            if gone.is_some() { self.target.send(Notice::Asked); }
        }
    }
}

wrap_jsdialog_handler! {
    pub struct Dialogs { target: Target }
    impl JsdialogHandler {
        fn on_jsdialog(&self, _browser: Option<&mut Browser>, asking: Option<&CefString>, kind: JsdialogType,
            message: Option<&CefString>, preset: Option<&CefString>, callback: Option<&mut JsdialogCallback>,
            suppress: Option<&mut i32>) -> i32 {
            let asks = &self.target.asks;
            let site = WebUrl::parse(&text(asking)).and_then(|u| origin(u.as_str()).map(str::to_owned));
            let (Some(reply), Some(site)) = (callback, site) else {
                if let Some(suppress) = suppress { *suppress = 1; }
                return 0;
            };
            if [&asks.closing, &asks.silent, &asks.leaving].iter().any(|f| f.load(Ordering::Acquire)) {
                if let Some(suppress) = suppress { *suppress = 1; }
                asks.unheard(&self.target);
                return 0;
            }
            let again = asks.messages.fetch_add(1, Ordering::AcqRel) > 0;
            let message = plain_text(&text(message));
            let kind = match kind {
                JsdialogType::CONFIRM => Asked::Confirm { text: message, again },
                JsdialogType::PROMPT => Asked::Prompt { text: message, preset: plain_text(&text(preset)), again },
                _ => Asked::Alert { text: message, again },
            };
            asks.add(&self.target, &site, kind, Reply::Dialog(reply.clone()));
            1
        }

        fn on_before_unload_dialog(&self, browser: Option<&mut Browser>, _message: Option<&CefString>,
            _is_reload: i32, callback: Option<&mut JsdialogCallback>) -> i32 {
            let Some(reply) = callback else { return 0 };
            if self.target.quiet.load(Ordering::Acquire) {
                self.target.asks.stays();
                self.target.send(Notice::CloseCancelled);
                reply.cont(0, None);
                return 1;
            }
            let page = page_of(browser);
            let site = origin(&page).unwrap_or_default();
            self.target.asks.add(&self.target, site, Asked::Leave, Reply::Leave(reply.clone()));
            1
        }

        // Chromium has already given up on the answers.
        fn on_reset_dialog_state(&self, _browser: Option<&mut Browser>) {
            let gone: VecDeque<Open> = {
                let mut open = lock(&self.target.asks.open);
                let (gone, rest) = std::mem::take(&mut *open).into_iter()
                    .partition(|o| matches!(o.reply, Reply::Dialog(_) | Reply::Leave(_)));
                *open = rest;
                gone
            };
            if !gone.is_empty() { self.target.send(Notice::Asked); }
        }
    }
}

/// A server wants a name and a password. Runs on the IO thread. Only the site of the tab
/// itself or a proxy may ask, so a picture from elsewhere cannot fish for passwords.
pub fn login(
    target: &Target,
    asking: Option<&CefString>,
    proxy: Option<String>,
    callback: Option<&mut AuthCallback>,
) -> i32 {
    let Some(reply) = callback else { return 0 };
    let asks = &target.asks;
    let url = WebUrl::parse(&text(asking));
    let site = match &proxy {
        Some(proxy) => proxy.as_str(),
        None => match url.as_ref().and_then(|u| origin(u.as_str())) {
            Some(site) if lock(&asks.sites).may_sign_in(site) => site,
            _ => return 0,
        },
    };
    if asks.closing.load(Ordering::Acquire) {
        return 0;
    }
    let kind = Asked::Login {
        proxy: proxy.is_some(),
        encrypted: site.starts_with("https://"),
    };
    asks.add(target, site, kind, Reply::Login(reply.clone()));
    1
}
