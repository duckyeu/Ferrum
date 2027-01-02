//! Windows browser-process credential store. No CEF client, IPC or web capability.
//! Keep the account list and the reveal callback inside a trusted native dialog.
#![cfg(windows)]

mod csv;
mod dpapi;
mod hello;
mod store;

use ferrum_core::navigation::{WebUrl, clean_title, origin};
use serde::{Deserialize, Serialize};
pub use store::{Home, Vault};
use zeroize::Zeroizing;

/// Deliberately contains no raw OS error text, personal data or path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Unavailable,
    Denied,
    InUse,
    Storage,
    Damaged,
    Protection,
    InvalidOrigin,
    InvalidUsername,
    InvalidPassword,
    Duplicate,
    Missing,
    Limit,
    InvalidCsv,
    UnsafeFile,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Never implement Clone, Debug, Display, or serde for clear text.
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(value: String) -> Result<Self> {
        let value = Zeroizing::new(value);
        check_password(&value)?;
        Ok(Self(value))
    }

    /// The alphabet has exactly 64 symbols. Each byte gives six unbiased bits.
    pub fn generate(length: usize) -> Result<Self> {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        if !(16..=128).contains(&length) {
            return Err(Error::InvalidPassword);
        }
        let mut bytes = Zeroizing::new([0u8; 128]);
        dpapi::random(&mut bytes[..length])?;
        let mut text = Zeroizing::new(String::with_capacity(length));
        for &byte in &bytes[..length] {
            text.push(char::from(ALPHABET[usize::from(byte & 63)]));
        }
        Ok(Self(text))
    }

    /// Borrow only for immediate trusted local use. Do not copy into a UI snapshot.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

fn check_password(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 4096 || value.contains('\0') {
        return Err(Error::InvalidPassword);
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub id: u64,
    pub origin: String,
    pub username: String,
}

fn secure_origin(url: &str) -> Result<String> {
    let web = WebUrl::parse(url).ok_or(Error::InvalidOrigin)?;
    let site = origin(web.as_str()).ok_or(Error::InvalidOrigin)?;
    if !site.starts_with("https://") || site.len() > 512 {
        return Err(Error::InvalidOrigin);
    }
    Ok(site.to_owned())
}

impl Account {
    fn new(id: u64, url: &str, username: &str) -> Result<Self> {
        // Never silently change account identity, even when the display is sanitized.
        if username.len() > 1024 || clean_title(username) != username {
            return Err(Error::InvalidUsername);
        }
        Ok(Self {
            id,
            origin: secure_origin(url)?,
            username: username.to_owned(),
        })
    }

    pub fn matches_origin(&self, url: &str) -> bool {
        secure_origin(url).is_ok_and(|origin| origin == self.origin)
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportReport {
    pub added: usize,
    pub duplicates: usize,
    /// Accounts that are already here or earlier in the file, with another password.
    pub different: usize,
    pub skipped: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_match_only_the_normalized_secure_origin() {
        let account = Account::new(1, "https://EXAMPLE.test:443/p?q=1#where", "a").unwrap();
        assert_eq!(account.origin, "https://example.test");
        assert!(account.matches_origin("https://example.test/login"));
        for url in [
            "http://example.test",
            "https://example.test:444",
            "https://www.example.test",
            "https://example.test.other.test",
            "https://example.test@other.test",
            "https://other.test@example.test",
            "ferrum://settings",
            "file:///test",
        ] {
            assert!(!account.matches_origin(url));
        }
        assert!(Account::new(2, "https://example.test", "abc\u{202e}").is_err());
    }

    #[test]
    fn generated_passwords_are_bounded_and_use_the_system_rng() {
        assert!(Secret::generate(15).is_err());
        assert!(Secret::generate(129).is_err());
        assert!(Secret::new(String::new()).is_err());
        assert!(Secret::new("\0".into()).is_err());
        for len in [16, 24, 128] {
            let a = Secret::generate(len).unwrap();
            let b = Secret::generate(len).unwrap();
            assert_eq!(a.expose().len(), len);
            assert!(a.expose().is_ascii());
            assert!(a.expose() != b.expose());
        }
    }
}
