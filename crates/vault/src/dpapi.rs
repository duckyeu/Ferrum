//! Windows current-user DPAPI. No machine scope, interactive DPAPI prompts,
//! plaintext scratch files or custom cryptography.
use crate::{Error, Result};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, CRYPT_INTEGER_BLOB,
    CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use zeroize::Zeroize;

pub fn random(bytes: &mut [u8]) -> Result<()> {
    let len = bytes.len().try_into().map_err(|_| Error::Limit)?;
    // SAFETY: The output slice is writable for exactly len bytes. The system
    // RNG flag requires the algorithm handle to be null.
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    (status == 0).then_some(()).ok_or(Error::Protection)
}

fn input(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().map_err(|_| Error::Limit)?,
        // Both DPAPI calls treat the input and optional entropy as read-only.
        pbData: bytes.as_ptr().cast_mut(),
    })
}

/// Owns the system allocation and wipes it even on a failed parse or early return.
struct Output(CRYPT_INTEGER_BLOB);

impl Output {
    fn bytes(&self) -> &[u8] {
        // SAFETY: transform validates a successful DPAPI allocation before
        // constructing this object. The view cannot outlive its owner.
        unsafe { std::slice::from_raw_parts(self.0.pbData, self.0.cbData as usize) }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // SAFETY: DPAPI returned this buffer for the caller to free exactly
        // once via LocalFree. No borrowed view can outlive the Output.
        unsafe {
            std::slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
            LocalFree(self.0.pbData.cast());
        }
    }
}

fn transform(data: &[u8], context: &[u8], seal: bool) -> Result<Output> {
    let data = input(data)?;
    let entropy = input(context)?;
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: Both input slices live through the synchronous call. The OS
    // initializes out on success. No optional description is requested.
    let ok = unsafe {
        if seal {
            CryptProtectData(
                &data,
                null(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &data,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return Err(Error::Protection);
    }
    Ok(Output(out))
}

pub fn seal(data: &[u8], context: &[u8]) -> Result<Vec<u8>> {
    Ok(transform(data, context, true)?.bytes().to_vec())
}

/// A plaintext view never escapes the callback by reference.
pub fn unseal<T>(
    data: &[u8],
    context: &[u8],
    use_bytes: impl FnOnce(&[u8]) -> Result<T>,
) -> Result<T> {
    let out = transform(data, context, false)?;
    use_bytes(out.bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_user_round_trip_is_bound_to_context_and_rejects_damage() {
        let marker = b"synthetic test payload";
        let mut protected = seal(marker, b"one").unwrap();
        assert!(!protected.windows(marker.len()).any(|w| w == marker));
        unseal(&protected, b"one", |data| {
            assert!(data == marker);
            Ok(())
        })
        .unwrap();
        assert!(unseal(&protected, b"two", |_| Ok(())).is_err());
        protected[0] ^= 0x80;
        assert!(unseal(&protected, b"one", |_| Ok(())).is_err());
    }
}
