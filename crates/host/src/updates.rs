//! Looks for updates of an installed Ferrum now and then. Everything slow happens on a
//! thread of its own, and what it found out comes back as an event.
use crate::bootstrap;
use crate::events::{Event, Events};
use ferrum_contract::{Update, UpdateState};
use ferrum_update::crypto::{self, PublicKey};
use ferrum_update::install::{Installed, State};
use ferrum_update::manifest::Version;
use ferrum_update::process::{Quiet, chance};
use ferrum_update::setup::Places;
use ferrum_update::source::Source;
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
    /// Whether the choice about automatic updates is on the disk.
    Chosen(bool),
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
    /// Whether the user asked for the look that is at work.
    asked: bool,
    /// Ends that look.
    stop: Arc<AtomicBool>,
    /// The last choice about automatic updates, and how many threads still write it down.
    choice: Arc<AtomicBool>,
    choosing: u32,
}

/// What to show while nothing is at work.
fn at_rest(own: &Installed, state: &State) -> UpdateState {
    if state.current != own.entry {
        return UpdateState::Ready(state.current.version.clone());
    }
    match state.failed.last() {
        Some(failed) if Version::parse(failed) > Version::parse(&own.entry.version) => {
            UpdateState::Failed(Problem::FailedBefore(failed.clone()).text())
        }
        _ => UpdateState::Unknown,
    }
}

impl Updates {
    pub fn new(bus: Events, installed: Option<Installed>, private: bool) -> Self {
        let keys = crypto::keys();
        let known = installed.as_ref().and_then(|i| i.root.glance().ok());
        let state = match (&installed, &known) {
            (None, _) => UpdateState::NotInstalled,
            _ if private => UpdateState::Private,
            _ if keys.is_empty() => UpdateState::NoKey,
            (Some(own), Some(state)) => at_rest(own, state),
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
            asked: false,
            stop: Arc::default(),
            choice: Arc::default(),
            choosing: 0,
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
            Report::Chosen(saved) => {
                self.choosing -= 1;
                if !saved {
                    self.refresh();
                    self.view.state = self.fall_back(Problem::Disk.text());
                }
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
            // Turned off, and perhaps on again since then.
            Answer::Found(Err(Problem::Stopped)) if self.view.automatic => MINUTE,
            _ => 6 * HOUR + chance(4 * HOUR),
        };
        match answer {
            Answer::Found(Ok(Outcome::Current)) => self.view.state = UpdateState::Current,
            Answer::Found(Ok(Outcome::Ready(version))) => {
                self.view.state = UpdateState::Ready(version);
            }
            Answer::Found(Err(Problem::Stopped)) => {
                self.view.state = self
                    .waiting()
                    .map_or(UpdateState::Unknown, UpdateState::Ready);
            }
            Answer::Found(Err(problem)) => self.view.state = self.fall_back(problem.text()),
            Answer::Metered => {
                self.view.state = self
                    .waiting()
                    .map_or(UpdateState::Waiting, UpdateState::Ready);
            }
            Answer::Later(_) => self.refresh(),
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
        let state = own.root.glance().ok()?;
        (state.current != own.entry).then_some(state.current.version)
    }

    /// Another window or the launcher may have changed what this one remembers.
    pub fn refresh(&mut self) {
        let Some(own) = self.installed.as_ref().filter(|_| self.view.is_possible()) else {
            return;
        };
        let Ok(state) = own.root.glance() else { return };
        if self.choosing == 0 {
            self.view.automatic = state.automatic;
        }
        let waits = state.current != own.entry;
        if !self.working && (waits || self.is_ready()) {
            self.view.state = at_rest(own, &state);
        }
    }

    /// Asks GitHub. By itself only if it is time and the connection is not billed by data.
    pub fn look(&mut self, asked: bool) {
        let Some(installed) = self.installed.clone() else {
            return;
        };
        if self.working || !self.view.is_possible() {
            return;
        }
        self.stop = Arc::default();
        self.asked = asked;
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
        let Some(installed) = self.installed.clone() else {
            return;
        };
        self.view.automatic = on;
        self.choice.store(on, Ordering::Release);
        let (bus, choice) = (self.bus.clone(), self.choice.clone());
        // Another process may hold the file for a while, and the window must not wait.
        let started = thread::Builder::new()
            .name("update-choice".into())
            .spawn(move || {
                // The last click counts, whichever thread comes first.
                let saved = installed
                    .root
                    .change(|s| s.automatic = choice.load(Ordering::Acquire));
                bus.send(Event::Update(Report::Chosen(saved.is_ok())));
            });
        if started.is_ok() {
            self.choosing += 1;
        } else {
            self.view.state = self.fall_back(Problem::Disk.text());
        }
        if on {
            self.after(MINUTE);
        } else if self.working && !self.asked {
            self.stop.store(true, Ordering::Release);
        }
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.view.state, UpdateState::Ready(_))
    }

    fn healthy(&self) {
        let Some(installed) = self.installed.clone() else {
            return;
        };
        let private = self.private;
        let _ = thread::Builder::new()
            .name("old-versions".into())
            .spawn(move || {
                // The launcher may wait for this, so it comes first and is not slowed down.
                let _ = installed.proved();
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
    command.current_dir(installed.root.path()).spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_update::install::{Entry, LAUNCHER, PROGRAM, Root};
    use ferrum_update::manifest::Kind;
    use ferrum_update::package::{Index, index_name};
    use std::fs::{self, File};
    use std::path::Path;
    use std::time::Instant;

    fn add(root: &Root, version: &str) -> Entry {
        let work = root.work().unwrap();
        let staging = root.stage(&work).unwrap();
        let folder = staging.folder();
        let app = [PROGRAM, "ferrum.dll", LAUNCHER].map(String::from).to_vec();
        for (kind, files) in [(Kind::App, app), (Kind::Engine, vec!["libcef.dll".into()])] {
            for file in &files {
                fs::write(folder.join(file), version).unwrap();
            }
            let index = Index::of(folder, kind, version, files).unwrap();
            fs::write(folder.join(index_name(kind)), index.bytes().unwrap()).unwrap();
        }
        let entry = root.complete(staging, &work).unwrap();
        root.switch(entry.clone(), &work).unwrap();
        entry
    }

    /// A window of version 0.1.0 that has a key.
    fn window(folder: &Path) -> (Updates, Root) {
        let root = Root::at(folder.to_owned());
        let entry = add(&root, "0.1.0");
        let program = folder.join("versions").join(entry.folder).join(PROGRAM);
        let installed = Installed::from_program(&program);
        assert!(installed.is_some());
        let mut updates = Updates::new(Events::deaf(), installed, false);
        updates.view.state = UpdateState::Current;
        (updates, root)
    }

    fn ready() -> UpdateState {
        UpdateState::Ready("0.2.0".into())
    }

    #[test]
    fn an_update_that_waits_stays_offered() {
        let folder = tempfile::tempdir().unwrap();
        let (mut updates, root) = window(folder.path());
        updates.handle(Report::Done(Answer::Metered));
        assert_eq!(updates.view.state, UpdateState::Waiting);
        add(&root, "0.2.0");
        for answer in [
            Answer::Metered,
            Answer::Later(1),
            Answer::Found(Err(Problem::Offline)),
            Answer::Found(Err(Problem::Stopped)),
        ] {
            updates.view.state = UpdateState::Current;
            updates.handle(Report::Done(answer));
            assert_eq!(updates.view.state, ready());
        }
    }

    #[test]
    fn what_other_windows_did_is_noticed() {
        let folder = tempfile::tempdir().unwrap();
        let (mut updates, root) = window(folder.path());
        root.change(|s| s.automatic = false).unwrap();
        let old = root.state().unwrap().current;
        add(&root, "0.2.0");
        updates.refresh();
        assert_eq!(updates.view.state, ready());
        assert!(!updates.view.automatic);
        // It did not start for another profile.
        root.change(|s| {
            s.current = old;
            s.failed = vec!["0.2.0".into()];
        })
        .unwrap();
        updates.handle(Report::Done(Answer::Later(1)));
        assert!(!updates.is_ready());
        // What a look reports now is newer than the disk.
        updates.working = true;
        updates.view.state = UpdateState::Preparing("0.3.0".into());
        updates.refresh();
        assert_eq!(updates.view.state, UpdateState::Preparing("0.3.0".into()));
    }

    #[test]
    fn turning_updates_off_ends_a_download_that_nobody_asked_for() {
        let folder = tempfile::tempdir().unwrap();
        let (mut updates, _) = window(folder.path());
        for (asked, stops) in [(false, true), (true, false)] {
            (updates.working, updates.asked) = (true, asked);
            updates.stop = Arc::default();
            updates.set_automatic(true);
            assert!(!updates.stop.load(Ordering::Acquire));
            updates.set_automatic(false);
            assert_eq!(updates.stop.load(Ordering::Acquire), stops);
        }
        updates.handle(Report::Done(Answer::Found(Err(Problem::Stopped))));
        assert_eq!(updates.view.state, UpdateState::Unknown);
    }

    /// Another process writes the state and takes long.
    #[test]
    fn the_switch_does_not_wait_for_the_disk_and_the_last_click_counts() {
        let folder = tempfile::tempdir().unwrap();
        let (mut updates, root) = window(folder.path());
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.path().join("state.lock"))
            .unwrap();
        lock.lock().unwrap();
        let other = thread::spawn(move || {
            thread::sleep(Duration::from_secs(1));
            drop(lock);
        });
        let begin = Instant::now();
        for on in [false, true, false, true, false] {
            updates.set_automatic(on);
            updates.refresh();
            assert_eq!(updates.view.automatic, on, "the switch jumped back");
        }
        assert!(begin.elapsed() < Duration::from_millis(700));
        other.join().unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while root.state().unwrap().automatic {
            assert!(Instant::now() < end, "not written down");
            thread::sleep(Duration::from_millis(20));
        }
        thread::sleep(Duration::from_millis(200));
        assert!(!root.state().unwrap().automatic);
    }

    #[test]
    fn the_removal_looks_at_the_lock_that_profiles_use() {
        assert_eq!(
            ferrum_update::setup::PROFILE_LOCK,
            ferrum_core::profile::LOCK
        );
    }
}
