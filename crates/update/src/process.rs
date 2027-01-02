//! What the launcher and the browser need to know about each other.
use crate::wide;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::process::Child;
use std::ptr::null;
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::*;

struct Handle(HANDLE);

impl Handle {
    fn new(handle: HANDLE) -> Option<Self> {
        (!handle.is_null()).then_some(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: The handle is ours and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

fn born(process: HANDLE) -> u64 {
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: The outputs are live locals. A failure leaves zeros.
    unsafe { GetProcessTimes(process, created, exited, kernel, user) };
    u64::from(times[0].dwHighDateTime) << 32 | u64::from(times[0].dwLowDateTime)
}

/// Number and time of birth, because Windows uses numbers again.
pub fn identity(child: &Child) -> (u32, u64) {
    (child.id(), born(child.as_raw_handle()))
}

/// The same of this process.
pub fn own() -> (u32, u64) {
    // SAFETY: The pseudo handle of this process is always open.
    (std::process::id(), born(unsafe { GetCurrentProcess() }))
}

pub fn is_alive((id, since): (u32, u64)) -> bool {
    // SAFETY: The handle gets an owner. Waiting for no time only asks.
    unsafe {
        let Some(process) = Handle::new(OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            id,
        )) else {
            return false;
        };
        born(process.0) == since && WaitForSingleObject(process.0, 0) == WAIT_TIMEOUT
    }
}

fn event_name(process: u32) -> Vec<u16> {
    wide(format!("Local\\Ferrum.Started.{process}"))
}

/// How a new version ends if it cannot read a profile that the version before may read.
pub const UNREADABLE: i32 = 10;

/// Lets the launcher wait for a browser until that says how its start went.
pub struct Started(Handle);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The browser wrote down how its start went.
    Told,
    /// It ended without a word.
    Gone,
    /// It ended with `UNREADABLE`.
    Unreadable,
    /// It neither spoke nor ended.
    Silent,
}

impl Started {
    /// Made before the process runs, so nothing can be missed.
    pub fn expect(process: u32) -> io::Result<Self> {
        let name = event_name(process);
        // SAFETY: The name is alive during the call and the handle gets an owner.
        let event = Handle::new(unsafe { CreateEventW(null(), 1, 0, name.as_ptr()) });
        event.map(Self).ok_or_else(io::Error::last_os_error)
    }

    pub fn wait(&self, child: &Child, limit: Duration) -> End {
        let both = [self.0.0, child.as_raw_handle()];
        let limit = u32::try_from(limit.as_millis()).unwrap_or(INFINITE - 1);
        // SAFETY: Both handles are open during the call.
        match unsafe { WaitForMultipleObjects(2, both.as_ptr(), 0, limit) } {
            WAIT_OBJECT_0 => End::Told,
            n if n == WAIT_OBJECT_0 + 1 => {
                let mut code = 0;
                // SAFETY: The handle is open and the output is a live local.
                unsafe { GetExitCodeProcess(child.as_raw_handle(), &mut code) };
                if code == UNREADABLE as u32 {
                    End::Unreadable
                } else {
                    End::Gone
                }
            }
            _ => End::Silent,
        }
    }
}

/// Wakes the launcher of this process, if one waits.
pub fn tell_started() {
    let name = event_name(std::process::id());
    // SAFETY: The name is alive during the call and the handle gets an owner.
    unsafe {
        if let Some(event) = Handle::new(OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr())) {
            SetEvent(event.0);
        }
    }
}

/// While it lives, this thread leaves the processor and the disk to everything else.
pub struct Quiet(());

impl Quiet {
    pub fn begin() -> Option<Self> {
        // SAFETY: Changes only the calling thread.
        let set = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
        (set != 0).then_some(Self(()))
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        // SAFETY: Ends what `begin` started on this thread.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END) };
    }
}

/// Random numbers for waiting times. Not for secrets.
pub fn chance(below: u64) -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let hash = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    hash % below.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    #[test]
    fn the_launcher_hears_how_a_process_ended() {
        for (code, end) in [(0, End::Gone), (5, End::Gone), (10, End::Unreadable)] {
            let mut child = Command::new("cmd")
                .args(["/d", "/c", "exit", &code.to_string()])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .unwrap();
            let event = Started::expect(child.id()).unwrap();
            assert_eq!(event.wait(&child, Duration::from_secs(30)), end);
            child.wait().unwrap();
        }
        assert!(is_alive(own()));
    }
}
