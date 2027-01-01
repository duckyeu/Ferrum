//! Preferences of Chromium itself. Ferrum uses them wherever they exist, because the
//! engine then does the work without a detour for every request.
use cef::*;

fn set(manager: &impl ImplPreferenceManager, name: &str, fill: impl FnOnce(&Value)) -> bool {
    let name = CefString::from(name);
    if manager.can_set_preference(Some(&name)) == 0 {
        return false;
    }
    let Some(mut value) = value_create() else {
        return false;
    };
    fill(&value);
    // Chromium refuses calls without a place for its error text, which a default string is not.
    let mut error = CefString::from(" ");
    manager.set_preference(Some(&name), Some(&mut value), Some(&mut error)) != 0
}

/// Run once Chromium is ready and before it opens any page.
pub fn start() -> bool {
    let Some(profile) = request_context_get_global_context() else {
        return false;
    };
    // Ferrum keeps the only history. A second one inside Chromium would survive when the
    // user removes pages. As a consequence, visited links have no colour of their own.
    set(&profile, "history.saving_disabled", |v| {
        v.set_bool(1);
    })
}
