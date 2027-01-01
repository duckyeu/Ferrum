//! Apply security-sensitive Chromium preferences before allowing page requests.
//! A rejected preference cannot be cached or presented as successfully active.
use cef::*;
use ferrum_contract::{SecureDns, Settings};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};

static READY: AtomicBool = AtomicBool::new(false);
static EXCEPTIONS_READY: AtomicBool = AtomicBool::new(false);

pub fn ready() -> bool {
    READY.load(Ordering::Acquire) && EXCEPTIONS_READY.load(Ordering::Acquire)
}

fn set(manager: &impl ImplPreferenceManager, name: &str, fill: impl FnOnce(&Value) -> i32) -> bool {
    let name = CefString::from(name);
    let Some(mut value) = value_create() else {
        return false;
    };
    if fill(&value) == 0 {
        return false;
    }
    let matches = |value: &mut Value| {
        manager
            .preference(Some(&name))
            .is_some_and(|active| active.is_equal(Some(value)) != 0)
    };
    if matches(&mut value) {
        return true;
    }
    // Chromium requires a nonempty error buffer. Its text may contain a
    // sensitive setting, so never send it to diagnostics.
    let mut error = CefString::from(" ");
    manager.can_set_preference(Some(&name)) != 0
        && manager.set_preference(Some(&name), Some(&mut value), Some(&mut error)) != 0
        && matches(&mut value)
}

pub fn start() -> bool {
    request_context_get_global_context()
        .is_some_and(|profile| set(&profile, "history.saving_disabled", |v| v.set_bool(1)))
}

/// Only normalized literal hosts may contribute to a Chromium content
/// settings pattern. No wildcards, ports, schemes, userinfo or delimiters.
fn patterns(site: &str) -> Vec<String> {
    if let Ok(ip) = site.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(ip) => vec![format!("*,{ip}")],
            IpAddr::V6(ip) => vec![format!("*,[{ip}]")],
        };
    }
    if site.len() > 253
        || site
            .strip_suffix('.')
            .unwrap_or(site)
            .split('.')
            .any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || !label.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')
                    })
            })
    {
        return Vec::new();
    }
    vec![format!("*,{site}"), format!("*,www.{site}")]
}

pub fn cookie_exceptions(sites: &std::collections::HashSet<String>) -> bool {
    EXCEPTIONS_READY.store(false, Ordering::Release);
    let (Some(profile), Some(mut list)) = (
        request_context_get_global_context(),
        dictionary_value_create(),
    ) else {
        return false;
    };
    for site in sites {
        for pattern in patterns(site) {
            let Some(mut entry) = dictionary_value_create() else {
                return false;
            };
            if entry.set_int(Some(&CefString::from("setting")), 1) == 0
                || list.set_dictionary(Some(&CefString::from(pattern.as_str())), Some(&mut entry))
                    == 0
            {
                return false;
            }
        }
    }
    let ok = set(
        &profile,
        "profile.content_settings.exceptions.cookies",
        |v| v.set_dictionary(Some(&mut list)),
    );
    EXCEPTIONS_READY.store(ok, Ordering::Release);
    ok
}

/// Empties lists of decisions for single sites.
pub fn forget_exceptions(lists: impl Iterator<Item = &'static str>) -> bool {
    let Some(profile) = request_context_get_global_context() else {
        return false;
    };
    let mut all = true;
    for list in lists {
        let name = format!("profile.content_settings.exceptions.{list}");
        all &= dictionary_value_create()
            .is_some_and(|mut empty| set(&profile, &name, |v| v.set_dictionary(Some(&mut empty))));
    }
    all
}

/// What Chromium was told last.
#[derive(Default)]
pub struct Prefs {
    cookies: Option<bool>,
    dns: Option<(&'static str, String)>,
}

impl Prefs {
    pub fn apply(&mut self, settings: &Settings, template: &str) {
        let cookies = settings.block_third_party_cookies;
        let dns = ferrum_core::privacy::dns(settings, template);
        let invalid = settings.secure_dns == SecureDns::Custom && dns.0 != "secure";
        if !invalid && self.cookies == Some(cookies) && self.dns.as_ref() == Some(&dns) {
            READY.store(true, Ordering::Release);
            return;
        }
        READY.store(false, Ordering::Release);
        if invalid {
            return;
        }
        if self.cookies != Some(cookies) {
            self.cookies = None;
            let Some(profile) = request_context_get_global_context() else {
                return;
            };
            if !set(&profile, "profile.cookie_controls_mode", |v| {
                v.set_int(i32::from(cookies))
            }) {
                return;
            }
            self.cookies = Some(cookies);
        }
        if self.dns.as_ref() != Some(&dns) {
            self.dns = None;
            let Some(global) = preference_manager_get_global() else {
                return;
            };
            // Apply and verify both. A half-applied server cannot count as success.
            if !set(&global, "dns_over_https.templates", |v| {
                v.set_string(Some(&CefString::from(dns.1.as_str())))
            }) || !set(&global, "dns_over_https.mode", |v| {
                v.set_string(Some(&CefString::from(dns.0)))
            }) {
                return;
            }
            self.dns = Some(dns);
        }
        READY.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_literal_site_can_receive_cookie_access() {
        for malformed in [
            "",
            "*",
            "[*.]example.test",
            "ok,*",
            "ok:443",
            "https://ok.test",
            "a..b",
            "a/b",
        ] {
            assert!(patterns(malformed).is_empty());
        }
        assert_eq!(
            patterns("example.test"),
            ["*,example.test", "*,www.example.test"]
        );
        assert_eq!(patterns("127.0.0.1"), ["*,127.0.0.1"]);
        assert_eq!(patterns("::1"), ["*,[::1]"]);
    }
}
