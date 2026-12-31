//! Bookmarks and the HTML file every browser reads and writes. The file is untrusted:
//! nothing in it is rendered or requested, and only web addresses are taken.
use crate::navigation::{WebUrl, clean_title};
use ferrum_contract::Bookmark;
use std::collections::HashSet;
use std::fmt::Write;

pub const MAX_BOOKMARKS: usize = 5_000;
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_FOLDER: usize = 100;
const MAX_DEPTH: usize = 32;

pub fn clean_folder(name: &str) -> String {
    clean_title(name).chars().take(MAX_FOLDER).collect()
}

/// Stored or imported entries, checked and without duplicates.
pub fn sanitize(list: impl IntoIterator<Item = Bookmark>) -> Vec<Bookmark> {
    let mut seen = HashSet::new();
    list.into_iter()
        .filter_map(|b| {
            let url = WebUrl::parse(&b.url)?.into_string();
            seen.insert(url.clone()).then(|| Bookmark {
                url,
                title: clean_title(&b.title),
                folder: clean_folder(&b.folder),
            })
        })
        .take(MAX_BOOKMARKS)
        .collect()
}

#[derive(Default)]
pub struct Import {
    pub bookmarks: Vec<Bookmark>,
    /// Entries that are no web addresses, such as scripts.
    pub skipped: usize,
}

/// Adds what is new after the entries that exist. Returns the list and the number added.
pub fn merge(old: &[Bookmark], new: Vec<Bookmark>) -> (Vec<Bookmark>, usize) {
    let known: HashSet<&str> = old.iter().map(|b| b.url.as_str()).collect();
    let new = new.into_iter().filter(|b| !known.contains(b.url.as_str()));
    let list: Vec<_> = old.iter().cloned().chain(new).take(MAX_BOOKMARKS).collect();
    let added = list.len() - old.len();
    (list, added)
}

struct Tag<'a> {
    name: &'a str,
    href: Option<&'a str>,
    toolbar: bool,
}

/// One tag and the length of its source, which starts with `<`.
fn tag(source: &str) -> Option<(Tag<'_>, usize)> {
    let bytes = source.as_bytes();
    if source.starts_with("<!--") {
        let end = source.find("-->")? + 3;
        let name = "";
        return Some((
            Tag {
                name,
                href: None,
                toolbar: false,
            },
            end,
        ));
    }
    let word = |mut at: usize| {
        while at < bytes.len()
            && !bytes[at].is_ascii_whitespace()
            && !matches!(bytes[at], b'>' | b'=')
        {
            at += 1;
        }
        at
    };
    let mut at = word(1);
    let mut tag = Tag {
        name: &source[1..at],
        href: None,
        toolbar: false,
    };
    loop {
        while at < bytes.len() && (bytes[at].is_ascii_whitespace() || bytes[at] == b'=') {
            at += 1;
        }
        match bytes.get(at)? {
            b'>' => return Some((tag, at + 1)),
            _ => {
                let start = at;
                at = word(at);
                let name = &source[start..at];
                let mut value = "";
                while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                    at += 1;
                }
                if bytes.get(at) == Some(&b'=') {
                    at += 1;
                    while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                        at += 1;
                    }
                    if let Some(&quote @ (b'"' | b'\'')) = bytes.get(at) {
                        let end = at + 1 + source[at + 1..].find(char::from(quote))?;
                        value = &source[at + 1..end];
                        at = end + 1;
                    } else {
                        let start = at;
                        while at < bytes.len()
                            && !bytes[at].is_ascii_whitespace()
                            && bytes[at] != b'>'
                        {
                            at += 1;
                        }
                        value = &source[start..at];
                    }
                }
                if name.eq_ignore_ascii_case("href") {
                    tag.href.get_or_insert(value);
                } else if name.eq_ignore_ascii_case("personal_toolbar_folder") {
                    tag.toolbar = value.eq_ignore_ascii_case("true");
                }
            }
        }
    }
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16),
                        None => number.parse(),
                    };
                    char::from_u32(code.ok()?)
                }
            }
        });
        match (decoded, end) {
            (Some(ch), Some(end)) => {
                out.push(ch);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// Reads a bookmark file of any browser. Broken markup usually loses only its own entry.
pub fn parse(source: &str) -> Import {
    let mut import = Import::default();
    let mut seen = HashSet::new();
    // Names of the open lists. The outermost one and the bookmarks bar have none.
    let mut folders: Vec<String> = Vec::new();
    let mut deeper = 0usize;
    let mut next_folder = String::new();
    let mut link: Option<&str> = None;
    let mut heading: Option<bool> = None;
    let mut text = String::new();
    let mut broken = 0;
    let mut rest = source;
    while let Some(at) = rest.find('<') {
        if link.is_some() || heading.is_some() {
            text.push_str(&rest[..at]);
        }
        rest = &rest[at..];
        let Some((tag, length)) = tag(rest) else {
            // An unfinished tag or quote. Go on after its first character, but not for
            // ever: each attempt can read the rest of the file.
            if broken == 16 {
                break;
            }
            broken += 1;
            rest = &rest[1..];
            continue;
        };
        rest = &rest[length..];
        match tag.name.to_ascii_lowercase().as_str() {
            "a" => {
                link = tag.href;
                heading = None;
                text.clear();
            }
            "/a" => {
                let Some(href) = link.take() else { continue };
                match WebUrl::parse(unescape(href.trim()).as_str()) {
                    Some(url) if seen.insert(url.as_str().to_owned()) => {
                        if import.bookmarks.len() < MAX_BOOKMARKS {
                            let names: Vec<_> = folders
                                .iter()
                                .map(String::as_str)
                                .filter(|f| !f.is_empty())
                                .collect();
                            import.bookmarks.push(Bookmark {
                                url: url.into_string(),
                                title: clean_title(&unescape(&text)),
                                folder: clean_folder(&names.join(" / ")),
                            });
                        } else {
                            import.skipped += 1;
                        }
                    }
                    Some(_) => {}
                    None => import.skipped += 1,
                }
            }
            "h3" => {
                heading = Some(tag.toolbar);
                link = None;
                text.clear();
            }
            "/h3" => {
                if let Some(toolbar) = heading.take() {
                    next_folder = if toolbar {
                        String::new()
                    } else {
                        clean_title(&unescape(&text))
                    };
                }
            }
            "dl" => {
                if folders.len() < MAX_DEPTH {
                    folders.push(std::mem::take(&mut next_folder));
                } else {
                    deeper += 1;
                }
            }
            "/dl" => {
                if deeper > 0 {
                    deeper -= 1;
                } else {
                    folders.pop();
                }
            }
            _ => {}
        }
    }
    import
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            ch => out.push(ch),
        }
    }
    out
}

/// Folder names in the order of the page: none first, then by name.
pub fn folders(list: &[Bookmark]) -> Vec<&str> {
    let names: HashSet<&str> = list.iter().map(|b| b.folder.as_str()).collect();
    let mut names: Vec<_> = names.into_iter().collect();
    names.sort_by_key(|name| (name.to_lowercase(), *name));
    names
}

pub fn to_html(list: &[Bookmark]) -> String {
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
         <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
         <TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
    );
    for folder in folders(list) {
        if !folder.is_empty() {
            let _ = writeln!(out, "    <DT><H3>{}</H3>\n    <DL><p>", escape(folder));
        }
        for b in list.iter().filter(|b| b.folder == folder) {
            let (url, title) = (escape(&b.url), escape(&b.title));
            let _ = writeln!(out, "    <DT><A HREF=\"{url}\">{title}</A>");
        }
        if !folder.is_empty() {
            out.push_str("    </DL><p>\n");
        }
    }
    out.push_str("</DL><p>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(title: &str, url: &str, folder: &str) -> Bookmark {
        Bookmark {
            title: title.into(),
            url: url.into(),
            folder: folder.into(),
        }
    }

    #[test]
    fn reads_the_file_chrome_and_edge_write() {
        let file = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<!-- This is an automatically generated file. <A HREF="https://no.test/">no</A> -->
<TITLE>Bookmarks</TITLE><H1>Bookmarks</H1>
<DL><p>
    <DT><H3 ADD_DATE="1" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks bar</H3>
    <DL><p>
        <DT><A HREF="https://a.test/?x=1&amp;y=2" ADD_DATE="2" ICON="data:image/png;base64,AA>==">A &lt;b&gt; &#39;q&#39; &#x17C;</A>
        <DT><H3>Work &amp; more</H3>
        <DL><p>
            <DT><a href='http://b.test' >B <b>bold</b></a>
            <DT><H3>Deep</H3><DL><p><DT><A HREF=https://c.test/x>C</A></DL><p>
        </DL><p>
        <DT><A HREF="javascript:alert(1)">Script</A>
        <DT><A HREF="https://b2.test/">After</A>
    </DL><p>
    <DT><A HREF="https://a.test/?x=1&amp;y=2">Twice</A>
</DL><p>"#;
        let import = parse(file);
        assert_eq!(
            import.bookmarks,
            [
                mark("A <b> 'q' ż", "https://a.test/?x=1&y=2", ""),
                mark("B bold", "http://b.test/", "Work & more"),
                mark("C", "https://c.test/x", "Work & more / Deep"),
                mark("After", "https://b2.test/", ""),
            ]
        );
        assert_eq!(import.skipped, 1);
    }

    #[test]
    fn what_was_written_can_be_read_again() {
        let list = vec![
            mark("Plain", "https://a.test/", ""),
            mark(
                "\"Quotes\" & <tags>",
                "https://b.test/?a=1&b='2'",
                "Ümläut <x>",
            ),
            mark("", "https://c.test/", "abc"),
        ];
        let again = parse(&to_html(&list));
        assert_eq!(again.skipped, 0);
        let mut found = again.bookmarks;
        found.sort_by(|a, b| a.url.cmp(&b.url));
        let mut list = sanitize(list);
        list.sort_by(|a, b| a.url.cmp(&b.url));
        assert_eq!(found, list);
    }

    #[test]
    fn broken_and_hostile_files_end_quickly() {
        let cut = "<DL><DT><A HREF=\"https://a.test/\">A</A><DT><A HREF=\"https://b.test/";
        assert_eq!(parse(cut).bookmarks.len(), 1);
        assert_eq!(parse("<a href=https://a.test/>x</a").bookmarks.len(), 0);
        for text in ["", "<", "<!--", "&#;", "</DL></DL><H3>", "no markup"] {
            assert!(parse(text).bookmarks.is_empty());
        }
        let deep = "<DL><H3>x</H3>".repeat(100_000) + "<A HREF=https://a.test/>x</A>";
        assert_eq!(parse(&deep).bookmarks[0].folder.chars().count(), MAX_FOLDER);
        let many: String = (0..MAX_BOOKMARKS + 5)
            .map(|i| format!("<A HREF=https://a.test/{i}>x</A>"))
            .collect();
        let import = parse(&many);
        assert_eq!((import.bookmarks.len(), import.skipped), (MAX_BOOKMARKS, 5));
    }

    #[test]
    fn unfinished_tags_do_not_take_quadratic_time() {
        let start = std::time::Instant::now();
        parse(&"<a x=\"".repeat(200_000));
        parse(&"<a ".repeat(200_000));
        parse(&"<!--".repeat(200_000));
        assert!(start.elapsed().as_secs() < 5);
    }

    #[test]
    fn merging_keeps_existing_entries() {
        let old = vec![mark("Mine", "https://a.test/", "")];
        let new = vec![
            mark("Other", "https://a.test/", "x"),
            mark("B", "https://b.test/", "x"),
        ];
        let (list, added) = merge(&old, new);
        assert_eq!((list[0].title.as_str(), list.len(), added), ("Mine", 2, 1));
    }
}
