//! Visited pages and their file. The file grows by a line per visit, so a page load never
//! rewrites the whole history. It is written anew when something was removed, because
//! removed pages must not stay on the disk.
use crate::{
    navigation::{MAX_URL_BYTES, clean_title},
    profile::replace_file,
};
use ferrum_contract::{DAY, History, Link, PageVisit};
use std::borrow::Cow;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_HISTORY: usize = 20_000;
/// Old entries go in groups, because each removal writes the file anew.
const SLACK: usize = 500;
/// Longer addresses hold data rather than a place to return to.
const MAX_ADDRESS: usize = 2048;
const MAX_BYTES: u64 = 128 * 1024 * 1024;
const NAME: &str = "history.log";
const HEAD: &str = "{\"ferrum-history\":1}\n";

/// The fallback without a time zone. The host supplies the local clock.
pub fn utc_clock() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Puts a page on top. A second visit on the same day replaces the first entry.
pub fn record(list: &History, url: &str, title: &str, now: i64) -> History {
    if url.len() > MAX_ADDRESS {
        return list.clone();
    }
    let day = now.div_euclid(DAY);
    let same = list
        .iter()
        .take_while(|v| v.day() >= day)
        .position(|v| v.day() == day && &*v.url == url);
    let entry = Arc::new(PageVisit {
        url: url.into(),
        title: title.into(),
        time: now,
        visits: same.map_or(0, |i| list[i].visits).saturating_add(1),
    });
    let keep = if list.len() > MAX_HISTORY + SLACK {
        MAX_HISTORY
    } else {
        list.len()
    };
    let mut next = Vec::with_capacity(keep + 1);
    next.push(entry);
    let old = list.iter().take(keep).enumerate();
    next.extend(
        old.filter(|&(i, _)| Some(i) != same)
            .map(|(_, v)| v.clone()),
    );
    next.into()
}

/// Titles often arrive after the page itself.
pub fn retitle(list: &History, url: &str, title: &str) -> Option<History> {
    let index = list.iter().take(100).position(|v| &*v.url == url)?;
    let mut next = list.to_vec();
    next[index] = Arc::new(PageVisit {
        title: title.into(),
        ..(*next[index]).clone()
    });
    Some(next.into())
}

pub fn without(list: &History, gone: impl Fn(&PageVisit) -> bool) -> History {
    list.iter().filter(|v| !gone(v)).cloned().collect()
}

/// Entries from the time before visits had a time of their own.
pub(crate) fn adopt(list: History, old: &[Link]) -> History {
    if old.is_empty() {
        return list;
    }
    let known: HashSet<&str> = list.iter().map(|v| &*v.url).collect();
    let old = old
        .iter()
        .filter(|l| plausible(&l.url) && !known.contains(l.url.as_str()))
        .map(|l| {
            Arc::new(PageVisit {
                url: l.url.as_str().into(),
                title: clean_title(&l.title).into(),
                time: 0,
                visits: 1,
            })
        });
    list.iter().cloned().chain(old).collect()
}

/// A cheap check of stored text. An address is parsed completely before it is opened.
fn plausible(url: &str) -> bool {
    url.len() <= MAX_ADDRESS.min(MAX_URL_BYTES)
        && (url.starts_with("https://") || url.starts_with("http://"))
        && !url
            .bytes()
            .any(|b| b <= b' ' || b == b'\\' || !b.is_ascii())
}

type Line<'a> = (i64, u32, Cow<'a, str>, Cow<'a, str>);

fn write_line(out: &mut Vec<u8>, v: &PageVisit) -> io::Result<()> {
    serde_json::to_writer(&mut *out, &(v.time, v.visits, &*v.url, &*v.title))?;
    out.push(b'\n');
    Ok(())
}

fn damaged_name(folder: &Path, n: u32) -> PathBuf {
    folder.join(format!("history.damaged-{n}.log"))
}

/// The file as it was last written. Lives on the writer thread.
pub(crate) struct Log {
    folder: PathBuf,
    saved: History,
    lines: usize,
    /// The next save has to write everything.
    rewrite: bool,
    /// The file has lines nobody could read. They are kept in a copy.
    damaged: bool,
}

impl Log {
    pub fn open(folder: &Path) -> io::Result<Self> {
        let mut log = Self {
            folder: folder.to_owned(),
            saved: History::default(),
            lines: 0,
            rewrite: true,
            damaged: false,
        };
        let file = match File::open(folder.join(NAME)) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(log),
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "History exceeds the size limit",
            ));
        }
        log.read(&bytes)?;
        Ok(log)
    }

    pub fn history(&self) -> &History {
        &self.saved
    }

    fn read(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut lines = bytes.split(|&b| b == b'\n');
        let head = lines.next().unwrap_or_default();
        #[derive(serde::Deserialize)]
        struct Head {
            #[serde(rename = "ferrum-history")]
            version: u32,
        }
        let known = match serde_json::from_slice::<Head>(head) {
            Ok(head) if head.version != 1 => {
                return Err(io::Error::new(
                    ErrorKind::Unsupported,
                    "Unsupported Ferrum history version",
                ));
            }
            Ok(_) => true,
            Err(_) => false,
        };
        // A write that was interrupted leaves an unfinished last line, nothing else.
        let whole = bytes.ends_with(b"\n");
        self.rewrite = !known || !whole;
        self.damaged = !known && !bytes.is_empty();
        let body = if known { &bytes[head.len()..] } else { bytes };
        let mut seen: HashSet<(i64, Box<str>)> = HashSet::new();
        let mut list = Vec::new();
        // Later lines replace earlier ones for the same page and day.
        for (n, line) in body.rsplit(|&b| b == b'\n').enumerate() {
            if line.is_empty() {
                continue;
            }
            self.lines += 1;
            let entry = serde_json::from_slice::<Line>(line)
                .ok()
                .filter(|l| plausible(&l.2) && l.0 >= 0);
            let Some((time, visits, url, title)) = entry else {
                if n > 0 {
                    self.damaged = true;
                    self.rewrite = true;
                }
                continue;
            };
            let visit = PageVisit {
                url: url.into(),
                title: clean_title(&title).into(),
                time,
                visits: visits.max(1),
            };
            if list.len() < MAX_HISTORY + SLACK && seen.insert((visit.day(), visit.url.clone())) {
                list.push(Arc::new(visit));
            }
        }
        list.sort_by_key(|v| std::cmp::Reverse(v.time));
        self.saved = list.into();
        Ok(())
    }

    pub fn save(&mut self, next: &History) -> io::Result<()> {
        if Arc::ptr_eq(&self.saved, next) && !(self.rewrite && !next.is_empty()) {
            return Ok(());
        }
        // Lists share their entries, so equal ends are found by identity.
        let same = self
            .saved
            .iter()
            .rev()
            .zip(next.iter().rev())
            .take_while(|(a, b)| Arc::ptr_eq(a, b))
            .count();
        let old = &self.saved[..self.saved.len() - same];
        let new = &next[..next.len() - same];
        let known: HashSet<_> = old.iter().map(Arc::as_ptr).collect();
        let present: HashSet<_> = new.iter().map(|v| (v.day(), &*v.url)).collect();
        let removed = old.iter().any(|v| !present.contains(&(v.day(), &*v.url)));
        let fresh = new.iter().filter(|v| !known.contains(&Arc::as_ptr(v)));
        if removed || self.rewrite || self.lines > next.len() * 2 + 1000 {
            self.write_all(next)?;
        } else {
            let mut bytes = Vec::new();
            let mut count = 0;
            // Oldest first, as in the whole file.
            for visit in fresh.rev() {
                write_line(&mut bytes, visit)?;
                count += 1;
            }
            // A failure can leave half a line behind.
            self.rewrite = true;
            let mut file = OpenOptions::new()
                .append(true)
                .open(self.folder.join(NAME))?;
            file.write_all(&bytes)?;
            file.sync_data()?;
            self.rewrite = false;
            self.lines += count;
        }
        self.saved = next.clone();
        Ok(())
    }

    fn write_all(&mut self, next: &History) -> io::Result<()> {
        let path = self.folder.join(NAME);
        if self.damaged && !next.is_empty() {
            let free = (1..1000)
                .map(|n| damaged_name(&self.folder, n))
                .find(|p| !p.exists())
                .ok_or(ErrorKind::AlreadyExists)?;
            fs::copy(&path, free)?;
        }
        let mut bytes = Vec::with_capacity(next.len() * 140 + HEAD.len());
        bytes.extend_from_slice(HEAD.as_bytes());
        for visit in next.iter().rev() {
            write_line(&mut bytes, visit)?;
        }
        replace_file(&path, &bytes)?;
        if next.is_empty() {
            // Clearing the history includes what could not be read.
            let copies = (1..1000).map(|n| damaged_name(&self.folder, n));
            for copy in copies.take_while(|p| p.exists()) {
                fs::remove_file(copy)?;
            }
        }
        self.damaged = false;
        self.rewrite = false;
        self.lines = next.len();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn many(count: usize) -> History {
        (0..count)
            .map(|i| {
                Arc::new(PageVisit {
                    url: format!(
                        "https://site{}.example.org/articles/2026/{i}?ref=list",
                        i % 700
                    )
                    .into(),
                    title: format!("Article number {i} about iron, steel and rust - Example")
                        .into(),
                    time: 2_000_000_000 - i as i64 * 300,
                    visits: 1,
                })
            })
            .collect()
    }

    fn open(folder: &Path) -> Log {
        Log::open(folder).unwrap()
    }

    #[test]
    fn a_page_appears_once_a_day_with_its_visits() {
        let day = 20_000 * DAY;
        let mut list = History::default();
        for (url, at) in [("a", 10), ("b", 20), ("a", 30), ("a", DAY + 5)] {
            list = record(&list, &format!("https://{url}.test/"), url, day + at);
        }
        let seen: Vec<_> = list
            .iter()
            .map(|v| (&*v.title, v.time - day, v.visits))
            .collect();
        assert_eq!(seen, [("a", DAY + 5, 1), ("a", 30, 2), ("b", 20, 1)]);
        let list = retitle(&list, "https://a.test/", "new").unwrap();
        assert_eq!((&*list[0].title, &*list[1].title), ("new", "a"));
        assert_eq!(without(&list, |v| v.day() == 20_000).len(), 1);
        let long = format!("https://a.test/{}", "x".repeat(MAX_ADDRESS));
        assert_eq!(record(&list, &long, "", day).len(), 3);
    }

    #[test]
    fn old_entries_leave_in_groups() {
        let mut list = many(MAX_HISTORY + SLACK);
        list = record(&list, "https://new.test/", "", 2_000_100_000);
        assert_eq!(list.len(), MAX_HISTORY + SLACK + 1);
        list = record(&list, "https://newer.test/", "", 2_000_100_001);
        assert_eq!(list.len(), MAX_HISTORY + 1);
        assert_eq!(&*list[1].url, "https://new.test/");
    }

    #[test]
    fn visits_are_appended_and_removed_ones_leave_the_disk() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(NAME);
        let mut log = open(root.path());
        let day = 20_000 * DAY;
        let mut list = record(&History::default(), "https://a.test/", "A", day);
        log.save(&list).unwrap();
        let first = fs::read(&path).unwrap();
        list = record(&list, "https://b.test/", "B", day + 1);
        list = record(&list, "https://a.test/", "A \"2\"", day + 2);
        log.save(&list).unwrap();
        let second = fs::read(&path).unwrap();
        assert!(second.starts_with(&first) && second.len() > first.len());
        let mut log = open(root.path());
        assert_eq!(**log.history(), *list, "order, titles and counts survive");
        list = without(&list, |v| &*v.url == "https://b.test/");
        log.save(&list).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("b.test"));
        assert_eq!(text.lines().count(), 2);
    }

    #[test]
    fn a_damaged_file_keeps_every_readable_line_and_a_copy() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(NAME);
        let good = |i| format!("[{},1,\"https://a.test/{i}\",\"{i}\"]\n", 86_400 * i);
        let text = format!(
            "{HEAD}{}\0\0garbage\n[5,1,\"file:///x\",\"\"]\n{}",
            good(1),
            good(2)
        );
        fs::write(&path, &text).unwrap();
        let mut log = open(root.path());
        assert_eq!(log.history().len(), 2);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            text,
            "reading changes nothing"
        );
        let list = record(log.history(), "https://c.test/", "C", 86_400 * 9);
        log.save(&list).unwrap();
        let copy = damaged_name(root.path(), 1);
        assert_eq!(fs::read_to_string(&copy).unwrap(), text);
        assert_eq!(open(root.path()).history().len(), 3);
        log.save(&History::default()).unwrap();
        assert!(!copy.exists(), "clearing the history removes the copy");

        // An interrupted write is no damage, and the next write starts a new line.
        fs::write(&path, format!("{HEAD}{}[99,1,\"https://b", good(1))).unwrap();
        let mut log = open(root.path());
        let list = record(log.history(), "https://c.test/", "C", 86_400 * 9);
        log.save(&list).unwrap();
        assert!(!copy.exists());
        assert_eq!(open(root.path()).history().len(), 2);

        fs::write(&path, "{\"ferrum-history\":2}\n").unwrap();
        assert_eq!(
            Log::open(root.path()).err().unwrap().kind(),
            ErrorKind::Unsupported
        );
    }

    #[test]
    fn the_file_does_not_grow_without_end() {
        let root = tempfile::tempdir().unwrap();
        let mut log = open(root.path());
        let mut list = History::default();
        let lines = || {
            let text = fs::read_to_string(root.path().join(NAME)).unwrap();
            text.lines().count() - 1
        };
        for i in 0..5 {
            if i == 3 {
                assert_eq!(lines(), 3);
                // As after a day of reloading one page.
                log.lines = 1003;
            }
            list = record(&list, "https://a.test/", "A", 20_000 * DAY + i);
            log.save(&list).unwrap();
        }
        assert_eq!(lines(), 2);
        assert_eq!(open(root.path()).history()[0].visits, 5);
    }

    /// `cargo test --release -p ferrum-core measure -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn measure() {
        use std::time::Instant;
        let root = tempfile::tempdir().unwrap();
        let mut log = open(root.path());
        let list = many(MAX_HISTORY);
        let time = |what: &str, run: &mut dyn FnMut()| {
            let mut times: Vec<_> = (0..9)
                .map(|_| {
                    let start = Instant::now();
                    run();
                    start.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            times.sort_by(f64::total_cmp);
            println!("{what}: {:.3} ms", times[4]);
        };
        time("write all", &mut || {
            log.rewrite = true;
            log.save(&list).unwrap();
        });
        let size = fs::metadata(root.path().join(NAME)).unwrap().len();
        println!("file: {size} bytes");
        time("load", &mut || {
            assert_eq!(open(root.path()).history().len(), MAX_HISTORY);
        });
        let mut now = 2_000_000_100;
        let mut next = list.clone();
        time("record one visit", &mut || {
            now += 1;
            next = record(&next, &format!("https://n.test/{now}"), "New", now);
        });
        time("append one visit", &mut || {
            now += 1;
            next = record(&next, &format!("https://n.test/{now}"), "New", now);
            log.save(&next).unwrap();
        });
        let text: usize = list.iter().map(|v| v.url.len() + v.title.len()).sum();
        let fixed = list.len() * (size_of::<PageVisit>() + 16 + size_of::<usize>() * 2);
        println!(
            "in memory, without allocator overhead: {} bytes",
            text + fixed
        );
    }
}
