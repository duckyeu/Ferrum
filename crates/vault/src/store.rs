use crate::{Account, Error, ImportReport, Result, Secret, check_password, csv, dpapi, hello};
use ferrum_core::profile::Profile;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};
use zeroize::Zeroizing;

const MAX_ACCOUNTS: usize = 5_000;
const MAX_FILE: usize = 32 * 1024 * 1024;
const NAME: &str = "vault.bin";

#[cfg(test)]
mod tests;

/// A capability obtained only from a successfully opened persistent profile.
/// Creating this descriptor performs no IO and decrypts nothing at startup.
pub struct Home(PathBuf);

impl Home {
    pub fn from_profile(profile: &Profile) -> Self {
        Self(profile.directory.clone())
    }

    /// The caller must keep the corresponding profile open while using the vault.
    pub fn open(&self) -> Result<Vault> {
        let directory = self.0.canonicalize().map_err(|_| Error::Storage)?;
        let lock = regular(&directory.join("vault.lock"), true).map_err(|_| Error::Storage)?;
        lock.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => Error::InUse,
            _ => Error::Storage,
        })?;
        let location = Location(directory);
        let db = location.load()?;
        Ok(Vault {
            location,
            db,
            _lock: lock,
        })
    }
}

/// No clear text password is ever part of this document. The index is sealed
/// separately so searching account names does not unwrap any saved passwords.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Database {
    version: u8,
    next_id: u64,
    records: Vec<Stored>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    account: Account,
    protected: Vec<u8>,
}

impl Database {
    fn validate(&self) -> Result<()> {
        if self.version != 1 || self.next_id == 0 || self.records.len() > MAX_ACCOUNTS {
            return Err(Error::Damaged);
        }
        let mut ids = HashSet::new();
        let mut accounts = HashSet::new();
        for row in &self.records {
            let a = &row.account;
            if a.id == 0
                || a.id >= self.next_id
                || !ids.insert(a.id)
                || !accounts.insert((&a.origin, &a.username))
                || row.protected.is_empty()
                || row.protected.len() > 16 * 1024
                || !Account::new(a.id, &a.origin, &a.username)
                    .is_ok_and(|clean| clean.origin == a.origin)
            {
                return Err(Error::Damaged);
            }
        }
        Ok(())
    }

    fn index(&self, id: u64) -> Result<usize> {
        self.records
            .iter()
            .position(|row| row.account.id == id)
            .ok_or(Error::Missing)
    }
}

fn regular(path: &Path, lock: bool) -> std::io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(lock)
        .create(lock)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let info = file.metadata()?;
    if !info.is_file() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(file)
}

struct Location(PathBuf);

impl Location {
    /// Public, domain-separated context, not a second key. An account's
    /// ciphertext cannot be silently reassigned to another origin or profile.
    fn context(&self, account: Option<&Account>) -> Vec<u8> {
        let mut bytes = b"Ferrum/vault/v1\0".to_vec();
        bytes.extend(self.0.as_os_str().as_encoded_bytes());
        if let Some(a) = account {
            bytes.extend(b"\0password\0");
            bytes.extend(a.id.to_le_bytes());
            bytes.extend(a.origin.as_bytes());
            bytes.push(0);
            bytes.extend(a.username.as_bytes());
        } else {
            bytes.extend(b"\0index");
        }
        bytes
    }

    fn load(&self) -> Result<Database> {
        let file = match regular(&self.0.join(NAME), false) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Database {
                    version: 1,
                    next_id: 1,
                    records: vec![],
                });
            }
            Err(_) => return Err(Error::Storage),
        };
        let mut bytes = Vec::new();
        file.take(MAX_FILE as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Storage)?;
        if bytes.is_empty() || bytes.len() > MAX_FILE {
            return Err(Error::Damaged);
        }
        let db: Database = dpapi::unseal(&bytes, &self.context(None), |input| {
            serde_json::from_slice(input).map_err(|_| Error::Damaged)
        })?;
        db.validate()?;
        Ok(db)
    }

    fn save(&self, db: &Database) -> Result<()> {
        db.validate()?;
        let body = Zeroizing::new(serde_json::to_vec(db).map_err(|_| Error::Storage)?);
        if body.len() > MAX_FILE {
            return Err(Error::Limit);
        }
        let sealed = dpapi::seal(&body, &self.context(None))?;
        if sealed.len() > MAX_FILE {
            return Err(Error::Limit);
        }
        let mut temp = NamedTempFile::new_in(&self.0).map_err(|_| Error::Storage)?;
        temp.write_all(&sealed).map_err(|_| Error::Storage)?;
        temp.as_file().sync_all().map_err(|_| Error::Storage)?;
        temp.persist(self.0.join(NAME))
            .map_err(|_| Error::Storage)?;
        Ok(())
    }

    fn protect(&self, account: Account, password: &str) -> Result<Stored> {
        check_password(password)?;
        let protected = dpapi::seal(password.as_bytes(), &self.context(Some(&account)))?;
        Ok(Stored { account, protected })
    }
}

/// The only writer for this profile. Use on a worker, never a renderer.
/// Every public mutation and reveal requires a new successful verification.
pub struct Vault {
    location: Location,
    db: Database,
    _lock: File,
}

impl Vault {
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &Account> {
        self.db.records.iter().map(|row| &row.account)
    }

    pub fn add(&mut self, owner: isize, url: &str, username: &str, secret: Secret) -> Result<u64> {
        hello::verify(owner, "Save a password in Ferrum")?;
        self.put(None, url, username, secret.expose())
    }

    /// Without a secret the saved password stays, and never leaves this function.
    pub fn update(
        &mut self,
        owner: isize,
        id: u64,
        url: &str,
        username: &str,
        secret: Option<Secret>,
    ) -> Result<()> {
        self.db.index(id)?;
        hello::verify(owner, "Change a saved password in Ferrum")?;
        match secret {
            Some(secret) => self.put(Some(id), url, username, secret.expose()),
            None => self.move_to(id, url, username),
        }
        .map(|_| ())
    }

    pub fn remove(&mut self, owner: isize, id: u64) -> Result<()> {
        self.db.index(id)?;
        hello::verify(owner, "Delete a saved password from Ferrum")?;
        self.delete(id)
    }

    pub fn reveal(&self, owner: isize, id: u64, show: impl FnOnce(&str)) -> Result<()> {
        let row = &self.db.records[self.db.index(id)?];
        hello::verify(owner, "Show one saved password in Ferrum")?;
        self.show(row, show)
    }

    /// The same as `reveal`, with a question that says what happens next.
    pub fn copy(&self, owner: isize, id: u64, take: impl FnOnce(&str)) -> Result<()> {
        let row = &self.db.records[self.db.index(id)?];
        hello::verify(owner, "Copy one saved password from Ferrum")?;
        self.show(row, take)
    }

    pub fn import_csv(&mut self, owner: isize, path: &Path) -> Result<ImportReport> {
        hello::verify(owner, "Import a password export into Ferrum")?;
        self.import(&csv::read(path)?)
    }

    fn show(&self, row: &Stored, show: impl FnOnce(&str)) -> Result<()> {
        dpapi::unseal(
            &row.protected,
            &self.location.context(Some(&row.account)),
            |bytes| {
                let value = std::str::from_utf8(bytes).map_err(|_| Error::Damaged)?;
                check_password(value).map_err(|_| Error::Damaged)?;
                show(value);
                Ok(())
            },
        )
    }

    fn commit(&mut self, db: Database) -> Result<()> {
        self.location.save(&db)?;
        self.db = db;
        Ok(())
    }

    fn put(
        &mut self,
        replace: Option<u64>,
        url: &str,
        username: &str,
        password: &str,
    ) -> Result<u64> {
        let id = replace.unwrap_or(self.db.next_id);
        let account = Account::new(id, url, username)?;
        if self
            .entries()
            .any(|a| a.id != id && a.origin == account.origin && a.username == username)
        {
            return Err(Error::Duplicate);
        }
        let mut db = self.db.clone();
        let record = self.location.protect(account, password)?;
        if replace.is_some() {
            let index = db.index(id)?;
            db.records[index] = record;
        } else {
            if db.records.len() >= MAX_ACCOUNTS {
                return Err(Error::Limit);
            }
            db.next_id = id.checked_add(1).ok_or(Error::Limit)?;
            db.records.push(record);
        }
        self.commit(db)?;
        Ok(id)
    }

    /// The site and the name are part of what protects a password, so it is sealed again.
    fn move_to(&mut self, id: u64, url: &str, username: &str) -> Result<u64> {
        // Room for every valid password, so that no copy is left behind by growing.
        let mut kept = Zeroizing::new(String::with_capacity(4096));
        let row = &self.db.records[self.db.index(id)?];
        self.show(row, |value| kept.push_str(value))?;
        self.put(Some(id), url, username, &kept)
    }

    fn delete(&mut self, id: u64) -> Result<()> {
        let mut db = self.db.clone();
        let index = db.index(id)?;
        db.records.remove(index);
        self.commit(db)
    }

    fn import(&mut self, input: &[u8]) -> Result<ImportReport> {
        let mut db = self.db.clone();
        let key = |a: &Account| (a.origin.clone(), a.username.clone());
        let mut known: HashMap<_, _> = self.entries().map(key).zip(0..).collect();
        let mut report = ImportReport::default();
        let omitted = csv::parse(input, |url, user, password| {
            let Ok(a) = Account::new(db.next_id, url, user) else {
                report.skipped += 1;
                return Ok(());
            };
            if check_password(password).is_err() {
                report.skipped += 1;
            } else if let Some(&here) = known.get(&key(&a)) {
                let mut same = false;
                let row: &Stored = &db.records[here];
                // One that cannot be read must not stop the import, and is not the same.
                let _ = self.show(row, |kept| same = kept == password);
                if same {
                    report.duplicates += 1;
                } else {
                    report.different += 1;
                }
            } else if db.records.len() >= MAX_ACCOUNTS {
                report.skipped += 1;
            } else {
                known.insert(key(&a), db.records.len());
                db.records.push(self.location.protect(a, password)?);
                db.next_id = db.next_id.checked_add(1).ok_or(Error::Limit)?;
                report.added += 1;
            }
            Ok(())
        })?;
        report.skipped += omitted;
        if report.added > 0 {
            self.commit(db)?;
        }
        Ok(report)
    }
}
