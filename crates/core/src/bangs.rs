//! Search engines: the default one, one of the user's own, and shortcuts such as `!w`.
//! They are resolved here. No other site learns which one was used.
use crate::navigation::{WebUrl, origin};
use ferrum_contract::SearchEngine;
use url::form_urlencoded::byte_serialize;

/// Name, address of a search with `%s` for the words, and the shortcuts.
struct Engine(&'static str, &'static str, &'static [&'static str]);

/// Written by hand from the public search pages of these sites.
#[rustfmt::skip]
const ENGINES: &[Engine] = &[
    Engine("DuckDuckGo", "https://duckduckgo.com/?q=%s", &["d", "ddg"]),
    Engine("Google", "https://www.google.com/search?q=%s", &["g"]),
    Engine("Google Images", "https://www.google.com/search?tbm=isch&q=%s", &["gi", "i"]),
    Engine("Google Maps", "https://www.google.com/maps?q=%s", &["m", "gm", "maps"]),
    Engine("Google Translate", "https://translate.google.com/?text=%s", &["gt", "translate"]),
    Engine("Google Scholar", "https://scholar.google.com/scholar?q=%s", &["gsc", "scholar"]),
    Engine("Bing", "https://www.bing.com/search?q=%s", &["b"]),
    Engine("Brave Search", "https://search.brave.com/search?q=%s", &["brave"]),
    Engine("Startpage", "https://www.startpage.com/sp/search?query=%s", &["sp"]),
    Engine("Ecosia", "https://www.ecosia.org/search?q=%s", &["ec", "ecosia"]),
    Engine("Wikipedia", "https://en.wikipedia.org/w/index.php?search=%s", &["w", "wen"]),
    Engine("Wikipedia (German)", "https://de.wikipedia.org/w/index.php?search=%s", &["wde"]),
    Engine("Wikipedia (Polish)", "https://pl.wikipedia.org/w/index.php?search=%s", &["wpl"]),
    Engine("Wiktionary", "https://en.wiktionary.org/w/index.php?search=%s", &["wt"]),
    Engine("OpenStreetMap", "https://www.openstreetmap.org/search?query=%s", &["osm"]),
    Engine("YouTube", "https://www.youtube.com/results?search_query=%s", &["yt"]),
    Engine("Reddit", "https://www.reddit.com/search/?q=%s", &["r"]),
    Engine("Hacker News", "https://hn.algolia.com/?q=%s", &["hn"]),
    Engine("GitHub", "https://github.com/search?q=%s", &["gh"]),
    Engine("Stack Overflow", "https://stackoverflow.com/search?q=%s", &["so"]),
    Engine("MDN", "https://developer.mozilla.org/en-US/search?q=%s", &["mdn"]),
    Engine("crates.io", "https://crates.io/search?q=%s", &["crates"]),
    Engine("Rust documentation", "https://doc.rust-lang.org/std/?search=%s", &["rust"]),
    Engine("npm", "https://www.npmjs.com/search?q=%s", &["npm"]),
    Engine("PyPI", "https://pypi.org/search/?q=%s", &["pypi"]),
    Engine("arXiv", "https://arxiv.org/search/?query=%s&searchtype=all", &["arxiv"]),
    Engine("Wolfram Alpha", "https://www.wolframalpha.com/input?i=%s", &["wa"]),
    Engine("Amazon", "https://www.amazon.com/s?k=%s", &["a"]),
    Engine("Amazon (German)", "https://www.amazon.de/s?k=%s", &["ade"]),
    Engine("eBay", "https://www.ebay.com/sch/i.html?_nkw=%s", &["e", "ebay"]),
    Engine("IMDb", "https://www.imdb.com/find/?q=%s", &["imdb"]),
    Engine("Steam", "https://store.steampowered.com/search/?term=%s", &["steam"]),
    Engine("Internet Archive", "https://archive.org/search?query=%s", &["ia", "archive"]),
];

/// A search with a shortcut.
#[derive(Clone, PartialEq, Eq)]
pub struct Bang<'a> {
    pub name: &'static str,
    pub words: String,
    pub shortcut: &'a str,
    pub url: WebUrl,
}

/// Puts words into an address. `%20` is a space in a path and in a query.
fn fill(template: &str, words: &str) -> Option<WebUrl> {
    let words: String = byte_serialize(words.as_bytes()).collect();
    WebUrl::parse(&template.replace("%s", &words.replace('+', "%20")))
}

/// Understands `!w iron` and `iron !w`. Without words it leads to the site itself. A
/// shortcut that is not in the list stays part of an ordinary search.
pub fn find(text: &str) -> Option<Bang<'_>> {
    let text = text.trim();
    let (first, after) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let (before, last) = text.rsplit_once(char::is_whitespace).unwrap_or(("", text));
    [(first, after), (last, before)]
        .into_iter()
        .find_map(|(word, rest)| {
            let shortcut = word.strip_prefix('!')?;
            let Engine(name, template, _) = ENGINES
                .iter()
                .find(|e| e.2.iter().any(|s| s.eq_ignore_ascii_case(shortcut)))?;
            let words = rest.trim();
            let url = if words.is_empty() {
                WebUrl::parse(origin(template)?)?
            } else {
                fill(template, words)?
            };
            Some(Bang {
                name,
                words: words.to_owned(),
                shortcut,
                url,
            })
        })
}

/// The address of a search engine in the form it is stored, if searches can use it.
/// The words may be anywhere behind the host, which must never depend on them.
pub fn custom(text: &str) -> Option<String> {
    let text = text.trim();
    let whole = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    let (one, two) = (fill(&whole, "a")?, fill(&whole, "b")?);
    (whole.contains("%s") && whole.len() <= 1024 && one.same_origin(&two)).then_some(whole)
}

/// What the user calls the engine.
pub fn name(engine: SearchEngine, template: &str) -> &str {
    match engine {
        SearchEngine::DuckDuckGo => "DuckDuckGo",
        SearchEngine::Google => "Google",
        SearchEngine::Bing => "Bing",
        SearchEngine::Custom => crate::navigation::host(template).unwrap_or("DuckDuckGo"),
    }
}

/// Always a search, also for text that looks like an address.
pub fn search(engine: SearchEngine, template: &str, words: &str) -> Option<WebUrl> {
    if words.trim().is_empty() {
        return None;
    }
    let base = match engine {
        SearchEngine::Google => "https://www.google.com/search?q=%s",
        SearchEngine::Bing => "https://www.bing.com/search?q=%s",
        SearchEngine::Custom if !template.is_empty() => template,
        SearchEngine::DuckDuckGo | SearchEngine::Custom => "https://duckduckgo.com/?q=%s",
    };
    fill(base, words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leads(text: &str) -> Option<String> {
        find(text).map(|b| b.url.into_string())
    }

    #[test]
    fn shortcuts_work_at_both_ends() {
        let iron = "https://en.wikipedia.org/w/index.php?search=iron%20%26%20rust";
        for text in ["!w iron & rust", " iron & rust  !W ", "!wen  iron & rust"] {
            assert_eq!(leads(text).as_deref(), Some(iron), "{text}");
        }
        assert_eq!(leads("!gh").as_deref(), Some("https://github.com/"));
        for text in [
            "",
            "!",
            "!nosuch iron",
            "iron !w rust",
            "wow!",
            "iron!w",
            "w",
        ] {
            assert!(find(text).is_none(), "{text}");
        }
    }

    #[test]
    fn every_engine_is_reachable_by_its_own_shortcuts() {
        let mut seen = std::collections::HashSet::new();
        for Engine(name, template, shortcuts) in ENGINES {
            assert_eq!(custom(template).as_deref(), Some(*template), "{name}");
            assert!(template.starts_with("https://"));
            for shortcut in *shortcuts {
                assert!(seen.insert(*shortcut), "{shortcut} is used twice");
                assert_eq!(find(&format!("!{shortcut} x")).unwrap().name, *name);
            }
        }
    }

    #[test]
    fn an_own_engine_needs_a_place_for_the_words_behind_the_host() {
        let own = custom("search.test/find/%s?in=all").unwrap();
        assert_eq!(own, "https://search.test/find/%s?in=all");
        assert_eq!(name(SearchEngine::Custom, &own), "search.test");
        let url = search(SearchEngine::Custom, &own, "a/b c?d").unwrap();
        assert_eq!(
            url.as_str(),
            "https://search.test/find/a%2Fb%20c%3Fd?in=all"
        );
        assert!(search(SearchEngine::Google, "", "  ").is_none());
        for text in [
            "",
            "https://search.test/",
            "https://%s.test/",
            "https://%s/",
            "ftp://search.test/%s",
            "https://me:key@search.test/%s",
            "javascript:%s",
        ] {
            assert!(custom(text).is_none(), "{text}");
        }
    }
}
