//! Questions and requests to a page through Chromium's own DevTools agent, inside this
//! process. No debugging port is open and the page gets no interface.
use crate::client::Target;
use crate::events::{Event, Notice};
use cef::*;

/// Longer answers than a few numbers are not ours.
const LIMIT: usize = 2048;

/// Counts what closing the page would lose and where it is scrolled. The answer comes
/// from an untrusted page. A page that lies only affects its own rest.
const ASK: &str = r#"(()=>{let typed=0,sound=0;
const look=(root,depth)=>{for(const e of root.querySelectorAll('*')){
if(e.shadowRoot&&depth<8)look(e.shadowRoot,depth+1);
if(e instanceof HTMLMediaElement){if(!e.paused&&!e.muted&&e.volume>0)sound=1;continue}
const n=e.localName;
if(n==='textarea'){if(e.value!==e.defaultValue)typed=1}
else if(n==='input'){const t=e.type;if(t==='checkbox'||t==='radio'){if(e.checked!==e.defaultChecked)typed=1}
else if(t==='file'){if(e.files.length)typed=1}
else if(!['hidden','submit','button','reset','image'].includes(t)&&e.value!==e.defaultValue)typed=1}
else if(n==='select'&&!e.multiple){const d=[...e.options].findIndex(o=>o.defaultSelected);
if(e.selectedIndex!==(d<0?0:d)&&e.selectedIndex>=0)typed=1}
else if(n==='iframe'&&depth<8){let d;try{d=e.contentDocument}catch{}if(d)look(d,depth+1)}}};
look(document,0);
if(document.pictureInPictureElement)sound=1;
if(!navigator.userActivation.hasBeenActive)typed=0;
return [typed,sound,Math.round(scrollX),Math.round(scrollY)].join(' ')})()"#;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub typed: bool,
    pub sound: bool,
    pub scroll: (i32, i32),
}

impl Answer {
    pub fn read(reply: &[u8]) -> Option<Self> {
        let reply: serde_json::Value = serde_json::from_slice(reply).ok()?;
        let mut numbers = reply["result"]["value"].as_str()?.split(' ');
        let mut next = || numbers.next()?.parse::<i32>().ok();
        Some(Self {
            typed: next()? != 0,
            sound: next()? != 0,
            scroll: (next()?, next()?),
        })
    }
}

wrap_dev_tools_message_observer! {
    pub struct Replies { target: Target }
    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(&self, _browser: Option<&mut Browser>, message_id: i32,
            success: i32, result: Option<&[u8]>) {
            let body = (success != 0).then(|| {
                result.filter(|r| r.len() <= LIMIT).unwrap_or_default().to_vec()
            });
            self.target.bus.send(Event::Engine(self.target.key, Notice::Reply(message_id, body)));
        }
    }
}

/// One conversation per page. The agent is attached with the first question.
pub struct Agent {
    replies: DevToolsMessageObserver,
    registration: Option<Registration>,
    last: i32,
}

impl Agent {
    pub fn new(target: Target) -> Self {
        Self {
            replies: Replies::new(target),
            registration: None,
            last: 0,
        }
    }

    /// The number that the reply will carry.
    fn call(
        &mut self,
        host: &BrowserHost,
        method: &str,
        fill: impl FnOnce(&DictionaryValue),
    ) -> Option<i32> {
        if self.registration.is_none() {
            self.registration = host.add_dev_tools_message_observer(Some(&mut self.replies));
            self.registration.as_ref()?;
        }
        let mut params = dictionary_value_create()?;
        fill(&params);
        // Clearing data of sites talks to the same agent and counts from 7000.
        self.last = self.last % 6999 + 1;
        let method = CefString::from(method);
        let id = host.execute_dev_tools_method(self.last, Some(&method), Some(&mut params));
        (id != 0).then_some(id)
    }

    fn evaluate(&mut self, host: &BrowserHost, script: &str) -> Option<i32> {
        self.call(host, "Runtime.evaluate", |p| {
            text(p, "expression", script);
            for flag in ["returnByValue", "silent"] {
                p.set_bool(Some(&CefString::from(flag)), 1);
            }
        })
    }

    pub fn ask(&mut self, host: &BrowserHost) -> Option<i32> {
        self.evaluate(host, ASK)
    }

    pub fn scroll(&mut self, host: &BrowserHost, (x, y): (i32, i32)) {
        // A page that already moved, for example to a fragment, knows better.
        let script = format!("scrollX||scrollY||scrollTo({{left:{x},top:{y},behavior:'instant'}})");
        self.evaluate(host, &script);
    }

    pub fn freeze(&mut self, host: &BrowserHost, on: bool) -> Option<i32> {
        self.call(host, "Page.setWebLifecycleState", |p| {
            text(p, "state", if on { "frozen" } else { "active" });
        })
    }

    pub fn collect_garbage(&mut self, host: &BrowserHost) {
        self.call(host, "HeapProfiler.collectGarbage", |_| ());
    }

    /// Asks all processes of the browser to drop what they can build again.
    pub fn press(&mut self, host: &BrowserHost) {
        self.call(host, "Memory.simulatePressureNotification", |p| {
            text(p, "level", "critical");
        });
    }
}

fn text(params: &DictionaryValue, key: &str, value: &str) {
    params.set_string(Some(&CefString::from(key)), Some(&CefString::from(value)));
}
