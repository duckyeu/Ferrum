//! Saved passwords. The vault belongs to one thread, because Windows Hello and the disk
//! must never hold up pages. It is only open while its page is in front.
//!
//! A password crosses threads as a `Secret`, which is wiped when it is dropped and can be
//! neither copied nor printed. Commands, snapshots and messages of this module have none.
use super::Application;
use crate::events::{Event, Events};
use crate::files;
use ferrum_contract::{Login, Logins, Note, Page, PasswordAction, Passwords};
use ferrum_vault::{Error, Home, ImportReport, Result, Secret, Vault};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// Longer than every site asks for, and short enough to type it from another screen.
const GENERATED: usize = 20;
/// A question of Windows can still be open when the window closes.
const LAST_WAIT: Duration = Duration::from_secs(2);

/// What the thread is asked to do. The number is the window that Windows asks above.
enum Task {
    Open,
    Close,
    Save {
        owner: isize,
        id: Option<u64>,
        site: String,
        name: String,
        secret: Option<Secret>,
    },
    Delete(isize, u64),
    Show(isize, u64),
    Copy(isize, u64),
    Import(isize, PathBuf),
}

pub enum Outcome {
    Listed(Result<Vec<Login>>),
    Saved(Result<()>),
    Deleted(Result<()>),
    Shown(u64, Result<Secret>),
    Copied(Result<Secret>),
    /// Nothing if no file was chosen.
    Imported(Option<Result<ImportReport>>),
}

struct Worker {
    tasks: Sender<Task>,
    ended: Receiver<()>,
}

fn open<'a>(home: &Home, vault: &'a mut Option<Vault>) -> Result<&'a mut Vault> {
    match vault {
        Some(vault) => Ok(vault),
        None => Ok(vault.insert(home.open()?)),
    }
}

fn list(vault: &Vault) -> Vec<Login> {
    let login = |a: &ferrum_vault::Account| Login {
        id: a.id,
        site: a.origin.clone(),
        name: a.username.clone(),
    };
    vault.entries().map(login).collect()
}

/// Returns what the vault hands out for a moment.
fn taken(read: impl FnOnce(&mut dyn FnMut(&str)) -> Result<()>) -> Result<Secret> {
    let mut secret = Err(Error::Damaged);
    read(&mut |text| secret = Secret::new(text.to_owned()))?;
    secret
}

fn work(home: &Home, tasks: &Receiver<Task>, bus: &Events) {
    let mut vault = None;
    while let Ok(task) = tasks.recv() {
        let open = open(home, &mut vault);
        let (outcome, changed) = match task {
            Task::Close => {
                vault = None;
                continue;
            }
            Task::Open => (None, true),
            Task::Save {
                owner,
                id,
                site,
                name,
                secret,
            } => {
                let saved = open.and_then(|v| match (id, secret) {
                    (Some(id), secret) => v.update(owner, id, &site, &name, secret),
                    (None, Some(secret)) => v.add(owner, &site, &name, secret).map(|_| ()),
                    (None, None) => Err(Error::InvalidPassword),
                });
                (Some(Outcome::Saved(saved)), saved.is_ok())
            }
            Task::Delete(owner, id) => {
                let gone = open.and_then(|v| v.remove(owner, id));
                (Some(Outcome::Deleted(gone)), gone.is_ok())
            }
            Task::Show(owner, id) => {
                let secret = open.and_then(|v| taken(|take| v.reveal(owner, id, take)));
                (Some(Outcome::Shown(id, secret)), false)
            }
            Task::Copy(owner, id) => {
                let secret = open.and_then(|v| taken(|take| v.copy(owner, id, take)));
                (Some(Outcome::Copied(secret)), false)
            }
            Task::Import(owner, path) => {
                let report = open.and_then(|v| v.import_csv(owner, &path));
                let some = report.is_ok_and(|r| r.added > 0);
                (Some(Outcome::Imported(Some(report))), some)
            }
        };
        // The list comes first, so an answer never shows an old one.
        if changed {
            let open = self::open(home, &mut vault);
            bus.send(Event::Vault(Outcome::Listed(open.map(|v| list(v)))));
        }
        if let Some(outcome) = outcome {
            bus.send(Event::Vault(outcome));
        }
    }
}

fn start(home: Home, bus: Events) -> Option<Worker> {
    let (tasks, inbox) = channel();
    let (end, ended) = channel();
    std::thread::Builder::new()
        .name("passwords".into())
        .spawn(move || {
            work(&home, &inbox, &bus);
            // The vault is closed now.
            let _ = end.send(());
        })
        .ok()?;
    Some(Worker { tasks, ended })
}

#[derive(Default)]
pub struct Keeper {
    /// Until the thread takes it. Private windows never have one.
    home: Option<Home>,
    worker: Option<Worker>,
    state: Passwords,
    front: bool,
}

impl Keeper {
    pub fn new(home: Option<Home>) -> Self {
        Self {
            home,
            ..Self::default()
        }
    }

    fn send(&mut self, bus: &Events, task: Task) -> bool {
        if self.worker.is_none() {
            self.worker = self.home.take().and_then(|home| start(home, bus.clone()));
        }
        self.worker
            .as_ref()
            .is_some_and(|w| w.tasks.send(task).is_ok())
    }

    fn open(&mut self, bus: &Events) {
        self.state.list = if self.send(bus, Task::Open) {
            Logins::Opening
        } else {
            Logins::Failed(BROKEN)
        };
    }

    /// Opens and closes the vault with its page. Returns whether something changed.
    fn follow(&mut self, bus: &Events, front: bool) -> bool {
        if std::mem::replace(&mut self.front, front) == front {
            return false;
        }
        self.state.note = None;
        if front {
            self.open(bus);
        } else {
            self.state.list = Logins::Closed;
            self.send(bus, Task::Close);
        }
        true
    }

    fn end(&mut self, done: bool, text: String) {
        self.state.waiting = false;
        self.state.finished += 1;
        self.state.note = (!text.is_empty()).then(|| Note {
            done,
            text: text.into(),
        });
    }

    /// Windows may be asking, or a file is being read.
    pub fn is_busy(&self) -> bool {
        self.state.waiting
    }

    /// Lets the thread finish before the profile is released.
    pub fn finish(&mut self) {
        self.home = None;
        if let Some(Worker { tasks, ended }) = self.worker.take() {
            drop(tasks);
            let _ = ended.recv_timeout(LAST_WAIT);
        }
    }
}

const BROKEN: &str = "Ferrum could not open the saved passwords.";

/// Why the list cannot be shown.
fn closed(error: Error) -> &'static str {
    match error {
        Error::InUse => "Another window of Ferrum uses the saved passwords. Close it first.",
        Error::Damaged => {
            "The file with the saved passwords is damaged. Ferrum did not change it, so a \
             backup can still replace it."
        }
        Error::Protection => {
            "Windows cannot decrypt the saved passwords. They belong to another Windows \
             account, another computer or another folder. Ferrum did not change them."
        }
        _ => BROKEN,
    }
}

/// Why nothing was done.
fn refused(error: Error) -> &'static str {
    match error {
        Error::Denied => "Windows did not confirm that it is you. Nothing was done.",
        Error::Unavailable => {
            "This needs Windows Hello, which is not set up or not available. You find it in \
             the Windows settings under Accounts, Sign-in options."
        }
        Error::InvalidOrigin => "Passwords are only kept for sites with https.",
        Error::InvalidUsername => "This user name cannot be saved.",
        Error::InvalidPassword => "This password cannot be saved.",
        Error::Duplicate => "There already is a password for this user name at this site.",
        Error::Missing => "This account is no longer there.",
        Error::Limit => "There is no more room for passwords.",
        Error::InvalidCsv => {
            "This file is not a password export that Ferrum understands. Nothing was imported."
        }
        Error::UnsafeFile => {
            "Choose a CSV file in an ordinary folder on this computer. Nothing was imported."
        }
        Error::Storage => "A file could not be read or written. Nothing was changed.",
        other => closed(other),
    }
}

/// What an import did, in words.
fn summary(report: ImportReport) -> String {
    let count = |n: usize| match n {
        1 => "1 password".to_owned(),
        n => format!("{n} passwords"),
    };
    let mut text = match report.added {
        0 => "No new passwords were imported.".to_owned(),
        n => format!("Imported {}.", count(n)),
    };
    if report.duplicates > 0 {
        text += &format!(" {} already here.", report.duplicates);
    }
    if report.skipped > 0 {
        text += &format!(" {} skipped, for example without https.", report.skipped);
    }
    if report.different > 0 {
        // Otherwise the user would delete the only copy of a newer password.
        text += &format!(
            " {} not imported, because another password is saved for the same account. Compare \
             them before you delete the file, which still holds all of them in clear text.",
            count(report.different)
        );
        return text;
    }
    text + " The file still holds them in clear text, so delete it now."
}

impl Application {
    /// The page in front decides whether the vault is open.
    pub(super) fn follow_passwords(&mut self, page: Option<Page>) {
        let front = page == Some(Page::Passwords) && !self.tabs.snapshot().private;
        if self.passwords.follow(&self.bus, front) {
            self.tabs.set_passwords(self.passwords.state.clone());
        }
    }

    pub(super) fn act_on_passwords(&mut self, action: PasswordAction) {
        let keeper = &mut self.passwords;
        if !keeper.front || keeper.state.waiting {
            return;
        }
        let owner = self.window.hwnd();
        keeper.state.note = None;
        let task = match action {
            PasswordAction::Open => {
                keeper.open(&self.bus);
                self.tabs.set_passwords(keeper.state.clone());
                return;
            }
            PasswordAction::Generate => {
                match Secret::generate(GENERATED) {
                    Ok(secret) => self.window.fill_password(secret.expose()),
                    Err(_) => keeper.end(false, "Windows has no random numbers.".into()),
                }
                self.tabs.set_passwords(keeper.state.clone());
                return;
            }
            PasswordAction::Save { id, site, name } => {
                // No field means that the form is gone, which is not an empty password.
                let typed = self.window.typed_password(|text| {
                    (!text.is_empty()).then(|| Secret::new(text.to_owned()))
                });
                let secret = typed
                    .ok_or(Error::InvalidPassword)
                    .and_then(Option::transpose);
                match secret {
                    Ok(secret) => Some(Task::Save {
                        owner,
                        id,
                        site,
                        name,
                        secret,
                    }),
                    Err(error) => {
                        keeper.end(false, refused(error).into());
                        None
                    }
                }
            }
            PasswordAction::Delete(id) => Some(Task::Delete(owner, id)),
            PasswordAction::Show(id) => Some(Task::Show(owner, id)),
            PasswordAction::Copy(id) => Some(Task::Copy(owner, id)),
            PasswordAction::Import => {
                keeper.state.waiting = true;
                let bus = self.bus.clone();
                // The dialog has a thread of its own: it changes how COM works there.
                if !files::choose_passwords(owner, move |path| {
                    bus.send(Event::PasswordFile(path));
                }) {
                    keeper.end(false, "The dialog could not open.".into());
                }
                None
            }
        };
        if let Some(task) = task {
            keeper.state.waiting = true;
            if !keeper.send(&self.bus, task) {
                keeper.end(false, BROKEN.into());
            }
        }
        self.tabs.set_passwords(keeper.state.clone());
    }

    /// The user chose a file with passwords, or none.
    pub(super) fn password_file(&mut self, path: Option<PathBuf>) {
        let owner = self.window.hwnd();
        let sent = path.map(|path| self.passwords.send(&self.bus, Task::Import(owner, path)));
        match sent {
            Some(true) => {}
            Some(false) => self.passwords_done(Outcome::Imported(Some(Err(Error::Storage)))),
            None => self.passwords_done(Outcome::Imported(None)),
        }
    }

    pub(super) fn passwords_done(&mut self, outcome: Outcome) {
        let keeper = &mut self.passwords;
        // Somebody who went to another tab did not ask for it there.
        let here = keeper.front && !self.shutdown;
        let (done, text) = match outcome {
            Outcome::Listed(list) => {
                if keeper.front {
                    keeper.state.list = match list {
                        Ok(list) => Logins::Open(list.into()),
                        Err(error) => Logins::Failed(closed(error)),
                    };
                    self.tabs.set_passwords(keeper.state.clone());
                }
                return;
            }
            Outcome::Saved(Ok(())) => (true, "Saved.".into()),
            Outcome::Deleted(Ok(())) => (true, "Deleted.".into()),
            Outcome::Shown(id, Ok(secret)) => {
                if here {
                    self.window.show_password(id, secret.expose());
                }
                // The page says the rest while the password is visible.
                (true, String::new())
            }
            Outcome::Copied(Ok(secret)) => {
                if here && self.window.copy_password(secret.expose()) {
                    (
                        true,
                        "Copied. Ferrum takes it off the clipboard after 30 seconds.".into(),
                    )
                } else {
                    (false, "The password could not be copied safely.".into())
                }
            }
            Outcome::Imported(Some(Ok(report))) => (true, summary(report)),
            Outcome::Imported(None) => (true, "No file was chosen.".into()),
            Outcome::Saved(Err(e))
            | Outcome::Deleted(Err(e))
            | Outcome::Shown(_, Err(e))
            | Outcome::Copied(Err(e))
            | Outcome::Imported(Some(Err(e))) => (false, refused(e).into()),
        };
        keeper.end(done, text.clone());
        if !keeper.front {
            keeper.state.note = None;
            keeper.send(&self.bus, Task::Close);
            if !text.is_empty() {
                self.tabs.set_status(text);
            }
        }
        self.tabs.set_passwords(keeper.state.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_end_with_a_warning_about_the_file() {
        let report = |added, duplicates, skipped| ImportReport {
            added,
            duplicates,
            skipped,
            different: 0,
        };
        let warning = " The file still holds them in clear text, so delete it now.";
        for (report, text) in [
            (report(1, 0, 0), "Imported 1 password."),
            (
                report(0, 2, 0),
                "No new passwords were imported. 2 already here.",
            ),
            (
                report(12, 1, 3),
                "Imported 12 passwords. 1 already here. 3 skipped, for example without https.",
            ),
        ] {
            assert_eq!(summary(report), format!("{text}{warning}"));
        }
        let mut report = report(1, 0, 0);
        report.different = 1;
        let text = summary(report);
        assert!(text.contains("1 password not imported") && !text.contains("delete it now"));
    }

    #[test]
    fn a_secret_that_was_not_handed_out_is_an_error() {
        assert!(taken(|_| Ok(())).is_err());
        assert!(matches!(taken(|_| Err(Error::Denied)), Err(Error::Denied)));
        let secret = taken(|take| {
            take("synthetic");
            Ok(())
        });
        assert!(secret.is_ok_and(|s| s.expose() == "synthetic"));
    }
}
