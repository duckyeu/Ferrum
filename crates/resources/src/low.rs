//! The low-memory signal of Windows. A thread of the system waits for it, so nothing
//! has to look at the memory again and again.
use std::ffi::c_void;
use std::io::{Error, Result};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Memory::{
    CreateMemoryResourceNotification, LowMemoryResourceNotification,
};
use windows_sys::Win32::System::Threading::{
    INFINITE, RegisterWaitForSingleObject, UnregisterWaitEx, WT_EXECUTEONLYONCE,
};

type Report = Box<dyn Fn() + Send + Sync>;

/// Reports once. Make a new one to hear about it again, which reports at once if
/// memory is still low.
pub struct LowMemory {
    wait: HANDLE,
    _signal: OwnedHandle,
    _report: Box<Report>,
}

unsafe extern "system" fn low(context: *mut c_void, _timed_out: bool) {
    // SAFETY: The context is the report below. It is freed after this wait has ended.
    unsafe { (*context.cast::<Report>())() }
}

impl LowMemory {
    pub fn watch(report: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        // SAFETY: The handle is new and gets one owner.
        let signal = unsafe {
            let raw = CreateMemoryResourceNotification(LowMemoryResourceNotification);
            if raw.is_null() {
                return Err(Error::last_os_error());
            }
            OwnedHandle::from_raw_handle(raw)
        };
        let report: Box<Report> = Box::new(Box::new(report));
        let mut wait = null_mut();
        // SAFETY: The signal and the report live as long as the wait, see `drop`.
        let registered = unsafe {
            RegisterWaitForSingleObject(
                &mut wait,
                signal.as_raw_handle(),
                Some(low),
                (&raw const *report).cast(),
                INFINITE,
                WT_EXECUTEONLYONCE,
            )
        };
        if registered == 0 {
            return Err(Error::last_os_error());
        }
        Ok(Self {
            wait,
            _signal: signal,
            _report: report,
        })
    }
}

impl Drop for LowMemory {
    fn drop(&mut self) {
        // SAFETY: Ends the wait once and returns after a report that is running.
        unsafe { UnregisterWaitEx(self.wait, INVALID_HANDLE_VALUE) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_watch_can_end_before_it_reports() {
        for _ in 0..3 {
            drop(super::LowMemory::watch(|| ()).unwrap());
        }
    }
}
