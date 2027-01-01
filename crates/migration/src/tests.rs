//! Only synthetic, disposable profile trees. Never invoke detect() on the developer's account.
use super::*;
use discover::discover;
use ferrum_contract::{DAY, History};
use rusqlite::Connection;
use std::fs;
use std::path::Path;
use std::sync::Arc;

const CHROME: &str = "Google/Chrome/User Data/Default";
const FIREFOX: &str = "Mozilla/Firefox/Profiles/synthetic.default-release";
const BOTH: Selection = Selection {
    bookmarks: true,
    history: true,
};
const ONLY_HISTORY: Selection = Selection {
    bookmarks: false,
    history: true,
};
const BOOKMARKS: &str = r#"{"roots":{"bookmark_bar":{"children":[
    {"type":"folder","name":"Reading","children":[
        {"type":"url","name":"One\nTitle","url":"https://EXAMPLE.test/a"},
        {"type":"url","name":"Duplicate","url":"https://example.test/a"},
        {"type":"url","name":"Internal","url":"ferrum://performance"}
    ]},
    {"type":"url","name":"Script","url":"javascript:noop"},
    {"type":"url","name":"User info","url":"https://name@example.test/"}
]},"other":{"children":[{"type":"url","name":"Two","url":"http://example.test/two"}]}}}"#;

fn chromium(root: &Path) {
    let dir = root.join(CHROME);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Bookmarks"), BOOKMARKS).unwrap();
    let db = Connection::open(dir.join("History")).unwrap();
    db.execute_batch(
        "CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER,
             last_visit_time INTEGER, hidden INTEGER);
         INSERT INTO urls VALUES
            (1,'https://example.test/a','First',3,13344473600000000,0),
            (2,'https://example.test/b','Second',2,13344560000000000,0),
            (3,'https://example.test/hidden','Hidden',5,13344560000000000,1),
            (4,'file:///local','Local',7,13344560000000000,0),
            (5,'https://name@example.test/','User',1,13344560000000000,0),
            (6,'https://example.test/' || char(0) || 'tail','Malformed',1,13344560000000000,0);",
    )
    .unwrap();
}

fn firefox(root: &Path) {
    let dir = root.join(FIREFOX);
    fs::create_dir_all(&dir).unwrap();
    let db = Connection::open(dir.join("places.sqlite")).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE moz_places(id INTEGER PRIMARY KEY,url TEXT,title TEXT,last_visit_date INTEGER,visit_count INTEGER,hidden INTEGER);
         CREATE TABLE moz_bookmarks(id INTEGER PRIMARY KEY,type INTEGER,fk INTEGER,parent INTEGER,position INTEGER,title TEXT);
         INSERT INTO moz_places VALUES
            (1,'https://example.test/a','First',1700000000000000,3,0),
            (2,'https://example.test/favourite','Favourite',NULL,0,0),
            (3,'about:home','Internal',1700086400000000,1,0);
         INSERT INTO moz_bookmarks VALUES
            (1,2,NULL,0,0,'Folder'),(2,1,2,1,0,NULL),(3,1,3,1,1,'Unsafe'),(4,3,NULL,1,2,'');"
    ).unwrap();
}

fn sources(root: &Path) -> Vec<Source> {
    discover(Some(root), Some(root))
}

#[test]
fn discovery_uses_known_roots_and_does_not_read_file_contents() {
    let root = tempfile::tempdir().unwrap();
    for folder in [
        CHROME,
        "Google/Chrome/User Data/Profile 2",
        "Microsoft/Edge/User Data/Default",
        "BraveSoftware/Brave-Browser/User Data/Default",
        "Packages/TheBrowserCompany.Arc_ttt1ap7aakyb4/LocalCache/Local/Arc/User Data/Default",
        "Chromium/User Data/Default",
        "Opera Software/Opera Stable",
        "Opera Software/Opera GX Stable/Default",
        "Vivaldi/User Data/Default",
        "Google/Chrome/User Data/Guest Profile",
        "unrelated/Default",
    ] {
        let path = root.path().join(folder);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("Bookmarks"), "invalid content").unwrap();
    }
    for folder in [FIREFOX, "zen/Profiles/synthetic"] {
        let path = root.path().join(folder);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("places.sqlite"), []).unwrap();
    }
    let list = sources(root.path());
    assert_eq!(list.len(), 11);
    assert_eq!(
        list.iter()
            .filter(|s| s.browser() == Browser::Chrome)
            .count(),
        2
    );
    for source in list {
        assert!(source.available().bookmarks);
        assert_eq!(source.available().history, source.browser().is_gecko());
        let none = source.read(Selection::default(), |_| panic!("unexpected progress"));
        assert!(none.bookmarks.is_none() && none.history.is_none());
    }
}

#[test]
fn selected_chromium_categories_are_independent_idempotent_and_read_only() {
    let root = tempfile::tempdir().unwrap();
    chromium(root.path());
    let source = sources(root.path()).pop().unwrap();
    let path = root.path().join(CHROME).join("History");
    let before = fs::read(&path).unwrap();
    let mut progress = Vec::new();
    let result = source.read(BOTH, |category| progress.push(category));
    assert_eq!(progress, [Category::Bookmarks, Category::History]);
    let result = result.merge(&[], &History::default());
    assert_eq!(result.bookmarks_report.added, 2);
    assert_eq!(result.bookmarks_report.skipped, 3);
    assert_eq!(result.bookmarks_report.duplicates, 1);
    assert_eq!(result.bookmarks[0].folder, "Reading");
    assert_eq!(result.bookmarks[0].title, "OneTitle");
    assert_eq!(result.history_report.added, 2);
    assert_eq!(result.history_report.skipped, 3);
    assert!(result.history[0].url.ends_with("/b"));
    assert_eq!(result.history[1].visits, 3);
    assert_eq!(result.history[0].time - result.history[1].time, DAY);
    assert!(result.history[1].time.abs_diff(1_700_000_000) <= 14 * 3600);
    let next = source
        .read(BOTH, |_| {})
        .merge(&result.bookmarks, &result.history);
    assert_eq!(next.bookmarks_report.added, 0);
    assert_eq!(next.history_report.duplicates, 2);
    assert!(Arc::ptr_eq(&result.history, &next.history));
    assert!(fs::read(path).unwrap() == before);
    assert!(fs::read_to_string(root.path().join(CHROME).join("Bookmarks")).unwrap() == BOOKMARKS);
}

#[test]
fn firefox_reads_only_the_requested_data_from_a_clean_wal_format_copy() {
    let root = tempfile::tempdir().unwrap();
    firefox(root.path());
    let source = sources(root.path()).pop().unwrap();
    let path = root.path().join(FIREFOX).join("places.sqlite");
    let bytes = fs::read(&path).unwrap();
    assert_eq!(bytes[18..20], [2, 2]);
    let selected = source.read(ONLY_HISTORY, |c| assert_eq!(c, Category::History));
    assert!(selected.bookmarks.is_none());
    let batch = selected.history.unwrap().unwrap();
    assert_eq!(batch.items.len(), 1);
    assert_eq!(batch.items[0].visits, 3);
    let result = source.read(BOTH, |_| {}).merge(&[], &History::default());
    assert_eq!(result.bookmarks_report.added, 1);
    assert_eq!(result.bookmarks_report.skipped, 1);
    assert_eq!(result.bookmarks[0].title, "Favourite");
    assert_eq!(result.bookmarks[0].folder, "Folder");
    assert!(fs::read(path).unwrap() == bytes);
    assert_eq!(fs::read_dir(root.path().join(FIREFOX)).unwrap().count(), 1);
}

#[test]
fn pending_journals_missing_categories_and_corrupt_files_are_distinct() {
    let root = tempfile::tempdir().unwrap();
    chromium(root.path());
    let source = sources(root.path()).pop().unwrap();
    let dir = root.path().join(CHROME);
    for suffix in ["History-wal", "History-journal"] {
        fs::write(dir.join(suffix), "pending").unwrap();
        let data = source.read(BOTH, |_| {});
        assert!(data.bookmarks.unwrap().is_ok());
        assert!(matches!(data.history, Some(Err(Issue::InUse))));
        assert_eq!(fs::read_to_string(dir.join(suffix)).unwrap(), "pending");
        fs::remove_file(dir.join(suffix)).unwrap();
    }
    fs::write(dir.join("History"), b"broken").unwrap();
    fs::remove_file(dir.join("Bookmarks")).unwrap();
    let merged = source.read(BOTH, |_| {}).merge(&[], &History::default());
    assert_eq!(
        merged.bookmarks_report.status,
        Status::Failed(Issue::Unavailable)
    );
    assert_eq!(
        merged.history_report.status,
        Status::Failed(Issue::InvalidData)
    );
    assert_eq!(merged.history_report.added, 0);
}

#[test]
fn unsupported_schema_and_live_writers_do_not_fall_back_to_another_file() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(CHROME);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("History");
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE unrelated(a TEXT);").unwrap();
    let source = sources(root.path()).pop().unwrap();
    #[cfg(windows)]
    {
        let data = source.read(ONLY_HISTORY, |_| {});
        assert!(matches!(data.history, Some(Err(Issue::InUse))));
    }
    drop(db);
    let data = source.read(BOTH, |_| {});
    assert!(matches!(data.history, Some(Err(Issue::Unsupported))));
    assert!(matches!(data.bookmarks, Some(Err(Issue::Unavailable))));
    assert!(matches!(
        source.file("Login Data", 2048),
        Err(Issue::Unavailable)
    ));
    assert!(matches!(source.file("History", 16), Err(Issue::TooLarge)));
}

#[test]
fn imported_records_never_displace_local_changes() {
    let root = tempfile::tempdir().unwrap();
    chromium(root.path());
    let source = sources(root.path()).pop().unwrap();
    let local = Bookmark {
        title: "Keep me".into(),
        url: "https://example.test/a".into(),
        folder: "Important".into(),
    };
    let list = vec![local; ferrum_core::bookmarks::MAX_BOOKMARKS];
    let history: History = vec![Arc::new(PageVisit {
        url: "https://example.test/a".into(),
        title: "A previous day".into(),
        time: 500,
        visits: 1,
    })]
    .into();
    let merged = source.read(BOTH, |_| {}).merge(&list, &history);
    assert_eq!(merged.bookmarks, list);
    assert!(merged.bookmarks_report.truncated);
    assert_eq!(merged.history.len(), 3);
    assert!(Arc::ptr_eq(&merged.history[2], &history[0]));
}
