//! Wakes the interface once per composed frame while something moves. The thread sleeps
//! on a condition variable the rest of the time.
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{s, w};

#[derive(Default)]
struct State {
    wanted: bool,
    stopped: bool,
}

type Shared = Arc<(Mutex<State>, Condvar)>;

pub(crate) struct Clock {
    shared: Option<Shared>,
    hwnd: HWND,
    message: u32,
}

impl Clock {
    pub fn new(hwnd: HWND, message: u32) -> Self {
        Self {
            shared: None,
            hwnd,
            message,
        }
    }

    /// Posts the message at the next frame.
    pub fn request(&mut self) {
        let shared = self.shared.get_or_insert_with(|| {
            let shared = Shared::default();
            let (hwnd, message) = (self.hwnd.0 as isize, self.message);
            let state = shared.clone();
            // Without a thread the interface still updates, it only stops easing.
            let _ = std::thread::Builder::new()
                .name("ferrum-frames".into())
                .stack_size(64 * 1024)
                .spawn(move || run(&state, HWND(hwnd as _), message));
            shared
        });
        shared
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .wanted = true;
        shared.1.notify_one();
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        if let Some(shared) = &self.shared {
            shared
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .stopped = true;
            shared.1.notify_one();
        }
    }
}

type WaitForClock = unsafe extern "system" fn(u32, *const isize, u32) -> u32;

fn run(shared: &(Mutex<State>, Condvar), hwnd: HWND, message: u32) {
    // SAFETY: The documented signature of an export that exists since Windows 11. It is
    // looked up at run time so the browser also starts on Windows 10.
    let wait: Option<WaitForClock> = unsafe {
        LoadLibraryExW(w!("dcomp.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            .ok()
            .and_then(|dll| GetProcAddress(dll, s!("DCompositionWaitForCompositorClock")))
            .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, WaitForClock>(f))
    };
    loop {
        {
            let mut state = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
            while !state.wanted && !state.stopped {
                state = shared.1.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
            if state.stopped {
                return;
            }
            state.wanted = false;
        }
        // SAFETY: No handles are passed, both calls only block this thread.
        let ticked = unsafe {
            match wait {
                Some(wait) => wait(0, std::ptr::null(), 100) == 0,
                None => DwmFlush().is_ok(),
            }
        };
        if !ticked {
            // Nothing is composed, for example while the session is locked.
            std::thread::sleep(Duration::from_millis(16));
        }
        // SAFETY: Posting to a destroyed window fails without effect.
        let _ = unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)) };
    }
}
