//! CEF's sandboxed Windows executable loads this Rust DLL in every process.
#![cfg(windows)]

mod application;
mod bootstrap;
mod client;
mod clock;
mod context;
mod downloads;
mod events;
mod files;
mod folders;
mod icons;
mod launch;
mod monitor;
mod page;
mod probe;
mod renderer;
mod tools;
mod web;

use cef::*;
use std::ffi::c_void;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

/// Says why the profile cannot be used. Nothing was changed.
fn refuse(error: &std::io::Error) -> i32 {
    use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};
    let message = match error.kind() {
        std::io::ErrorKind::WouldBlock => {
            w!("This profile is already open. Switch to its window or choose another profile.")
        }
        std::io::ErrorKind::InvalidData | std::io::ErrorKind::Unsupported => {
            w!("Ferrum could not read this profile. The original data was left intact.")
        }
        _ => w!("Could not open the Ferrum profile. Check permissions and available space."),
    };
    // SAFETY: Browser process only. No user-controlled text reaches this dialog.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message,
            w!("Ferrum"),
            MB_OK | MB_ICONERROR,
        );
    }
    4
}

/// # Safety
/// Called only by the matching CEF bootstrap with its process-lifetime pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn RunWinMain(
    instance: *mut c_void,
    _command_line: *mut u16,
    _show: i32,
    sandbox: *mut u8,
    version: *const c_void,
) -> i32 {
    let start = std::time::Instant::now();
    // SAFETY: CEF passes the version structure described by cef_version_info.h.
    if sandbox.is_null() || !unsafe { bootstrap::matches_runtime(version) } {
        return 2;
    }

    // SAFETY: No application-owned window exists yet. The bootstrap may already
    // have established DPI awareness, in which case Windows rejects a second set.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let args = MainArgs {
        instance: sys::HINSTANCE(instance.cast()),
    };
    let code = execute_process(Some(&args), Some(&mut renderer::Child::new()), sandbox);
    if code >= 0 {
        return code;
    }
    let mut launch = match launch::Launch::from_process() {
        Ok(launch) => launch,
        Err(error) => {
            if error.kind() == std::io::ErrorKind::InvalidInput {
                return 9;
            }
            return refuse(&error);
        }
    };
    let settings = Settings {
        command_line_args_disabled: 1,
        root_cache_path: CefString::from(launch.root.to_string_lossy().as_ref()),
        cache_path: CefString::from(launch.cache.to_string_lossy().as_ref()),
        log_file: CefString::from("NUL"),
        log_severity: LogSeverity::DISABLE,
        ..Default::default()
    };
    launch.tabs.set_clock(clock::local);
    if let Some(profile) = &mut launch.profile {
        match profile.history() {
            Ok(history) => launch.tabs.set_history(history),
            Err(error) => return refuse(&error),
        }
    }
    let mut app = bootstrap::Policies::new(launch.tabs.snapshot().settings.hardware_acceleration);
    // The window appears first, because Chromium needs longer than everything else.
    let window = if launch.probe {
        None
    } else {
        match application::open(start, launch.tabs, launch.profile) {
            Ok(window) => Some(window),
            Err(_) => return 6,
        }
    };
    if initialize(Some(&args), Some(&settings), Some(&mut app), sandbox) == 0 {
        window.map(application::abandon);
        return 3;
    }
    let outcome = match window {
        None => probe::run(),
        Some(window) => {
            application::run(window, launch.address);
            0
        }
    };
    shutdown();
    if let Some(root) = launch.ephemeral
        && root.close().is_err()
    {
        return 8;
    }
    outcome
}
