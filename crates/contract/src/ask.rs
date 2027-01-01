//! What a page asks the user, and what a site may do.
use std::fmt;

/// Something a page may only do after the user agreed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    Camera,
    Microphone,
    Location,
    Notifications,
    Clipboard,
    /// Several downloads without a click for each.
    Downloads,
    LocalNetwork,
    /// Programs on this computer that answer on the network.
    ThisComputer,
    Midi,
    Fonts,
    /// Size and position of all screens.
    Screens,
    /// Whether somebody uses the computer.
    Idle,
    /// Seeing the screen. Never remembered.
    Screen,
}

impl Permission {
    /// Everything that can be remembered for a site.
    pub const KEPT: [Self; 12] = [
        Self::Camera,
        Self::Microphone,
        Self::Location,
        Self::Notifications,
        Self::Clipboard,
        Self::Downloads,
        Self::LocalNetwork,
        Self::ThisComputer,
        Self::Midi,
        Self::Fonts,
        Self::Screens,
        Self::Idle,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Allowed,
    /// Until the user leaves the site.
    AllowedNow,
    Blocked,
}

/// A decision of the user that still counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub permission: Permission,
    pub access: Access,
}

/// A question of a page. Its texts are not trusted, the site is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: u64,
    /// Scheme, host and port.
    pub site: String,
    pub kind: Asked,
}

impl Question {
    /// The page can't go on without an answer, so the question has the keyboard.
    pub fn holds_page(&self) -> bool {
        !matches!(self.kind, Asked::Permissions { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Permissions {
        wants: Vec<Permission>,
        /// The answer can be remembered.
        keep: bool,
    },
    /// The page asked before, so the user may want to end this.
    Alert {
        text: String,
        again: bool,
    },
    Confirm {
        text: String,
        again: bool,
    },
    Prompt {
        text: String,
        preset: String,
        again: bool,
    },
    /// Changes on the page may be lost.
    Leave,
    Login {
        proxy: bool,
        encrypted: bool,
    },
}

/// A password. It never appears in debug output.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Closes the question. Nothing is allowed and nothing is remembered.
    No,
    Yes,
    Text(String),
    Login {
        name: String,
        password: Secret,
    },
    AllowOnce,
    AllowAlways,
    Block,
    /// The page shows no more messages until it is loaded again.
    Silence,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_is_never_printed() {
        let answer = Answer::Login {
            name: "me".into(),
            password: Secret("iron".into()),
        };
        assert!(!format!("{answer:?}").contains("iron"));
    }
}
