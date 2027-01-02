//! The private key on the disk. A passphrase encrypts it, and then Windows does so again for
//! the user who made it. A copy of the file is worthless on another computer, and another
//! program of the same user cannot open it without the passphrase.
use ferrum_update::crypto::signing::{PrivateKey, wipe};
use ferrum_update::crypto::{PublicKey, hex, unhex};
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::*;

const REAL: &str = "ferrum-signing-key-2";
/// For trying the whole way. Such a key never signs something to publish.
const TEST: &str = "ferrum-test-key-1";
const BACKUP: &str = "ferrum-key-backup-1";
const CONTEXT: &[u8] = b"Ferrum release signing key";
const ROUNDS: u64 = 1_000_000;

pub struct Key {
    pub private: PrivateKey,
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

/// What a key file says without its passphrase. Only a signature proves that it is true.
pub struct Label {
    pub public: PublicKey,
    pub test: bool,
}

/// Typed by a person, and wiped when it is dropped.
pub struct Passphrase(Vec<u8>);

impl Drop for Passphrase {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

impl Passphrase {
    pub fn new(text: Vec<u8>) -> Self {
        Self(text)
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.0 == other.0
    }

    fn for_new(&self) -> io::Result<&[u8]> {
        if self.0.len() < 16 {
            return Err(wrong("The passphrase needs at least 16 characters"));
        }
        Ok(&self.0)
    }
}

fn salt() -> io::Result<[u8; 32]> {
    let mut salt = [0; 32];
    let system = BCRYPT_USE_SYSTEM_PREFERRED_RNG;
    // SAFETY: The output is a live local of this length.
    match unsafe { BCryptGenRandom(null_mut(), salt.as_mut_ptr(), 32, system) } {
        0 => Ok(salt),
        _ => Err(io::Error::other("No random numbers")),
    }
}

fn label(public: &str, test: bool) -> io::Result<Label> {
    let public = unhex(public).ok_or_else(|| wrong("This is not a key file"))?;
    Ok(Label { public, test })
}

/// The label, and for a real key also salt and secret, for a test key only the secret.
fn parts(file: &Path) -> io::Result<(Label, Option<String>, String)> {
    let text = fs::read_to_string(file)?;
    if let Some([public, salt, sealed]) = fields(&text, REAL) {
        return Ok((label(&public, false)?, Some(salt), sealed));
    }
    let [public, sealed] = fields(&text, TEST).ok_or_else(|| wrong("This is not a key file"))?;
    Ok((label(&public, true)?, None, sealed))
}

pub fn look(file: &Path) -> io::Result<Label> {
    parts(file).map(|(label, _, _)| label)
}

impl Key {
    /// Without a passphrase it is a test key, which a test can use without a person.
    pub fn create(file: &Path, phrase: Option<&Passphrase>) -> io::Result<PublicKey> {
        let key = Self {
            private: PrivateKey::generate()?,
        };
        key.store(file, phrase)?;
        Ok(key.private.public())
    }

    /// Windows encrypts the file for this user, and a passphrase encrypts what is inside. So
    /// another program of the same user cannot use the key by itself.
    fn store(&self, file: &Path, phrase: Option<&Passphrase>) -> io::Result<()> {
        let public = hex(&self.private.public());
        let Some(phrase) = phrase else {
            let sealed = hex(&protect(self.private.bytes(), true)?);
            return save_new(file, &format!("{TEST}\n{public}\n{sealed}\n"));
        };
        let salt = salt()?;
        let inner = seal(self.private.bytes(), phrase.for_new()?, &salt)?;
        let sealed = hex(&protect(&inner, true)?);
        save_new(
            file,
            &format!("{REAL}\n{public}\n{}\n{sealed}\n", hex(&salt)),
        )
    }

    /// Asks for the passphrase only if the key has one.
    pub fn open(file: &Path, ask: &mut dyn FnMut() -> io::Result<Passphrase>) -> io::Result<Self> {
        let (label, salt, sealed) = parts(file)?;
        let mut secret = protect(&bytes(&sealed)?, false)?;
        if let Some(salt) = salt {
            secret = unseal(&secret, &ask()?.0, &bytes(&salt)?)?;
        }
        let private = PrivateKey::from_bytes(&secret);
        wipe(&mut secret);
        let private = private.ok_or_else(|| wrong("This is not a key file"))?;
        if private.public() != label.public {
            return Err(wrong("The two halves of this key differ"));
        }
        Ok(Self { private })
    }

    /// A copy without the part that only this Windows user can open, for a safe place away
    /// from this computer.
    pub fn back_up(&self, file: &Path, phrase: &Passphrase) -> io::Result<()> {
        let salt = salt()?;
        let sealed = seal(self.private.bytes(), phrase.for_new()?, &salt)?;
        let public = hex(&self.private.public());
        save_new(
            file,
            &format!("{BACKUP}\n{public}\n{}\n{}\n", hex(&salt), hex(&sealed)),
        )
    }

    pub fn restore(backup: &Path, phrase: &Passphrase, file: &Path) -> io::Result<PublicKey> {
        let text = fs::read_to_string(backup)?;
        let [public, salt, sealed] =
            fields::<3>(&text, BACKUP).ok_or_else(|| wrong("This is not a backup"))?;
        let mut secret = unseal(&bytes(&sealed)?, &phrase.0, &bytes(&salt)?)?;
        let private = PrivateKey::from_bytes(&secret);
        wipe(&mut secret);
        let private = private
            .filter(|p| hex(&p.public()) == public)
            .ok_or_else(|| wrong("The passphrase is wrong or the backup is damaged"))?;
        let key = Self { private };
        key.store(file, Some(phrase))?;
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

    fn phrase(text: &str) -> Passphrase {
        Passphrase::new(text.into())
    }

    const PASS: &str = "correct horse battery";

    #[test]
    fn a_key_needs_its_passphrase_and_survives_a_backup() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str| folder.path().join(name);
        let pass = phrase(PASS);
        assert!(Key::create(&file("key"), Some(&phrase("short"))).is_err());
        let public = Key::create(&file("key"), Some(&pass)).unwrap();
        assert!(
            Key::create(&file("key"), Some(&pass)).is_err(),
            "replaced a key"
        );
        let label = look(&file("key")).unwrap();
        assert!(!label.test && label.public == public);
        let key = Key::open(&file("key"), &mut || Ok(phrase(PASS))).unwrap();
        assert!(key.private.public() == public);
        let wrong = Key::open(&file("key"), &mut || Ok(phrase("wrong horse battery")));
        assert!(wrong.is_err());
        // What any program of this Windows user can do without a person.
        let (_, _, sealed) = parts(&file("key")).unwrap();
        let inner = protect(&bytes(&sealed).unwrap(), false).unwrap();
        let secret = &key.private.bytes()[64..];
        assert!(!inner.windows(32).any(|w| w == secret));

        assert!(key.back_up(&file("short"), &phrase("short")).is_err());
        key.back_up(&file("backup"), &pass).unwrap();
        for name in ["key", "backup"] {
            let text = fs::read_to_string(file(name)).unwrap();
            assert!(text.contains(&hex(&public)) && !text.contains(&hex(secret)));
        }
        let wrong = phrase("wrong horse battery");
        assert!(Key::restore(&file("backup"), &wrong, &file("no")).is_err());
        assert!(!file("no").exists());
        assert!(Key::restore(&file("backup"), &pass, &file("again")).unwrap() == public);
        let again = Key::open(&file("again"), &mut || Ok(phrase(PASS))).unwrap();
        assert!(again.private.bytes() == key.private.bytes());
    }

    #[test]
    fn a_test_key_stays_one_and_asks_nobody() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("key");
        Key::create(&file, None).unwrap();
        let mut nobody = || panic!("asked for a passphrase");
        Key::open(&file, &mut nobody).unwrap();
        assert!(look(&file).unwrap().test);
        let text = fs::read_to_string(&file).unwrap();
        // It cannot pass for a real one by another first line.
        fs::write(&file, text.replace(TEST, REAL)).unwrap();
        assert!(look(&file).is_err());
        fs::write(&file, text.replace('a', "b")).unwrap();
        assert!(Key::open(&file, &mut nobody).is_err());
    }
}
