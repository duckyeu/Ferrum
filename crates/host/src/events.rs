//! CEF wakes the UI thread only on an empty-to-nonempty transition. The queue
//! stays scheduled during dispatch so modal Win32 messages cannot re-enter it.
use crate::context::Context;
use crate::downloads::Transfer;
use crate::tools::Tools;
use cef::*;
use ferrum_contract::{Command, Icon, Metrics, TabId};
use ferrum_core::navigation::WebUrl;
use ferrum_core::visits::Visit;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub id: TabId,
    pub generation: u64,
}

pub enum Notice {
    Command(Command),
    Committed(Visit),
    Title(String),
    Favicon(u64, Arc<Icon>),
    Hover(Option<WebUrl>),
    FindResult {
        generation: u64,
        count: i32,
        current: i32,
    },
    Loading {
        busy: bool,
        back: bool,
        forward: bool,
    },
    Loaded {
        visit: Visit,
        zoom: u16,
    },
    Progress(f64),
    Open(WebUrl, bool),
    Failed(Option<WebUrl>, &'static str),
    /// The failed page may work without encryption.
    OfferHttp,
    /// The shield of this page refused more requests.
    Blocked,
    Status(&'static str),
    Context(Box<Context>),
    Fullscreen(bool),
    /// The open questions of the page changed.
    Asked,
    /// The script of the old page does not end, so this page cannot arrive.
    Stuck(WebUrl),
    /// The page began to play something.
    Audible,
    /// The page uses a camera, a microphone or the screen.
    Capture(bool),
    ReadyToClose,
    CloseCancelled,
    Closed,
}

pub enum Event {
    Shell(Command),
    Engine(Key, Notice),
    Transfer(Transfer),
    Tools(Tools),
    Metrics(Metrics),
    Save,
    WriteFailed,
    Files(crate::files::Outcome),
    Cleared(crate::erase::Report),
    /// Whether Windows plays anything for this browser.
    Sound(Option<bool>),
}

#[derive(Default)]
struct Queue {
    messages: VecDeque<Event>,
    scheduled: bool,
    stopped: bool,
}

#[derive(Clone, Default)]
pub struct Events(Arc<Mutex<Queue>>);

type Handler = Box<dyn FnMut(Event)>;
thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

wrap_task! {
    struct Wake { events: Events }
    impl Task {
        fn execute(&self) { self.events.drain(); }
    }
}

wrap_task! {
    struct SaveLater { events: Events }
    impl Task {
        fn execute(&self) { self.events.send(Event::Save); }
    }
}

impl Events {
    pub fn send(&self, event: Event) {
        let mut queue = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if queue.stopped {
            return;
        }
        if let Event::Engine(key, Notice::Progress(p)) = &event
            && let Some(Event::Engine(old_key, Notice::Progress(previous))) =
                queue.messages.back_mut()
            && key == old_key
        {
            *previous = *p;
            return;
        }
        queue.messages.push_back(event);
        if !queue.scheduled {
            queue.scheduled = true;
            drop(queue);
            self.schedule();
        }
    }

    fn schedule(&self) {
        if post_task(ThreadId::UI, Some(&mut Wake::new(self.clone()))) == 0 {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).scheduled = false;
        }
    }

    pub fn save_later(&self) {
        post_delayed_task(ThreadId::UI, Some(&mut SaveLater::new(self.clone())), 350);
    }

    fn drain(&self) {
        for _ in 0..64 {
            let item = {
                let mut queue = self.0.lock().unwrap_or_else(|e| e.into_inner());
                let Some(event) = queue.messages.pop_front() else {
                    queue.scheduled = false;
                    return;
                };
                event
            };
            HANDLER.with_borrow_mut(|handler| {
                if let Some(handler) = handler {
                    handler(item);
                }
            });
        }
        self.schedule();
    }

    /// The handler owns every UI object. Drop it before calling CefShutdown.
    pub fn run(&self, handler: impl FnMut(Event) + 'static) {
        HANDLER.set(Some(Box::new(handler)));
        run_message_loop();
        {
            let mut queue = self.0.lock().unwrap_or_else(|e| e.into_inner());
            queue.stopped = true;
            queue.messages.clear();
        }
        HANDLER.set(None);
    }
}
