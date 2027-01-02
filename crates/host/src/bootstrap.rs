use cef::*;
use std::ffi::{CStr, c_void};

// Stable prefix of cef_version_info_t through CEF_API_ADDED(14600). The
// bootstrap owns the entire allocation. We never read installer fields.
#[repr(C)]
struct BootstrapVersion {
    size: usize,
    parts: [i32; 8],
    sandbox_compat: [u8; 17],
}

/// The pinned version, as in `matches_runtime`.
pub(crate) const CHROMIUM: &str = "158.0.8127.108";

pub(crate) unsafe fn matches_runtime(version: *const c_void) -> bool {
    if version.is_null() {
        return false;
    }
    // SAFETY: All supported versions start with a size_t.
    if unsafe { version.cast::<usize>().read() } < size_of::<BootstrapVersion>() {
        return false;
    }
    // SAFETY: The bootstrap supplies an aligned instance with the validated prefix.
    let launcher = unsafe { &*version.cast::<BootstrapVersion>() };
    let hash = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let compat = api_hash(sys::CEF_API_VERSION_LAST, 3);
    if hash.is_null() || compat.is_null() {
        return false;
    }
    // SAFETY: cef_api_hash returns process-lifetime NUL-terminated strings.
    let (api, sandbox) = unsafe { (CStr::from_ptr(hash), CStr::from_ptr(compat)) };
    launcher.parts == [158, 0, 7, 3749, 158, 0, 8127, 108]
        && launcher.sandbox_compat == *b"289b33a8be8a12a3\0"
        && api == c"30117326d4dc19db39e31a890ef52c85b8680e76"
        && sandbox.to_bytes_with_nul() == launcher.sandbox_compat
}

wrap_app! {
    pub(crate) struct Policies {
        hardware_acceleration: bool,
        privacy_signal: bool,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            if process_type.is_some_and(|kind| !kind.to_string().is_empty()) {
                return;
            }
            if let Some(cmd) = command_line {
                for flag in ["site-per-process", "disable-background-networking", "disable-sync", "disable-logging", "no-first-run",
                    // Otherwise Chromium shows its own sign-in, which has no place in this window.
                    "disable-chrome-login-prompt",
                    // Chromium's built-in extensions for Google services keep a process of
                    // their own. Nothing in Ferrum uses them.
                    "disable-component-extensions-with-background-pages"] {
                    cmd.append_switch(Some(&CefString::from(flag)));
                }
                // A made-up camera and microphone for the end-to-end tests, which must not use
                // real ones. Ferrum asks as always. Builds for users do not contain this.
                #[cfg(debug_assertions)]
                if std::env::var_os("FERRUM_TEST_CAMERA").is_some() {
                    cmd.append_switch(Some(&CefString::from("use-fake-device-for-media-stream")));
                }
                if self.privacy_signal {
                    // Chromium has no preference for this in the pinned version.
                    let name = CefString::from("enable-features");
                    let mut list = CefString::from(&cmd.switch_value(Some(&name))).to_string();
                    for feature in ["GlobalPrivacyControl", "GlobalPrivacyControlApi", "GlobalPrivacyControlForce"] {
                        if !list.is_empty() { list.push(','); }
                        list.push_str(feature);
                    }
                    cmd.append_switch_with_value(Some(&name), Some(&CefString::from(list.as_str())));
                }
                if !self.hardware_acceleration {
                    cmd.append_switch(Some(&CefString::from("disable-gpu")));
                }
            }
        }
    }
}
