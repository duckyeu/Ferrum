//! What the settings, the toolbar and the menu say about updates.
use super::settings::{Control, Row};
use crate::app::{Msg, Shell};
use crate::widgets::{IconButton, View};
use ferrum_contract::{Command, UpdateAction, UpdateState};
use ferrum_ui::Id;
use ferrum_ui::shape::Icon;
use std::borrow::Cow;

const SECTION: &str = "Updates";
const OFF: &str = "Automatic updates are off. Chromium is a target of attacks, so look yourself often or turn them on.";

/// A sentence about the state, and what can be done about it.
fn status(state: &UpdateState, automatic: bool) -> (Cow<'static, str>, Control) {
    let check = || {
        Control::Button(
            "Check now",
            Msg::Do(Command::Update(UpdateAction::Check)),
        )
    };
    let word = |text: &str| Control::Text(text.into());
    match state {
        UpdateState::NotInstalled => (
            "This copy runs from a folder and does not update itself. Start Install-Ferrum in that folder to install it, if it has one.".into(),
            word("Not installed"),
        ),
        UpdateState::NoKey => (
            "This build has no key to check updates with, so it does not look for any.".into(),
            word("Unavailable"),
        ),
        UpdateState::Private => (
            "Private windows neither look for updates nor download them. Your other windows do.".into(),
            word("Not here"),
        ),
        UpdateState::Unknown if !automatic => (OFF.into(), check()),
        UpdateState::Unknown => ("Ferrum looks a few times a day.".into(), check()),
        UpdateState::Checking => ("Asking GitHub…".into(), word("Checking")),
        UpdateState::Current if !automatic => {
            (format!("Ferrum is up to date. {OFF}").into(), check())
        }
        UpdateState::Current => ("Ferrum is up to date.".into(), check()),
        UpdateState::Downloading { version, percent } => (
            format!("Downloading version {version}. You can go on working.").into(),
            Control::Text(format!("{percent} %")),
        ),
        UpdateState::Preparing(version) => (
            format!("Checking and unpacking version {version}.").into(),
            word("Almost ready"),
        ),
        UpdateState::Waiting => (
            "This connection is metered, so Ferrum waits for another one. Check now to download anyway.".into(),
            check(),
        ),
        UpdateState::Ready(version) => (
            format!("Version {version} starts the next time you open Ferrum. Your tabs come back if you restart now.").into(),
            Control::Button(
                "Restart",
                Msg::Do(Command::Update(UpdateAction::Restart)),
            ),
        ),
        UpdateState::Failed(reason) => (reason.clone().into(), check()),
    }
}

impl Shell {
    pub fn update_rows(&self) -> Vec<Row> {
        let update = &self.view.update;
        let (detail, control) = status(&update.state, update.automatic);
        let mut rows = vec![
            Row {
                section: SECTION,
                title: "Status",
                detail,
                words: "update upgrade check restart new version",
                control,
            },
            Row {
                section: SECTION,
                title: "Version",
                detail: "".into(),
                words: "update ferrum about",
                control: Control::Text(env!("CARGO_PKG_VERSION").into()),
            },
            Row {
                section: SECTION,
                title: "Chromium",
                detail: "".into(),
                words: "update engine version about",
                control: Control::Text(update.engine.clone()),
            },
        ];
        if update.is_possible() {
            let on = update.automatic;
            rows.insert(
                1,
                Row {
                    section: SECTION,
                    title: "Update automatically",
                    detail: "Asks GitHub a few times a day and downloads new versions signed by Ferrum's developers. GitHub sees your IP address, as with any visit. Ferrum sends nothing about you or this computer.".into(),
                    words: "update automatic background privacy ip address",
                    control: Control::Switch(
                        on,
                        Msg::Do(Command::Update(UpdateAction::Automatic(!on))),
                    ),
                },
            );
        }
        rows
    }

    /// The version that waits for a restart.
    pub fn waiting_update(&self) -> Option<&str> {
        match &self.view.update.state {
            UpdateState::Ready(version) => Some(version),
            _ => None,
        }
    }

    /// Only there while a new version waits.
    pub fn update_button(&self, ui: &mut View) {
        let Some(version) = self.waiting_update() else {
            return;
        };
        let label = format!("Restart to update to version {version}");
        IconButton {
            width: self.m.control + 4.0,
            height: self.m.control,
            ..IconButton::new(Icon::Reopen, &label, "update")
        }
        .show(
            ui,
            &self.c,
            Id::new("update"),
            Msg::Do(Command::Update(UpdateAction::Restart)),
        );
    }
}
