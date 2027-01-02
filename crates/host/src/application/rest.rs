//! Lets background pages rest. `ferrum_resources::policy` decides when, the page and
//! Chromium say whether it is safe, and only what Chromium confirms is shown.
use super::Application;
use crate::events::{Event, Events, Key};
use crate::page::Answer;
use crate::web::Closing;
use ferrum_contract::{Freed, Lifecycle, Reading, Reason, TabId};
use ferrum_resources::policy::{Candidate, Plan, Pressure, Reasons, Rules, Step};
use ferrum_resources::{LowMemory, Process, Sampler, share, system_memory};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// After an attempt that got no answer.
const RETRY: Duration = Duration::from_secs(600);
/// How long one signal of Windows counts as low memory.
const LOW: Duration = Duration::from_secs(60);
/// Processes that one page may claim to use.
const PROCESSES: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Goal {
    Freeze,
    Discard,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Waiting {
    /// The page was asked whether it may rest.
    Answer(Goal),
    /// The user closes the page anyway. Only the scroll position matters.
    Position,
    Frozen,
}

/// What is known about one live page.
struct Life {
    key: Key,
    hidden: Option<Duration>,
    not_before: Duration,
    held: Reasons,
    typed: bool,
    waiting: Option<(i32, Waiting)>,
    /// When to look again whether an audible page became silent.
    listen: Duration,
    /// Chromium may have stopped it, even if that is not confirmed.
    frozen: bool,
}

struct Freeing {
    before: Option<u64>,
    slept: usize,
    rounds: u32,
}

#[derive(Default)]
pub struct Rest {
    lives: HashMap<TabId, Life>,
    owners: HashMap<TabId, HashSet<u32>>,
    /// Address and scroll position of a page that was closed to save memory.
    places: HashMap<TabId, (String, (i32, i32))>,
    armed: Option<Duration>,
    timer: u64,
    watch: Option<LowMemory>,
    low_until: Option<Duration>,
    freeing: Option<Freeing>,
}

/// Short deadlines for the end-to-end tests: milliseconds until freezing and closing.
/// Builds for users do not contain this.
#[cfg(debug_assertions)]
fn test_rules() -> Option<Rules> {
    let text = std::env::var("FERRUM_TEST_REST").ok()?;
    let mut numbers = text
        .split(',')
        .map(|n| n.parse().map(Duration::from_millis));
    let (freeze, discard) = (numbers.next()?.ok()?, numbers.next()?.ok()?);
    Some(Rules {
        freeze,
        discard: Some(discard),
        grace: discard,
        budget: usize::MAX,
    })
}

/// Work that waits for Windows, away from the thread of the interface.
fn aside(bus: &Events, name: &str, work: impl FnOnce() -> Event + Send + 'static) -> bool {
    let bus = bus.clone();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || bus.send(work()))
        .is_ok()
}

fn weigh(bus: &Events) -> bool {
    aside(bus, "browser-weight", || {
        Event::Weighed(match Sampler::new().sample().private_bytes {
            Reading::Measured(bytes) => Some(bytes),
            _ => None,
        })
    })
}

impl Application {
    fn now(&self) -> Duration {
        self.start.elapsed()
    }

    /// Keeps a page awake for a reason that Chromium or another part of Ferrum reports,
    /// such as a running download. Reasons of the tab itself come from `Tabs::reasons`.
    pub(super) fn hold(&mut self, id: TabId, reason: Reason, on: bool) {
        if let Some(life) = self.rest.lives.get_mut(&id) {
            life.held.set(reason, on);
            if reason == Reason::Audio && on {
                life.listen = Duration::ZERO;
            }
            self.arm();
        }
    }

    pub(super) fn typed(&mut self, id: TabId) {
        if let Some(life) = self.rest.lives.get_mut(&id) {
            life.typed = true;
        }
    }

    /// Closing some page would lose text of the user.
    pub(super) fn has_typed_text(&self) -> bool {
        self.rest.lives.values().any(|l| l.typed)
    }

    pub(super) fn new_document(&mut self, id: TabId) {
        if let Some(life) = self.rest.lives.get_mut(&id) {
            life.typed = false;
            for reason in [Reason::Typed, Reason::News, Reason::Objected] {
                life.held.set(reason, false);
            }
        }
    }

    /// Mail and chat report news in their title. Freezing them would hide it.
    pub(super) fn title_changed(&mut self, id: TabId) {
        let hidden = self.rest.lives.get(&id).is_some_and(|l| l.hidden.is_some());
        if hidden && self.tabs.tab(id).is_some_and(|t| !t.loading) {
            self.hold(id, Reason::News, true);
        }
    }

    pub(super) fn owned_by(&mut self, id: TabId, process: u32, main: bool) {
        let owners = self.rest.owners.entry(id).or_default();
        if main {
            owners.clear();
        }
        if owners.len() < PROCESSES {
            owners.insert(process);
        }
    }

    pub(super) fn costs(&mut self, processes: &[Process]) {
        self.tabs
            .set_costs(share::costs(&self.rest.owners, processes));
    }

    fn reasons(&self, id: TabId) -> Reasons {
        let life = self.rest.lives.get(&id);
        let mut all: Reasons = self.tabs.reasons(id).collect();
        for reason in Reason::ALL {
            if life.is_some_and(|l| l.held.has(reason)) {
                all.set(reason, true);
            }
        }
        if life.is_some_and(|l| l.typed) {
            all.set(Reason::Typed, true);
        }
        if let Some(view) = self.views.get(&id) {
            if view.has_dev_tools() {
                all.set(Reason::DevTools, true);
            }
            if view.is_sending() {
                all.set(Reason::Transfer, true);
            }
        }
        all
    }

    /// Notes which pages went to the background or came back. Runs after every change
    /// of the window.
    pub(super) fn attend(&mut self) {
        let now = self.now();
        let active = self.tabs.active();
        let mut left = false;
        for (id, view) in &mut self.views {
            let life = self
                .rest
                .lives
                .entry(*id)
                .or_insert_with(|| Life::new(view.key));
            if life.key != view.key {
                *life = Life::new(view.key);
            }
            if view.is_shown() || *id == active {
                if life.hidden.take().is_some() {
                    life.waiting = None;
                    life.not_before = Duration::ZERO;
                    for reason in [Reason::News, Reason::Objected, Reason::Typed] {
                        life.held.set(reason, false);
                    }
                    if std::mem::take(&mut life.frozen) {
                        view.freeze(false);
                    }
                }
            } else if life.hidden.is_none() {
                life.hidden = Some(now);
                left = true;
            }
        }
        self.rest.lives.retain(|id, _| self.views.contains_key(id));
        self.rest.owners.retain(|id, _| self.views.contains_key(id));
        self.rest
            .places
            .retain(|id, _| self.tabs.tab(*id).is_some());
        if left && self.rest.watch.is_none() && self.rest.low_until.is_none() {
            self.watch_memory();
        }
        self.arm();
    }

    fn watch_memory(&mut self) {
        let bus = self.bus.clone();
        self.rest.watch = LowMemory::watch(move || bus.send(Event::LowMemory)).ok();
    }

    pub(super) fn low_memory(&mut self) {
        self.rest.watch = None;
        self.rest.low_until = Some(self.now() + LOW);
        self.advance();
    }

    fn plan(&mut self) -> Plan {
        let now = self.now();
        let mut hidden = Vec::new();
        for (&id, life) in &self.rest.lives {
            let Some(since) = life.hidden else { continue };
            let Some(tab) = self.tabs.tab(id) else {
                continue;
            };
            hidden.push((
                life.waiting.is_none() && self.views.get(&id).is_some_and(|v| v.closing.is_none()),
                Candidate {
                    id,
                    lifecycle: tab.lifecycle,
                    hidden_since: since,
                    not_before: life.not_before,
                    reasons: self.reasons(id),
                },
            ));
        }
        for (_, page) in &hidden {
            self.tabs.set_kept(page.id, page.reasons.first());
        }
        let memory = system_memory();
        let installed = match memory.system_total_bytes {
            Reading::Measured(bytes) => Some(bytes),
            _ => None,
        };
        let rules = Rules::new(self.tabs.snapshot().settings.memory, installed);
        #[cfg(debug_assertions)]
        let rules = rules.and_then(|r| test_rules().or(Some(r)));
        let Some(rules) = rules else {
            return Plan::default();
        };
        let pressure = if self.rest.low_until.is_some_and(|until| now < until) {
            Pressure::Critical
        } else {
            Pressure::from_metrics(&memory)
        };
        let pages: Vec<_> = hidden
            .iter()
            .filter_map(|(free, page)| free.then_some(*page))
            .collect();
        let mut plan = rules.plan(now, pressure, &pages);
        for page in hidden.iter().map(|(_, page)| page) {
            let life = &self.rest.lives[&page.id];
            if life.held.has(Reason::Audio) {
                let at = life.listen.max(page.hidden_since + rules.freeze);
                plan.next = Some(plan.next.map_or(at, |next| next.min(at)));
            }
        }
        if let Some(until) = self.rest.low_until {
            plan.next = Some(plan.next.map_or(until, |next| next.min(until)));
        }
        plan
    }

    /// Sets the one timer to the next deadline.
    fn arm(&mut self) {
        if self.shutdown || self.exited {
            return;
        }
        let now = self.now();
        let plan = self.plan();
        let next = if plan.steps.is_empty() {
            plan.next
        } else {
            Some(now)
        };
        if let Some(at) = next
            && self.rest.armed.is_none_or(|armed| at < armed)
        {
            self.rest.armed = Some(at);
            self.rest.timer += 1;
            let wait = at.saturating_sub(now) + Duration::from_millis(1);
            self.bus.send_later(Event::Rest(self.rest.timer), wait);
        }
    }

    pub(super) fn deadline(&mut self, timer: u64) {
        if timer == self.rest.timer {
            self.rest.armed = None;
            self.advance();
        }
    }

    fn advance(&mut self) {
        if self.shutdown || self.exited {
            return;
        }
        let now = self.now();
        if self.rest.low_until.is_some_and(|until| until <= now) {
            self.rest.low_until = None;
            self.watch_memory();
        }
        let mut listen = false;
        for life in self.rest.lives.values_mut() {
            if life.hidden.is_some() && life.held.has(Reason::Audio) && life.listen <= now {
                life.listen = now + LOW;
                listen = true;
            }
        }
        if listen {
            let own = std::process::id();
            aside(&self.bus, "browser-sound", move || {
                Event::Sound(ferrum_resources::playing(own))
            });
        }
        for step in self.plan().steps {
            match step {
                Step::Freeze(id) => self.begin(id, Goal::Freeze),
                Step::Discard(id) => self.begin(id, Goal::Discard),
            }
        }
        self.arm();
    }

    /// Windows is the evidence that nothing plays any more. No answer changes nothing.
    pub(super) fn heard(&mut self, playing: Option<bool>) {
        if playing == Some(false) {
            for life in self.rest.lives.values_mut() {
                life.held.set(Reason::Audio, false);
            }
        }
        self.arm();
    }

    fn begin(&mut self, id: TabId, goal: Goal) {
        let now = self.now();
        let (Some(view), Some(life)) = (self.views.get_mut(&id), self.rest.lives.get_mut(&id))
        else {
            return;
        };
        if goal == Goal::Discard && std::mem::take(&mut life.frozen) {
            // A stopped page cannot object.
            view.freeze(false);
            self.tabs.frozen(id, false);
        }
        life.waiting = view.ask().map(|n| (n, Waiting::Answer(goal)));
        if life.waiting.is_none() {
            life.not_before = now + RETRY;
        }
    }

    /// Before the user's own request to put a tab to sleep.
    pub(super) fn note_position(&mut self, id: TabId) {
        if let (Some(view), Some(life)) = (self.views.get_mut(&id), self.rest.lives.get_mut(&id)) {
            if std::mem::take(&mut life.frozen) {
                view.freeze(false);
            }
            life.waiting = view.ask().map(|n| (n, Waiting::Position));
        }
    }

    /// Returns true if there is something new to show.
    pub(super) fn reply(&mut self, id: TabId, number: i32, body: Option<Vec<u8>>) -> bool {
        let now = self.now();
        let Some(life) = self.rest.lives.get_mut(&id) else {
            return false;
        };
        let Some((_, waiting)) = life.waiting.take_if(|w| w.0 == number) else {
            return false;
        };
        let goal = match waiting {
            Waiting::Frozen => {
                if body.is_none() {
                    life.not_before = now + RETRY;
                }
                self.tabs.frozen(id, body.is_some());
                self.arm();
                return true;
            }
            Waiting::Position => None,
            Waiting::Answer(goal) => Some(goal),
        };
        let answer = body.and_then(|body| Answer::read(&body));
        if let Some(answer) = answer
            && let Some(tab) = self.tabs.tab(id)
        {
            let place = (tab.url.clone(), answer.scroll);
            self.rest.places.insert(id, place);
        }
        let Some(goal) = goal else { return false };
        let Some(answer) = answer else {
            // Unknown means that it stays.
            life.not_before = now + RETRY;
            self.arm();
            return false;
        };
        life.held.set(Reason::Typed, answer.typed);
        if answer.sound {
            life.held.set(Reason::Audio, true);
            life.listen = now + LOW;
        }
        let hidden = life.hidden.is_some();
        let reasons = self.reasons(id);
        let (Some(view), Some(life)) = (self.views.get_mut(&id), self.rest.lives.get_mut(&id))
        else {
            return false;
        };
        if hidden && goal == Goal::Freeze && reasons.allow_freeze() {
            life.waiting = view.freeze(true).map(|n| (n, Waiting::Frozen));
            life.frozen = life.waiting.is_some();
        } else if hidden && goal == Goal::Discard && reasons == Reasons::default() {
            view.request_close(Closing::Rest);
        }
        self.arm();
        false
    }

    /// The page asked to stay.
    pub(super) fn objected(&mut self, id: TabId) {
        self.hold(id, Reason::Objected, true);
    }

    pub(super) fn went_to_sleep(&mut self) {
        if let Some(freeing) = &mut self.rest.freeing {
            freeing.slept += 1;
        }
    }

    /// Scrolls a page that was loaded again to where it was.
    pub(super) fn came_back(&mut self, id: TabId) {
        if let Some((url, place)) = self.rest.places.remove(&id)
            && place != (0, 0)
            && self.tabs.tab(id).is_some_and(|t| t.url == url)
            && let Some(view) = self.views.get_mut(&id)
        {
            view.scroll(place);
        }
    }

    // The "free memory" command

    pub(super) fn free_memory(&mut self) {
        if self.rest.freeing.is_none() && weigh(&self.bus) {
            self.rest.freeing = Some(Freeing {
                before: None,
                slept: 0,
                rounds: 0,
            });
            self.tabs.set_freeing(true, None);
        }
    }

    pub(super) fn weighed(&mut self, bytes: Option<u64>) {
        let Some(freeing) = &mut self.rest.freeing else {
            return;
        };
        let (Some(bytes), before) = (bytes, freeing.before) else {
            self.rest.freeing = None;
            self.tabs.set_freeing(false, None);
            self.tabs.set_status("Memory could not be measured.");
            return;
        };
        let Some(before) = before else {
            freeing.before = Some(bytes);
            self.release();
            self.bus.send_later(Event::Settled, Duration::from_secs(2));
            return;
        };
        let freed = Freed {
            before,
            after: bytes,
            slept: freeing.slept,
        };
        self.rest.freeing = None;
        self.tabs.set_freeing(false, Some(freed));
        let mb = |bytes: u64| bytes >> 20;
        let tabs = match freed.slept {
            0 => String::new(),
            1 => " One tab is asleep now.".into(),
            n => format!(" {n} tabs are asleep now."),
        };
        self.tabs.set_status(format!(
            "Memory before: {} MB. Now: {} MB.{tabs}",
            mb(before),
            mb(bytes)
        ));
    }

    fn release(&mut self) {
        let hidden: Vec<TabId> = self
            .rest
            .lives
            .iter()
            .filter(|(_, life)| life.hidden.is_some() && life.waiting.is_none())
            .map(|(&id, _)| id)
            .collect();
        for id in hidden {
            let awake = self
                .tabs
                .tab(id)
                .is_some_and(|t| matches!(t.lifecycle, Lifecycle::Background | Lifecycle::Frozen));
            if awake && self.reasons(id) == Reasons::default() {
                self.begin(id, Goal::Discard);
            } else if let Some(view) = self.views.get_mut(&id) {
                view.collect_garbage();
            }
        }
        if let Some(view) = self.views.values_mut().next() {
            view.press();
        }
    }

    pub(super) fn settled(&mut self) {
        let busy = self.rest.lives.values().any(|l| l.waiting.is_some())
            || self
                .views
                .values()
                .any(|v| v.closing == Some(Closing::Rest));
        let Some(freeing) = &mut self.rest.freeing else {
            return;
        };
        freeing.rounds += 1;
        if busy && freeing.rounds < 5 {
            self.bus.send_later(Event::Settled, Duration::from_secs(1));
        } else if !weigh(&self.bus) {
            self.weighed(None);
        }
    }
}

impl Life {
    fn new(key: Key) -> Self {
        Self {
            key,
            hidden: None,
            not_before: Duration::ZERO,
            held: Reasons::default(),
            typed: false,
            waiting: None,
            listen: Duration::ZERO,
            frozen: false,
        }
    }
}
