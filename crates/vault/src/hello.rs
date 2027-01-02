//! One Windows user-consent verification for one operation. Use from a
//! dedicated MTA worker. A missing verifier never becomes consent.
use crate::{Error, Result};
use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::{
    IUserConsentVerifierInterop, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
};
use windows::core::{HSTRING, factory};
use windows_future::IAsyncOperation;
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetWindowThreadProcessId, IsWindowVisible,
};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Balances exactly one successful RoInitialize on this thread.
        unsafe { RoUninitialize() };
    }
}

fn owner_thread(owner: isize) -> Result<u32> {
    let mut pid = 0;
    let hwnd = owner as _;
    // SAFETY: Win32 validates the opaque HWND and writes only the PID. A null
    // or stale handle returns zero. Require a live top-level host on a
    // separate thread so the browser continues pumping during verification.
    unsafe {
        let tid = GetWindowThreadProcessId(hwnd, &mut pid);
        if tid == 0
            || tid == GetCurrentThreadId()
            || pid != GetCurrentProcessId()
            || GetAncestor(hwnd, GA_ROOT) != hwnd
            || IsWindowVisible(hwnd) == 0
        {
            return Err(Error::Denied);
        }
        Ok(tid)
    }
}

/// Browser tests answer for the person in front of the computer. Release builds do not
/// contain this. A value that is not known refuses, and never asks Windows.
#[cfg(debug_assertions)]
fn rehearsed() -> Option<Result<()>> {
    let answer = std::env::var_os("FERRUM_TEST_VERIFIER")?;
    Some(match answer.to_str() {
        Some("allow") => Ok(()),
        Some("cancel") => Err(Error::Denied),
        _ => Err(Error::Unavailable),
    })
}

pub fn verify(owner: isize, reason: &'static str) -> Result<()> {
    let thread = owner_thread(owner)?;
    #[cfg(debug_assertions)]
    if let Some(answer) = rehearsed() {
        return answer;
    }
    // SAFETY: Verification runs synchronously on the caller's worker. The
    // guard is dropped after all COM objects, on that same worker thread.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| Error::Unavailable)?;
    let _apartment = Apartment;
    let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()
        .map_err(|_| Error::Unavailable)?;
    let availability = UserConsentVerifier::CheckAvailabilityAsync()
        .and_then(|op| op.join())
        .map_err(|_| Error::Unavailable)?;
    if availability != UserConsentVerifierAvailability::Available {
        return Err(Error::Unavailable);
    }
    if owner_thread(owner)? != thread {
        return Err(Error::Denied);
    }
    // SAFETY: The handle is an owned visible top-level window. The caller
    // must keep its dialog alive until completion. WinRT supplies the operation.
    let operation: IAsyncOperation<UserConsentVerificationResult> = unsafe {
        interop.RequestVerificationForWindowAsync(HWND(owner as _), &HSTRING::from(reason))
    }
    .map_err(|_| Error::Unavailable)?;
    if operation.join().map_err(|_| Error::Denied)? != UserConsentVerificationResult::Verified
        || owner_thread(owner)? != thread
    {
        return Err(Error::Denied);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_missing_window_is_not_consent_and_does_not_prompt() {
        assert_eq!(super::verify(0, "Test"), Err(crate::Error::Denied));
    }
}
