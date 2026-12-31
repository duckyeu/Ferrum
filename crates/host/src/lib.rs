//! CEF's sandboxed Windows executable loads this Rust DLL in every process.
#![cfg(windows)]

mod bootstrap;
mod probe;

use cef::*;
use std::ffi::c_void;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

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
    let code = execute_process(Some(&args), None, sandbox);
    if code >= 0 {
        return code;
    }
    let Ok(root) = tempfile::Builder::new().prefix("ferrum-probe-").tempdir() else {
        return 4;
    };
    let settings = Settings {
        command_line_args_disabled: 1,
        root_cache_path: CefString::from(root.path().to_string_lossy().as_ref()),
        log_file: CefString::from("NUL"),
        log_severity: LogSeverity::DISABLE,
        ..Default::default()
    };
    let mut app = bootstrap::Policies::new(true);
    if initialize(Some(&args), Some(&settings), Some(&mut app), sandbox) == 0 {
        return 3;
    }
    let outcome = probe::run();
    shutdown();
    if root.close().is_err() {
        return 8;
    }
    outcome
}
