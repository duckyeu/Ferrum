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

/// Pages of these sites may use cookies of other sites. Chromium's call for content
/// settings cannot express "any cookie below this page", its preference can.
pub fn cookie_exceptions(sites: &std::collections::HashSet<String>) {
    let (Some(profile), Some(mut list)) = (
        request_context_get_global_context(),
        dictionary_value_create(),
    ) else {
        return;
    };
    for site in sites {
        let site = if site.contains(':') {
            format!("[{site}]")
        } else {
            site.clone()
        };
        for start in ["", "www."] {
            let Some(mut entry) = dictionary_value_create() else {
                return;
            };
            entry.set_int(Some(&CefString::from("setting")), 1);
            let pattern = CefString::from(format!("*,{start}{site}").as_str());
            list.set_dictionary(Some(&pattern), Some(&mut entry));
        }
    }
    set(
        &profile,
        "profile.content_settings.exceptions.cookies",
        |v| {
            v.set_dictionary(Some(&mut list));
        },
    );
}

/// Empties lists of decisions for single sites.
pub fn forget_exceptions(lists: impl Iterator<Item = &'static str>) {
    let Some(profile) = request_context_get_global_context() else {
        return;
    };
    for list in lists {
        let Some(mut empty) = dictionary_value_create() else {
            return;
        };
        let name = format!("profile.content_settings.exceptions.{list}");
        set(&profile, &name, |v| {
            v.set_dictionary(Some(&mut empty));
        });
    }
}

/// What Chromium was told last.
#[derive(Default)]
pub struct Prefs {
    cookies: Option<bool>,
    dns: Option<(&'static str, String)>,
}

impl Prefs {
    pub fn apply(&mut self, settings: &ferrum_contract::Settings, template: &str) {
        if self.cookies != Some(settings.block_third_party_cookies) {
            self.cookies = Some(settings.block_third_party_cookies);
            if let Some(profile) = request_context_get_global_context() {
                let mode = i32::from(settings.block_third_party_cookies);
                set(&profile, "profile.cookie_controls_mode", |v| {
                    v.set_int(mode);
                });
            }
        }
        let dns = ferrum_core::privacy::dns(settings, template);
        if self.dns.as_ref() != Some(&dns) {
            if let Some(global) = preference_manager_get_global() {
                // The server comes first, or there would be a moment without any.
                set(&global, "dns_over_https.templates", |v| {
                    v.set_string(Some(&CefString::from(dns.1.as_str())));
                });
                set(&global, "dns_over_https.mode", |v| {
                    v.set_string(Some(&CefString::from(dns.0)));
                });
            }
            self.dns = Some(dns);
        }
    }
}
