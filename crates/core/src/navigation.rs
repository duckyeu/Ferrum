//! Separate an explicit user submission from a content-initiated URL.
//! Only the former can enter a trusted page or issue a search query.
use crate::privacy::{downgrade, is_local};
use ferrum_contract::{Page, SearchEngine};
use url::Url;

pub const MAX_URL_BYTES: usize = 8192;

#[derive(Clone, PartialEq, Eq)]
pub struct WebUrl(String);

impl WebUrl {
    pub fn parse(value: &str) -> Option<Self> {
        if !valid_text(value) || value.contains('\\') {
            return None;
        }
        let url = Url::parse(value).ok()?;
        if !matches!(url.scheme(), "https" | "http")
            || !url.has_host()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.as_str().len() > MAX_URL_BYTES
        {
            return None;
        }
        Some(Self(url.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Without the brackets of an IPv6 address.
    pub fn host(&self) -> &str {
        host(&self.0).unwrap_or_default()
    }

    pub fn same_origin(&self, other: &Self) -> bool {
        match (Url::parse(self.as_str()), Url::parse(other.as_str())) {
            (Ok(a), Ok(b)) => a.origin() == b.origin(),
            _ => false,
        }
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

/// Name or number of the server in an address that is already in its normal form.
pub fn host(url: &str) -> Option<&str> {
    let start = url.find("://")? + 3;
    let rest = &origin(url)?[start..];
    if let Some(number) = rest.strip_prefix('[') {
        return number.split(']').next();
    }
    rest.split(':').next()
}

/// A site is the same with and without this beginning.
pub fn bare_host(host: &str) -> &str {
    host.strip_prefix("www.").unwrap_or(host)
}

/// Scheme, host and port of an address that is already in its normal form.
pub fn origin(url: &str) -> Option<&str> {
    let start = url.find("://")? + 3;
    let end = url[start..].find('/').map_or(url.len(), |i| start + i);
    (end > start).then(|| &url[..end])
}

#[derive(Clone, PartialEq, Eq)]
pub enum Destination {
    Web(WebUrl),
    Native(Page),
}

pub fn internal_url(page: Page) -> Option<&'static str> {
    Some(match page {
        Page::NewTab => "ferrum://newtab",
        Page::Settings => "ferrum://settings",
        Page::History => "ferrum://history",
        Page::Bookmarks => "ferrum://bookmarks",
        Page::Downloads => "ferrum://downloads",
        Page::Performance => "ferrum://performance",
        Page::Web | Page::Error => return None,
    })
}

pub fn internal_page(url: &str) -> Option<Page> {
    let candidate = url.strip_suffix('/').unwrap_or(url);
    [
        Page::NewTab,
        Page::Settings,
        Page::History,
        Page::Bookmarks,
        Page::Downloads,
        Page::Performance,
    ]
    .into_iter()
    .find(|&p| internal_url(p).is_some_and(|s| s.eq_ignore_ascii_case(candidate)))
}

pub fn search_name(engine: SearchEngine) -> &'static str {
    match engine {
        SearchEngine::DuckDuckGo => "DuckDuckGo",
        SearchEngine::Google => "Google",
        SearchEngine::Bing => "Bing",
    }
}

fn spoof_control(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn valid_text(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_URL_BYTES && !value.chars().any(spoof_control)
}

/// Keep page text to one line in the native chrome, independently of the address.
pub fn clean_title(title: &str) -> String {
    title
        .trim()
        .chars()
        .filter(|&ch| !spoof_control(ch))
        .take(256)
        .collect()
}

fn host_and_port(value: &str) -> bool {
    let Some((host, port)) = value.split_once(':') else {
        return false;
    };
    (host.eq_ignore_ascii_case("localhost") || host.contains('.'))
        && !port.is_empty()
        && port.bytes().all(|c| c.is_ascii_digit())
}

/// What an entry in the address bar means.
#[derive(Clone, PartialEq, Eq)]
pub enum Intent<'a> {
    Page(Page),
    Address(WebUrl),
    Search(&'a str),
}

/// Search only for an intentional, plain query. Do not send unsupported schemes,
/// apparent credentials, local paths or malformed addresses to the search engine.
pub fn understand(input: &str) -> Option<Intent<'_>> {
    if !valid_text(input) {
        return None;
    }
    let text = input.trim();
    if text.is_empty() || text.starts_with(['/', '\\', '~']) || text.contains('\\') {
        return None;
    }
    if let Some(page) = internal_page(text) {
        return Some(Intent::Page(page));
    }
    if text
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        || text
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
    {
        return WebUrl::parse(text).map(Intent::Address);
    }
    let authority = text.split(['/', '?', '#']).next()?;
    if authority.contains('@') {
        return None;
    }
    if !authority.contains(char::is_whitespace)
        && (authority.contains('.')
            || authority.starts_with('[')
            || authority
                .split(':')
                .next()?
                .eq_ignore_ascii_case("localhost"))
    {
        if authority.contains(':') && !authority.starts_with('[') && !host_and_port(authority) {
            return None;
        }
        let secure = WebUrl::parse(&format!("https://{text}"))?;
        // Servers in this computer and network are mostly without encryption.
        let plain = is_local(secure.host()) && !authority.ends_with("443");
        let url = if plain {
            downgrade(&secure)
        } else {
            Some(secure)
        };
        return url.map(Intent::Address);
    }
    if let Some((prefix, _)) = text.split_once(':')
        && !prefix.contains(char::is_whitespace)
    {
        return None;
    }
    if text.contains("://") || text.starts_with('.') {
        return None;
    }
    Some(Intent::Search(text))
}

pub fn resolve(input: &str, engine: SearchEngine) -> Option<Destination> {
    let query = match understand(input)? {
        Intent::Page(page) => return Some(Destination::Native(page)),
        Intent::Address(url) => return Some(Destination::Web(url)),
        Intent::Search(query) => query,
    };
    search_url(query, engine).map(Destination::Web)
}

/// Always a search, also for text that looks like an address. Only for a request of the
/// user that names the engine.
pub fn search_url(query: &str, engine: SearchEngine) -> Option<WebUrl> {
    if query.trim().is_empty() {
        return None;
    }
    let base = match engine {
        SearchEngine::DuckDuckGo => "https://duckduckgo.com/",
        SearchEngine::Google => "https://www.google.com/search",
        SearchEngine::Bing => "https://www.bing.com/search",
    };
    let mut url = Url::parse(base).ok()?;
    url.query_pairs_mut().append_pair("q", query);
    WebUrl::parse(url.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use SearchEngine::*;

    fn submitted(text: &str) -> String {
        match resolve(text, DuckDuckGo).unwrap() {
            Destination::Web(url) => url.into_string(),
            _ => panic!("expected web navigation"),
        }
    }

    #[test]
    fn host_and_query_are_distinct() {
        assert_eq!(submitted("Example.org"), "https://example.org/");
        assert_eq!(
            submitted("localhost:8443/path"),
            "https://localhost:8443/path"
        );
        assert_eq!(submitted("[::1]:4040/?q=1"), "http://[::1]:4040/?q=1");
        assert_eq!(submitted("localhost:3000"), "http://localhost:3000/");
        assert_eq!(submitted("192.168.1.1"), "http://192.168.1.1/");
        assert_eq!(
            submitted("HTTP://127.0.0.1:8080/a b"),
            "http://127.0.0.1:8080/a%20b"
        );
        assert_eq!(
            submitted("rust & 100% + café"),
            "https://duckduckgo.com/?q=rust+%26+100%25+%2B+caf%C3%A9"
        );
        assert!(submitted("żółw.pl").starts_with("https://xn--"));
        for engine in [Google, Bing, DuckDuckGo] {
            let Some(Destination::Web(url)) = resolve("x&client=secret", engine) else {
                panic!()
            };
            assert_eq!(Url::parse(url.as_str()).unwrap().query_pairs().count(), 1);
        }
    }

    #[test]
    fn parts_of_an_address() {
        for (url, origin_, host_) in [
            ("https://a.test/", "https://a.test", "a.test"),
            (
                "http://a.test:81/x?u=http://b/",
                "http://a.test:81",
                "a.test",
            ),
            ("http://[::1]:8080/", "http://[::1]:8080", "::1"),
        ] {
            assert_eq!(origin(url), Some(origin_));
            assert_eq!(WebUrl::parse(url).unwrap().host(), host_);
        }
        assert_eq!(origin("ferrum:"), None);
    }

    #[test]
    fn never_promote_web_content_to_native_or_search() {
        for input in [
            "ferrum://settings",
            "javascript:alert(1)",
            "plain text",
            "file:///test",
            "data:text/html,x",
            "about:blank",
        ] {
            assert!(WebUrl::parse(input).is_none());
        }
        assert!(matches!(
            resolve("Ferrum://SETTINGS/", Bing),
            Some(Destination::Native(Page::Settings))
        ));
        for url in [
            "ferrum://settings?debug",
            "ferrum://settings.evil.test",
            "chrome://flags",
            "https://a:b@example.org",
            "user:p455@host",
            "user@example.test",
            "data:,private",
            "file:///C:/Users",
            "javascript:alert(1)",
            "ftp://example.org",
            "C:\\private",
            "//host/path",
            "example.net:bad",
            "mailto:private",
            " https://",
            "https://example.org/\n",
            "\u{202e}javascript:x",
            "   ",
            "a\tb",
        ] {
            assert!(resolve(url, Bing).is_none(), "{url:?}");
        }
        assert!(resolve(&"x".repeat(MAX_URL_BYTES + 1), Google).is_none());
    }
    #[test]
    fn limit_untrusted_titles() {
        assert_eq!(clean_title("  safe\u{202e} \nname\u{0000}"), "safe name");
        assert_eq!(clean_title(&"😄".repeat(500)).chars().count(), 256);
    }

    #[test]
    fn a_requested_search_never_becomes_an_address() {
        let url = search_url("example.com/a?b", Bing).unwrap();
        assert_eq!(
            url.as_str(),
            "https://www.bing.com/search?q=example.com%2Fa%3Fb"
        );
        assert!(search_url("  ", Google).is_none());
    }
}
