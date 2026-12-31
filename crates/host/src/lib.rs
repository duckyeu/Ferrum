//! Windows browser DLL. CEF's sandbox bootstrap is the executable.
#![cfg(windows)]

use cef::*;
use std::ffi::c_void;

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
    if sandbox.is_null() || version.is_null() {
        return 2;
    }
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = MainArgs {
        instance: sys::HINSTANCE(instance.cast()),
    };
    let code = execute_process(Some(&args), None, sandbox);
    if code >= 0 {
        return code;
    }
    let root = std::env::temp_dir().join(format!("ferrum-probe-{}", std::process::id()));
    let settings = Settings {
        command_line_args_disabled: 1,
        root_cache_path: CefString::from(root.to_string_lossy().as_ref()),
        log_severity: LogSeverity::DISABLE,
        ..Default::default()
    };
    if initialize(Some(&args), Some(&settings), None, sandbox) == 0 {
        return 3;
    }
    shutdown();
    0
}
