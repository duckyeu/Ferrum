//! Rules for questions of pages that need no engine.
use crate::navigation::{WebUrl, host, origin};
use std::net::IpAddr;

const MAX_TEXT: usize = 1000;
const MAX_LINES: usize = 12;

/// Data cannot be read or changed on its way: encrypted, or it never leaves this computer.
pub fn is_secure(url: &str) -> bool {
    url.starts_with("https://") || (url.starts_with("http://") && is_this_computer(url))
}

pub fn is_this_computer(url: &str) -> bool {
    let name = host(url).unwrap_or_default().trim_end_matches('.');
    match name.parse::<IpAddr>() {
        Ok(address) => address.is_loopback(),
        Err(_) => name == "localhost" || name.ends_with(".localhost"),
    }
}

/// The site that may ask for a permission, or nothing if the request has to be refused:
/// without encryption, or from a page of another site inside the visible one.
pub fn entitled(asking: &str, page: &str) -> Option<String> {
    let asking = WebUrl::parse(asking)?;
    let page = WebUrl::parse(page)?;
    (asking.same_origin(&page) && is_secure(asking.as_str()))
        .then(|| origin(asking.as_str()).map(str::to_owned))?
}

/// The site that a tab shows, and the one it is on its way to.
#[derive(Default)]
pub struct Sites {
    page: String,
    next: Option<String>,
}

impl Sites {
    pub fn begin(&mut self, url: &WebUrl) {
        self.next = origin(url.as_str()).map(str::to_owned);
    }

    pub fn commit(&mut self, url: &WebUrl) {
        self.page = origin(url.as_str()).unwrap_or_default().to_owned();
        self.next = None;
    }

    /// The way ended, perhaps without a new page.
    pub fn end(&mut self) {
        self.next = None;
    }

    /// Only the page itself or the one that comes next can ask for a password.
    pub fn may_sign_in(&self, site: &str) -> bool {
        !site.is_empty() && (self.page == site || self.next.as_deref() == Some(site))
    }
}

/// Text of a page for a window of the browser: limited, and without characters that
/// change the direction of what follows.
pub fn plain_text(text: &str) -> String {
    let mut out = String::new();
    let mut lines = 1;
    for (n, c) in text.trim().chars().enumerate() {
        if n == MAX_TEXT || (c == '\n' && lines == MAX_LINES) {
            out.push('…');
            break;
        }
        match c {
            '\n' => {
                lines += 1;
                out.push(c);
            }
            '\t' | '\u{2028}' | '\u{2029}' => out.push(' '),
            '\u{200e}' | '\u{200f}' | '\u{061c}' => {}
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_encrypted_or_local_sites_are_secure() {
        for url in [
            "https://example.com/",
            "http://127.0.0.1:80/",
            "http://127.9.9.9/",
            "http://[::1]:8000/a",
            "http://localhost/",
            "http://app.localhost:3000/",
        ] {
            assert!(is_secure(url), "{url}");
        }
        for url in [
            "http://example.com/",
            "http://192.168.0.1/",
            "http://localhost.example.com/",
            "http://127.0.0.1.example.com/",
            "ftp://127.0.0.1/",
            "about:blank",
            "",
        ] {
            assert!(!is_secure(url), "{url}");
        }
    }

    #[test]
    fn a_page_inside_another_site_may_not_ask() {
        let page = "https://a.test/path?q";
        assert_eq!(
            entitled("https://a.test/", page).as_deref(),
            Some("https://a.test")
        );
        for asking in [
            "https://b.test/",
            "https://a.test:444/",
            "http://a.test/",
            "https://sub.a.test/",
            "",
            "null",
        ] {
            assert_eq!(entitled(asking, page), None, "{asking}");
        }
        assert_eq!(entitled("http://a.test/", "http://a.test/"), None);
    }

    #[test]
    fn a_way_without_a_page_leaves_the_right_to_sign_in_where_it_was() {
        let url = |text| WebUrl::parse(text).unwrap();
        let (trusted, other) = ("https://trusted.test", "https://other.test");
        let mut sites = Sites::default();
        assert!(!sites.may_sign_in(""));
        sites.begin(&url(trusted));
        assert!(sites.may_sign_in(trusted));
        sites.commit(&url(trusted));
        // The server of the next page may ask before there is a page.
        sites.begin(&url(other));
        assert!(sites.may_sign_in(trusted) && sites.may_sign_in(other));
        sites.end();
        assert!(sites.may_sign_in(trusted) && !sites.may_sign_in(other));
        sites.begin(&url(other));
        sites.commit(&url(other));
        assert!(!sites.may_sign_in(trusted) && sites.may_sign_in(other));
    }

    #[test]
    fn texts_of_pages_are_short_and_keep_their_direction() {
        assert_eq!(plain_text(" a\u{202e}b\0\tc\nd "), "ab c\nd");
        assert_eq!(plain_text(&"x".repeat(5000)).chars().count(), MAX_TEXT + 1);
        assert_eq!(plain_text(&"x\n".repeat(50)).lines().count(), MAX_LINES);
    }
}
