//! Looks for updates of an installed Ferrum now and then. Everything slow happens on a
//! thread of its own, and what it found out comes back as an event.
use crate::bootstrap;
use crate::events::{Event, Events};
use ferrum_contract::{Update, UpdateState};
use ferrum_update::crypto::{self, PublicKey};
use ferrum_update::fetch::Source;
use ferrum_update::install::Installed;
use ferrum_update::manifest::Version;
use ferrum_update::process::{Quiet, chance};
use ferrum_update::setup::Places;
use ferrum_update::updater::{self, Outcome, Request, Step};
use ferrum_update::{Problem, network, now};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
/// Several windows and restarts share one check in this time.
const RECENT: u64 = 5 * HOUR;
/// A browser that runs this long with its message loop did start.
const HEALTHY: Duration = Duration::from_secs(5);

pub enum Report {
    /// The browser still runs some seconds after its start.
    Healthy,
    /// Time to look. Only the last timer counts.
    Due(u64),
    Step(Step),
    Done(Answer),
}

pub enum Answer {
    Found(Result<Outcome, Problem>),
    Metered,
    /// Nothing was asked, because it was not yet time or the user does not want it.
    Later(u64),
}

pub struct Updates {
    bus: Events,
    installed: Option<Installed>,
    private: bool,
    keys: Vec<PublicKey>,
    view: Update,
    timer: u64,
    working: bool,
    stop: Arc<AtomicBool>,
}

impl Updates {
    pub fn new(bus: Events, installed: Option<Installed>, private: bool) -> Self {
        let keys = crypto::keys();
        let known = installed.as_ref().and_then(|i| i.root.state().ok());
        let state = match (&installed, &known) {
            (None, _) => UpdateState::NotInstalled,
            _ if private => UpdateState::Private,
            _ if keys.is_empty() => UpdateState::NoKey,
            (Some(own), Some(state)) if state.current != own.entry => {
                UpdateState::Ready(state.current.version.clone())
            }
            (Some(own), Some(state)) => match state.failed.last() {
                Some(failed) if Version::parse(failed) > Version::parse(&own.entry.version) => {
                    UpdateState::Failed(Problem::FailedBefore(failed.clone()).text())
                }
                _ => UpdateState::Unknown,
            },
            _ => UpdateState::Unknown,
        };
        Self {
            bus,
            installed,
            private,
            keys,
            view: Update {
                engine: bootstrap::CHROMIUM.into(),
                state,
                automatic: known.is_some_and(|s| s.automatic),
            },
            timer: 0,
            working: false,
            stop: Arc::default(),
        }
    }

    pub fn view(&self) -> Update {
        self.view.clone()
    }

    pub fn installed(&self) -> Option<&Installed> {
        self.installed.as_ref()
    }

    /// Chromium is ready and the window works.
    pub fn begin(&mut self) {
        if self.installed.is_some() {
            self.bus.send_later(Event::Update(Report::Healthy), HEALTHY);
        }
        // The first minutes belong to the pages of the user.
        self.after(MINUTE + chance(2 * MINUTE));
    }

    fn after(&mut self, seconds: u64) {
        if !self.view.is_possible() {
            return;
        }
        #[cfg(debug_assertions)]
        let seconds = if std::env::var_os("FERRUM_TEST_UPDATE_SOON").is_some() {
            1
        } else {
            seconds
        };
        self.timer += 1;
        self.bus.send_later(
            Event::Update(Report::Due(self.timer)),
            Duration::from_secs(seconds),
        );
    }

    /// Returns whether the interface changes.
    pub fn handle(&mut self, report: Report) -> bool {
        match report {
            Report::Healthy => {
                self.healthy();
                return false;
            }
            Report::Due(timer) => {
                if timer == self.timer {
                    self.look(false);
                }
                return false;
            }
            Report::Step(Step::Downloading(version, done, total)) => {
                let percent = (done * 100 / total.max(1)).min(100) as u8;
                self.view.state = UpdateState::Downloading { version, percent };
            }
            Report::Step(Step::Preparing(version)) => {
                self.view.state = UpdateState::Preparing(version);
            }
            Report::Done(answer) => {
                self.working = false;
                self.answer(answer);
            }
        }
        true
    }

    fn answer(&mut self, answer: Answer) {
        let wait = match &answer {
            Answer::Later(seconds) => *seconds,
            Answer::Metered | Answer::Found(Err(Problem::Offline | Problem::Busy)) => {
                HOUR + chance(HOUR)
            }
            _ => 6 * HOUR + chance(4 * HOUR),
        };
        match answer {
            Answer::Found(Ok(Outcome::Current)) => self.view.state = UpdateState::Current,
            Answer::Found(Ok(Outcome::Ready(version))) => {
                self.view.state = UpdateState::Ready(version);
            }
            Answer::Found(Err(problem)) => self.view.state = self.fall_back(problem.text()),
            Answer::Metered => self.view.state = UpdateState::Waiting,
            Answer::Later(_) => {
                if let Some(version) = self.waiting() {
                    self.view.state = UpdateState::Ready(version);
                }
            }
        }
        self.after(wait);
    }

    /// An update that is already there stays offered when a later look fails.
    fn fall_back(&self, reason: String) -> UpdateState {
        self.waiting()
            .map_or(UpdateState::Failed(reason), UpdateState::Ready)
    }

    /// Another window may have brought an update as well.
    fn waiting(&self) -> Option<String> {
        let own = self.installed.as_ref()?;
        let state = own.root.state().ok()?;
        (state.current != own.entry).then_some(state.current.version)
    }

    /// Asks GitHub. By itself only if it is time and the connection is not billed by data.
    pub fn look(&mut self, asked: bool) {
        let Some(installed) = self.installed.clone() else {
            return;
        };
        if self.working || !self.view.is_possible() {
            return;
        }
        let (bus, keys, stop) = (self.bus.clone(), self.keys.clone(), self.stop.clone());
        let started = thread::Builder::new()
            .name("updates".into())
            .spawn(move || {
                let _quiet = if asked { None } else { Quiet::begin() };
                let answer = work(&installed, &keys, &stop, asked, &bus);
                bus.send(Event::Update(Report::Done(answer)));
            });
        self.working = started.is_ok();
        if asked && self.working && !matches!(self.view.state, UpdateState::Ready(_)) {
            self.view.state = UpdateState::Checking;
        }
    }

    pub fn set_automatic(&mut self, on: bool) {
        let Some(installed) = &self.installed else {
            return;
        };
        if installed.root.change(|s| s.automatic = on).is_err() {
            self.view.state = self.fall_back(Problem::Disk.text());
            return;
        }
        self.view.automatic = on;
        if on {
            self.after(MINUTE);
        }
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.view.state, UpdateState::Ready(_))
    }

    fn healthy(&self) {
        let Some(installed) = self.installed.clone() else {
            return;
        };
        // The launcher may wait for this, so it does not wait for anything else.
        let _ = installed.proved();
        let private = self.private;
        let _ = thread::Builder::new()
            .name("old-versions".into())
            .spawn(move || {
                let _quiet = Quiet::begin();
                if private {
                    return;
                }
                let _ = installed.settle();
                if let Some(places) = Places::of_user() {
                    let _ = places.renew(&installed.root, &installed.entry.version);
                }
            });
    }

    /// The browser ends. A download continues at the next start where it stopped.
    pub fn end(&self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn work(
    installed: &Installed,
    keys: &[PublicKey],
    stop: &AtomicBool,
    asked: bool,
    bus: &Events,
) -> Answer {
    if !asked {
        let Ok(state) = installed.root.state() else {
            return Answer::Later(HOUR);
        };
        let since = now().checked_sub(state.checked);
        if !state.automatic {
            return Answer::Later(6 * HOUR);
        }
        // A clock that was set back must not stop updates for years.
        if let Some(since) = since.filter(|s| *s < RECENT) {
            return Answer::Later(RECENT - since + chance(HOUR));
        }
        if network::is_metered() {
            return Answer::Metered;
        }
    }
    let request = Request {
        source: &Source::of_build(),
        keys,
        now: now(),
        stop,
    };
    let result = updater::run(installed, &request, &mut |step| {
        bus.send(Event::Update(Report::Step(step)));
    });
    Answer::Found(result)
}

/// Starts the next version once nothing of this one uses the profile any more.
pub fn restart(installed: &Installed, profile: &str) -> bool {
    let mut command = Command::new(installed.root.launcher());
    if profile != "default" {
        command.args(["--profile", profile]);
    }
    command
        .current_dir(installed.root.path())
        .spawn()
        .is_ok()
}
