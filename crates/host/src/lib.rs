//! CEF's sandboxed Windows executable loads this Rust DLL in every process.
#![cfg(windows)]

mod application;
mod asks;
mod bootstrap;
mod client;
mod clock;
mod context;
mod downloads;
mod erase;
mod events;
mod files;
mod folders;
mod icons;
mod imports;
mod launch;
mod monitor;
mod page;
mod permissions;
mod prefs;
mod probe;
mod renderer;
mod shield;
mod sound;
mod tools;
mod updates;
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

/// The profile cannot be used. A new version that cannot read it leaves it to the one before,
/// which may still be able to. If not, that one says so.
fn give_up(installed: Option<&ferrum_update::install::Installed>, error: &std::io::Error) -> i32 {
    use std::io::ErrorKind::{InvalidData, InvalidInput, Unsupported};
    if let Some(installed) = installed {
        if matches!(error.kind(), InvalidData | Unsupported) && installed.can_step_aside() {
            return ferrum_update::process::UNREADABLE;
        }
        // Not the fault of a new version.
        installed.excuse();
    }
    if error.kind() == InvalidInput {
        return 9;
    }
    refuse(error)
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
    // Nothing for a browser that runs from a folder without an installation.
    let installed = std::env::current_exe()
        .ok()
        .and_then(|exe| ferrum_update::install::Installed::from_program(&exe));
    // A version that does not start, for the tests. Builds for users do not contain this.
    #[cfg(debug_assertions)]
    if let Some(installed) = &installed
        && std::env::var("FERRUM_TEST_BROKEN").is_ok_and(|v| v == installed.entry.version)
    {
        return 5;
    }
    let mut launch = match launch::Launch::from_process() {
        Ok(launch) => launch,
        Err(error) => return give_up(installed.as_ref(), &error),
    };
    let clear = launch.tabs.snapshot().settings.clear_on_exit;
    let root = launch.root.clone();
    let name = launch.tabs.snapshot().profile.clone();
    if launch.profile.is_some() {
        // The last session may have ended before it could do this.
        if erase::finish(&root, clear).is_err() {
            launch
                .tabs
                .set_status("Ferrum could not clear all browsing data of the last session.");
        }
    }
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
            Ok(_) if clear.history => {
                launch.tabs.dispatch(ferrum_contract::Command::ClearHistory);
            }
            Ok(history) => launch.tabs.set_history(history),
            Err(error) => {
                // The version before needs the lock of the profile.
                drop(launch);
                return give_up(installed.as_ref(), &error);
            }
        }
    }
    let mut app = {
        let settings = launch.tabs.snapshot().settings;
        bootstrap::Policies::new(settings.hardware_acceleration, settings.privacy_signal)
    };
    let kept = launch.profile.is_some();
    let mut clear = clear;
    // The window appears first, because Chromium needs longer than everything else.
    let window = if launch.probe {
        None
    } else {
        match application::open(
            start,
            launch.tabs,
            launch.profile,
            root.clone(),
            installed.clone(),
        ) {
            Ok(window) => Some(window),
            Err(_) => return 6,
        }
    };
    let failed = if initialize(Some(&args), Some(&settings), Some(&mut app), sandbox) == 0 {
        3
    } else if !prefs::start() {
        shutdown();
        7
    } else {
        permissions::start(&root);
        0
    };
    if failed != 0 {
        if let Some(window) = window {
            application::abandon(window);
        }
        return failed;
    }
    let mut restart = false;
    let outcome = match window {
        None => probe::run(),
        Some(window) => {
            let end = application::run(window, launch.address);
            clear = end.clear;
            restart = end.restart;
            0
        }
    };
    if let Some(installed) = installed.as_ref().filter(|_| outcome == 0) {
        // Somebody may close the window before the browser said that it works.
        let _ = installed.proved();
    }
    // Drop the UI-thread DevTools registration before CEF tears down, even
    // when the user closed the window during a pending data-clear operation.
    erase::release();
    shutdown();
    if kept {
        // What fails now is tried again at the next start.
        let _ = erase::finish(&root, clear);
    }
    if let Some(root) = launch.ephemeral
        && root.close().is_err()
    {
        return 8;
    }
    if restart && let Some(installed) = &installed {
        updates::restart(installed, &name);
    }
    outcome
}
