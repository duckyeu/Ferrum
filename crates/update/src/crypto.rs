//! SHA-256 and ECDSA P-256 of Windows. No cryptography of our own.
use std::io::{self, Read};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Security::Cryptography::*;

/// A public key: X, then Y.
pub type PublicKey = [u8; 64];
pub type Digest = [u8; 32];
/// R, then S.
pub const SIGNATURE: usize = 64;
/// One for each key while the key is being changed.
pub const MAX_SIGNATURES: usize = 2;

const KEYS: &str = include_str!("../release-keys.txt");

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Lower case only, so that each value has one spelling.
pub fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.as_bytes();
    if digits.len() != N * 2 {
        return None;
    }
    let value = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut bytes = [0; N];
    for (byte, pair) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
        *byte = value(pair[0])? << 4 | value(pair[1])?;
    }
    Some(bytes)
}

/// Reads a list of keys. A line that is neither a key nor a comment makes all of it invalid.
pub fn parse_keys(text: &str) -> Option<Vec<PublicKey>> {
    let lines = text.lines().map(str::trim);
    let keys: Option<Vec<_>> = lines
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(unhex)
        .collect();
    keys.filter(|k| k.len() <= MAX_SIGNATURES)
}

/// The keys this build trusts.
pub fn keys() -> Vec<PublicKey> {
    // A key that exists only for a test. Builds for users do not contain this.
    #[cfg(debug_assertions)]
    if let Ok(key) = std::env::var("FERRUM_TEST_UPDATE_KEY") {
        return parse_keys(&key).unwrap_or_default();
    }
    parse_keys(KEYS).unwrap_or_default()
}

pub struct Sha256(BCRYPT_HASH_HANDLE);

// SAFETY: Windows lets any thread use a hash object, one at a time. `&mut self` ensures that.
unsafe impl Send for Sha256 {}

impl Sha256 {
    pub fn new() -> io::Result<Self> {
        let mut hash = null_mut();
        // SAFETY: The output is a live local. Windows allocates the object itself.
        let status = unsafe {
            BCryptCreateHash(
                BCRYPT_SHA256_ALG_HANDLE,
                &mut hash,
                null_mut(),
                0,
                null(),
                0,
                0,
            )
        };
        if status != 0 {
            return Err(io::Error::other("SHA-256 is unavailable"));
        }
        Ok(Self(hash))
    }

    pub fn add(&mut self, bytes: &[u8]) -> io::Result<()> {
        for part in bytes.chunks(1 << 30) {
            // SAFETY: The slice is alive and its length fits.
            let status = unsafe { BCryptHashData(self.0, part.as_ptr(), part.len() as u32, 0) };
            if status != 0 {
                return Err(io::Error::other("SHA-256 failed"));
            }
        }
        Ok(())
    }

    pub fn finish(self) -> io::Result<Digest> {
        let mut digest = [0; 32];
        // SAFETY: The output has the size of a SHA-256 value.
        let status = unsafe { BCryptFinishHash(self.0, digest.as_mut_ptr(), 32, 0) };
        if status != 0 {
            return Err(io::Error::other("SHA-256 failed"));
        }
        Ok(digest)
    }
}

impl Drop for Sha256 {
    fn drop(&mut self) {
        // SAFETY: Created by `new` and destroyed once.
        unsafe { BCryptDestroyHash(self.0) };
    }
}

pub fn sha256(bytes: &[u8]) -> io::Result<Digest> {
    let mut hash = Sha256::new()?;
    hash.add(bytes)?;
    hash.finish()
}

/// Hash and length of everything that can be read.
pub fn sha256_of(mut from: impl Read) -> io::Result<(Digest, u64)> {
    let mut hash = Sha256::new()?;
    let mut buffer = vec![0; 1 << 20];
    let mut length = 0;
    loop {
        match from.read(&mut buffer)? {
            0 => return Ok((hash.finish()?, length)),
            n => {
                hash.add(&buffer[..n])?;
                length += n as u64;
            }
        }
    }
}

struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: Only made from a successful import and destroyed once.
        unsafe { BCryptDestroyKey(self.0) };
    }
}

/// The header that Windows puts before the numbers of a key.
fn blob(magic: u32, numbers: &[u8]) -> Vec<u8> {
    let mut blob = Vec::with_capacity(8 + numbers.len());
    blob.extend_from_slice(&magic.to_le_bytes());
    blob.extend_from_slice(&32u32.to_le_bytes());
    blob.extend_from_slice(numbers);
    blob
}

/// Whether the holder of this key signed exactly these bytes.
pub fn is_signed_by(key: &PublicKey, bytes: &[u8], signature: &[u8; SIGNATURE]) -> bool {
    let Ok(digest) = sha256(bytes) else {
        return false;
    };
    let blob = blob(BCRYPT_ECDSA_PUBLIC_P256_MAGIC, key);
    let mut handle = null_mut();
    // SAFETY: All buffers are alive and passed with their lengths. Windows checks that the
    // point is on the curve. The handle has an owner right after a successful import.
    unsafe {
        let status = BCryptImportKeyPair(
            BCRYPT_ECDSA_P256_ALG_HANDLE,
            null_mut(),
            BCRYPT_ECCPUBLIC_BLOB,
            &mut handle,
            blob.as_ptr(),
            blob.len() as u32,
            0,
        );
        if status != 0 {
            return false;
        }
        let key = Key(handle);
        BCryptVerifySignature(
            key.0,
            null(),
            digest.as_ptr(),
            32,
            signature.as_ptr(),
            SIGNATURE as u32,
            0,
        ) == 0
    }
}

/// Whether one of the signatures belongs to one of the keys.
pub fn is_signed(keys: &[PublicKey], bytes: &[u8], signatures: &[u8]) -> bool {
    let (list, rest) = signatures.as_chunks::<SIGNATURE>();
    rest.is_empty()
        && (1..=MAX_SIGNATURES).contains(&list.len())
        && list
            .iter()
            .any(|s| keys.iter().any(|k| is_signed_by(k, bytes, s)))
}

/// Making keys and signatures. Only the release tool and tests do that.
pub mod signing {
    use super::*;

    /// X, Y and the secret number. Never printed, and wiped when it is dropped.
    pub struct PrivateKey([u8; 96]);

    impl Drop for PrivateKey {
        fn drop(&mut self) {
            wipe(&mut self.0);
        }
    }

    pub fn wipe(bytes: &mut [u8]) {
        for byte in bytes {
            // SAFETY: A live byte. Volatile, so the compiler cannot leave it out.
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
    }

    impl PrivateKey {
        pub fn generate() -> io::Result<Self> {
            let mut handle = null_mut();
            let mut blob = [0u8; 8 + 96];
            let mut used = 0;
            // SAFETY: All outputs are live locals, passed with their lengths. The handle has
            // an owner right after it was made.
            let status = unsafe {
                let status =
                    BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut handle, 256, 0);
                if status != 0 {
                    return Err(io::Error::other("Windows could not make a key"));
                }
                let key = Key(handle);
                match BCryptFinalizeKeyPair(key.0, 0) {
                    0 => BCryptExportKey(
                        key.0,
                        null_mut(),
                        BCRYPT_ECCPRIVATE_BLOB,
                        blob.as_mut_ptr(),
                        blob.len() as u32,
                        &mut used,
                        0,
                    ),
                    failed => failed,
                }
            };
            let key = Self::from_bytes(&blob[8..]);
            wipe(&mut blob);
            match key {
                Some(key) if status == 0 && used as usize == blob.len() => Ok(key),
                _ => Err(io::Error::other("Windows could not make a key")),
            }
        }

        pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
            bytes.try_into().ok().map(Self)
        }

        pub fn bytes(&self) -> &[u8; 96] {
            &self.0
        }

        pub fn public(&self) -> PublicKey {
            let mut key = [0; 64];
            key.copy_from_slice(&self.0[..64]);
            key
        }

        pub fn sign(&self, bytes: &[u8]) -> io::Result<[u8; SIGNATURE]> {
            let digest = sha256(bytes)?;
            let mut blob = blob(BCRYPT_ECDSA_PRIVATE_P256_MAGIC, &self.0);
            let mut handle = null_mut();
            let mut signature = [0; SIGNATURE];
            let mut used = 0;
            // SAFETY: As for checking a signature. The output has its exact size.
            let status = unsafe {
                let status = BCryptImportKeyPair(
                    BCRYPT_ECDSA_P256_ALG_HANDLE,
                    null_mut(),
                    BCRYPT_ECCPRIVATE_BLOB,
                    &mut handle,
                    blob.as_ptr(),
                    blob.len() as u32,
                    0,
                );
                wipe(&mut blob);
                if status != 0 {
                    return Err(io::Error::other("This is not a usable key"));
                }
                let key = Key(handle);
                BCryptSignHash(
                    key.0,
                    null(),
                    digest.as_ptr(),
                    32,
                    signature.as_mut_ptr(),
                    SIGNATURE as u32,
                    &mut used,
                    0,
                )
            };
            // A signature that does not fit to its public half is worthless.
            if status != 0 || !is_signed_by(&self.public(), bytes, &signature) {
                return Err(io::Error::other("Windows could not sign"));
            }
            Ok(signature)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::signing::PrivateKey;
    use super::*;

    #[test]
    fn hashes_and_signatures_match_published_values() {
        assert_eq!(
            hex(&sha256(b"abc").unwrap()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_of(&b"abc"[..]).unwrap(),
            (sha256(b"abc").unwrap(), 3)
        );
        // RFC 6979, appendix A.2.5: P-256, SHA-256, message "sample".
        let key = unhex::<64>(
            "60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6\
             7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299",
        )
        .unwrap();
        let signature = unhex::<64>(
            "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716\
             f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8",
        )
        .unwrap();
        assert!(is_signed_by(&key, b"sample", &signature));
        assert!(!is_signed_by(&key, b"Sample", &signature));
    }

    #[test]
    fn only_whole_signatures_of_known_keys_count() {
        let (one, two) = (
            PrivateKey::generate().unwrap(),
            PrivateKey::generate().unwrap(),
        );
        let text = b"exactly these bytes";
        let (first, second) = (one.sign(text).unwrap(), two.sign(text).unwrap());
        assert!(is_signed(&[one.public()], text, &first));
        assert!(!is_signed(&[two.public()], text, &first));
        assert!(!is_signed(&[], text, &first));
        // Changing the key: an old browser knows one key, a new one both.
        let both = [first, second].concat();
        assert!(is_signed(&[one.public()], text, &both));
        assert!(is_signed(&[two.public()], text, &both));
        for broken in [
            &b""[..],
            &first[..63],
            &[&first[..], b"x"].concat(),
            &[both.clone(), first.to_vec()].concat(),
            &[0; 64],
            &[0xff; 64],
        ] {
            assert!(!is_signed(&[one.public()], text, broken));
        }
        for at in [0, 31, 32, 63] {
            let mut changed = first;
            changed[at] ^= 1;
            assert!(!is_signed(&[one.public()], text, &changed));
        }
        // Not a point of the curve.
        assert!(!is_signed(&[[7; 64]], text, &first));
    }

    #[test]
    fn the_compiled_list_of_keys_is_readable() {
        assert!(parse_keys(KEYS).is_some());
        let key = "ab".repeat(64);
        assert_eq!(parse_keys(&format!("# x\n\n{key}\n")).unwrap().len(), 1);
        for bad in [
            "AB".repeat(64),
            "ab".repeat(63),
            "zz".repeat(64),
            format!("{key}\n{key}\n{key}"),
        ] {
            assert!(parse_keys(&bad).is_none());
        }
    }
}
