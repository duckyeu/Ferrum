//! The private key on the disk. Windows encrypts it for the user who made it, so a copy of
//! the file is worthless on another computer or for another user.
use ferrum_update::crypto::signing::{PrivateKey, wipe};
use ferrum_update::crypto::{PublicKey, hex, unhex};
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::*;

const REAL: &str = "ferrum-signing-key-1";
/// For trying the whole way. Such a key never signs something to publish.
const TEST: &str = "ferrum-test-key-1";
const BACKUP: &str = "ferrum-key-backup-1";
const CONTEXT: &[u8] = b"Ferrum release signing key";
const ROUNDS: u64 = 1_000_000;

pub struct Key {
    pub private: PrivateKey,
    pub test: bool,
}

fn wrong(text: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, text)
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        // Windows only reads it.
        pbData: bytes.as_ptr().cast_mut(),
    }
}

fn protect(data: &[u8], seal: bool) -> io::Result<Vec<u8>> {
    let (data, context) = (blob(data), blob(CONTEXT));
    let mut out = CRYPT_INTEGER_BLOB::default();
    let quiet = CRYPTPROTECT_UI_FORBIDDEN;
    // SAFETY: Inputs are alive during the calls. Windows allocates the output, which is
    // copied, wiped and released once.
    unsafe {
        let done = if seal {
            CryptProtectData(&data, null(), &context, null(), null(), quiet, &mut out)
        } else {
            CryptUnprotectData(&data, null_mut(), &context, null(), null(), quiet, &mut out)
        };
        if done == 0 || out.pbData.is_null() {
            return Err(wrong(
                "This key belongs to another Windows user or computer",
            ));
        }
        let bytes = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = bytes.to_vec();
        wipe(bytes);
        LocalFree(out.pbData.cast());
        Ok(copy)
    }
}

/// Never replaces a file. A lost key cannot be made again.
fn save_new(file: &Path, text: &str) -> io::Result<()> {
    let mut out = OpenOptions::new().write(true).create_new(true).open(file)?;
    out.write_all(text.as_bytes())?;
    out.sync_all()
}

/// The lines of a file that begins with this name.
fn fields<const N: usize>(text: &str, name: &str) -> Option<[String; N]> {
    let mut lines = text.lines();
    if lines.next()? != name {
        return None;
    }
    let rest: Vec<String> = lines.map(str::to_owned).collect();
    rest.try_into().ok()
}

fn bytes(text: &str) -> io::Result<Vec<u8>> {
    let pairs = text.as_bytes().chunks(2);
    pairs
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(unhex::<1>)
                .map(|[b]| b)
        })
        .collect::<Option<_>>()
        .ok_or_else(|| wrong("This is not a key file"))
}

impl Key {
    pub fn create(file: &Path, test: bool) -> io::Result<PublicKey> {
        let key = Self {
            private: PrivateKey::generate()?,
            test,
        };
        key.store(file)?;
        Ok(key.private.public())
    }

    fn store(&self, file: &Path) -> io::Result<()> {
        let name = if self.test { TEST } else { REAL };
        let sealed = protect(self.private.bytes(), true)?;
        let public = hex(&self.private.public());
        save_new(file, &format!("{name}\n{public}\n{}\n", hex(&sealed)))
    }

    pub fn open(file: &Path) -> io::Result<Self> {
        let text = fs::read_to_string(file)?;
        let real = fields::<2>(&text, REAL).map(|f| (f, false));
        let (fields, test) = real
            .or_else(|| fields::<2>(&text, TEST).map(|f| (f, true)))
            .ok_or_else(|| wrong("This is not a key file"))?;
        let mut secret = protect(&bytes(&fields[1])?, false)?;
        let private = PrivateKey::from_bytes(&secret);
        wipe(&mut secret);
        let private = private.ok_or_else(|| wrong("This is not a key file"))?;
        if hex(&private.public()) != fields[0] {
            return Err(wrong("The two halves of this key differ"));
        }
        Ok(Self { private, test })
    }

    /// A copy that only a passphrase protects, for a safe place away from this computer.
    pub fn back_up(&self, file: &Path, passphrase: &[u8]) -> io::Result<()> {
        if self.test || passphrase.len() < 16 {
            return Err(wrong(
                "A backup needs a real key and a passphrase of at least 16 characters",
            ));
        }
        let mut salt = [0; 32];
        // SAFETY: The output is a live local of this length.
        if unsafe {
            BCryptGenRandom(
                null_mut(),
                salt.as_mut_ptr(),
                32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        } != 0
        {
            return Err(io::Error::other("No random numbers"));
        }
        let sealed = seal(self.private.bytes(), passphrase, &salt)?;
        let public = hex(&self.private.public());
        save_new(
            file,
            &format!("{BACKUP}\n{public}\n{}\n{}\n", hex(&salt), hex(&sealed)),
        )
    }

    pub fn restore(backup: &Path, passphrase: &[u8], file: &Path) -> io::Result<PublicKey> {
        let text = fs::read_to_string(backup)?;
        let [public, salt, sealed] =
            fields::<3>(&text, BACKUP).ok_or_else(|| wrong("This is not a backup"))?;
        let mut secret = unseal(&bytes(&sealed)?, passphrase, &bytes(&salt)?)?;
        let private = PrivateKey::from_bytes(&secret);
        wipe(&mut secret);
        let private = private
            .filter(|p| hex(&p.public()) == public)
            .ok_or_else(|| wrong("The passphrase is wrong or the backup is damaged"))?;
        let key = Self {
            private,
            test: false,
        };
        key.store(file)?;
        Ok(key.private.public())
    }
}

struct Cipher(BCRYPT_KEY_HANDLE);

impl Drop for Cipher {
    fn drop(&mut self) {
        // SAFETY: Made by `cipher` and destroyed once.
        unsafe { BCryptDestroyKey(self.0) };
    }
}

/// AES-256 in Galois/Counter Mode with a key from PBKDF2. The salt is new for every backup,
/// so each key encrypts once and the nonce may be fixed.
fn cipher(passphrase: &[u8], salt: &[u8]) -> io::Result<Cipher> {
    let mut key = [0u8; 32];
    let mut handle = null_mut();
    // SAFETY: All buffers are alive and passed with their lengths.
    let status = unsafe {
        let status = BCryptDeriveKeyPBKDF2(
            BCRYPT_HMAC_SHA256_ALG_HANDLE,
            passphrase.as_ptr(),
            passphrase.len() as u32,
            salt.as_ptr(),
            salt.len() as u32,
            ROUNDS,
            key.as_mut_ptr(),
            32,
            0,
        );
        if status == 0 {
            BCryptGenerateSymmetricKey(
                BCRYPT_AES_GCM_ALG_HANDLE,
                &mut handle,
                null_mut(),
                0,
                key.as_ptr(),
                32,
                0,
            )
        } else {
            status
        }
    };
    wipe(&mut key);
    if status != 0 {
        return Err(io::Error::other("Windows could not derive a key"));
    }
    Ok(Cipher(handle))
}

const TAG: usize = 16;

fn mode(nonce: &mut [u8; 12], tag: *mut u8) -> BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
        pbNonce: nonce.as_mut_ptr(),
        cbNonce: nonce.len() as u32,
        pbTag: tag,
        cbTag: TAG as u32,
        ..Default::default()
    }
}

fn seal(data: &[u8], passphrase: &[u8], salt: &[u8]) -> io::Result<Vec<u8>> {
    let cipher = cipher(passphrase, salt)?;
    let mut out = vec![0; data.len() + TAG];
    let (body, tag) = out.split_at_mut(data.len());
    let mut nonce = [0; 12];
    let mode = mode(&mut nonce, tag.as_mut_ptr());
    let mut used = 0;
    // SAFETY: All buffers, also those that `mode` points to, are alive and have the lengths
    // that are passed.
    let status = unsafe {
        BCryptEncrypt(
            cipher.0,
            data.as_ptr(),
            data.len() as u32,
            (&raw const mode).cast(),
            null_mut(),
            0,
            body.as_mut_ptr(),
            body.len() as u32,
            &mut used,
            0,
        )
    };
    (status == 0 && used as usize == data.len())
        .then_some(out)
        .ok_or_else(|| io::Error::other("Windows could not encrypt"))
}

fn unseal(sealed: &[u8], passphrase: &[u8], salt: &[u8]) -> io::Result<Vec<u8>> {
    let refused = || wrong("The passphrase is wrong or the backup is damaged");
    let length = sealed.len().checked_sub(TAG).ok_or_else(refused)?;
    let cipher = cipher(passphrase, salt)?;
    let (body, tag) = sealed.split_at(length);
    let mut tag = tag.to_vec();
    let mut nonce = [0; 12];
    let mode = mode(&mut nonce, tag.as_mut_ptr());
    let mut out = vec![0; length];
    let mut used = 0;
    // SAFETY: As for encrypting.
    let status = unsafe {
        BCryptDecrypt(
            cipher.0,
            body.as_ptr(),
            body.len() as u32,
            (&raw const mode).cast(),
            null_mut(),
            0,
            out.as_mut_ptr(),
            out.len() as u32,
            &mut used,
            0,
        )
    };
    (status == 0 && used as usize == length)
        .then_some(out)
        .ok_or_else(refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_file_never_shows_the_secret_and_survives_a_backup() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str| folder.path().join(name);
        let public = Key::create(&file("key"), false).unwrap();
        assert!(Key::create(&file("key"), false).is_err(), "replaced a key");
        let key = Key::open(&file("key")).unwrap();
        assert!(!key.test && key.private.public() == public);
        let secret = hex(&key.private.bytes()[64..]);
        let pass = b"correct horse battery";
        assert!(key.back_up(&file("short"), b"short").is_err());
        key.back_up(&file("backup"), pass).unwrap();
        for name in ["key", "backup"] {
            let text = fs::read_to_string(file(name)).unwrap();
            assert!(text.contains(&hex(&public)) && !text.contains(&secret));
        }
        assert!(Key::restore(&file("backup"), b"wrong horse battery", &file("no")).is_err());
        assert!(!file("no").exists());
        assert!(Key::restore(&file("backup"), pass, &file("again")).unwrap() == public);
        let again = Key::open(&file("again")).unwrap();
        assert!(again.private.bytes() == key.private.bytes());
    }

    #[test]
    fn a_test_key_stays_one() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("key");
        Key::create(&file, true).unwrap();
        let key = Key::open(&file).unwrap();
        assert!(key.test);
        assert!(
            key.back_up(&folder.path().join("b"), b"correct horse battery")
                .is_err()
        );
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, text.replace('a', "b")).unwrap();
        assert!(Key::open(&file).is_err());
    }
}
