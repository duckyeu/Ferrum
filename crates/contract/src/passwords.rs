//! Saved passwords as the native page knows them. Nothing here can hold a password: a new
//! one goes from the form to the host, and a shown one from the host to the page, without
//! a command or a snapshot.
use std::fmt;
use std::sync::Arc;

/// An account whose password is saved.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub id: u64,
    /// Scheme, host and port.
    pub site: String,
    pub name: String,
}

/// Where somebody has accounts is nobody else's business either.
impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Login({})", self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Logins {
    /// The page is not in front, or the window is private.
    #[default]
    Closed,
    Opening,
    Open(Arc<[Login]>),
    /// Says why, in words for the user.
    Failed(&'static str),
}

/// How the last request ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub done: bool,
    pub text: Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Passwords {
    pub list: Logins,
    /// Windows asks the user, or the request is carried out.
    pub waiting: bool,
    pub note: Option<Note>,
    /// Counts requests that ended, so a form knows which answer is its own.
    pub finished: u64,
}

#[derive(Clone, PartialEq, Eq)]
pub enum PasswordAction {
    /// Reads the list again after it failed.
    Open,
    /// The host takes the password from the open form. An account that exists keeps the
    /// one it has if the field is empty.
    Save {
        id: Option<u64>,
        site: String,
        name: String,
    },
    /// Writes a new random password into the open form.
    Generate,
    Show(u64),
    Copy(u64),
    Delete(u64),
    /// Asks for a file that another browser exported.
    Import,
}

impl fmt::Debug for PasswordAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open => write!(f, "Open"),
            Self::Save { id, .. } => write!(f, "Save({id:?})"),
            Self::Generate => write!(f, "Generate"),
            Self::Show(id) => write!(f, "Show({id})"),
            Self::Copy(id) => write!(f, "Copy({id})"),
            Self::Delete(id) => write!(f, "Delete({id})"),
            Self::Import => write!(f, "Import"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_not_printed() {
        let login = Login {
            id: 7,
            site: "https://example.test".into(),
            name: "synthetic".into(),
        };
        let save = PasswordAction::Save {
            id: Some(7),
            site: login.site.clone(),
            name: login.name.clone(),
        };
        let all = Passwords {
            list: Logins::Open([login].into()),
            ..Default::default()
        };
        let text = format!("{all:?} {save:?}");
        assert!(text.contains("Login(7)") && text.contains("Save(Some(7))"));
        assert!(!text.contains("example") && !text.contains("synthetic"));
    }
}
