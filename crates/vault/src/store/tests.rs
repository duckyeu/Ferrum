use super::*;
use ferrum_core::profile::ProfileName;
use std::fs;

fn home(root: &Path) -> (Profile, Home) {
    let (profile, _) = Profile::open(root, &ProfileName::default()).unwrap();
    let home = Home::from_profile(&profile);
    (profile, home)
}

#[test]
fn encrypted_edit_delete_and_isolation_on_windows() {
    let root = tempfile::tempdir().unwrap();
    let (_profile, home) = home(root.path());
    let mut vault = home.open().unwrap();
    assert!(matches!(home.open(), Err(Error::InUse)));
    assert!(vault.entries().next().is_none());
    let marker = "throwaway-credential-to-test-serialization";
    let id = vault
        .put(None, "https://example.test/a", "test-user", marker)
        .unwrap();
    assert_eq!(
        vault.put(None, "https://example.test/b", "test-user", "another"),
        Err(Error::Duplicate)
    );
    let path = home.0.join(NAME);
    let sealed = fs::read(&path).unwrap();
    for needle in [marker, "example.test", "test-user"] {
        assert!(
            !sealed
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        );
    }
    drop(vault);
    let mut vault = home.open().unwrap();
    let record = &vault.db.records[0];
    vault
        .show(record, |value| assert!(value == marker))
        .unwrap();
    let mut swapped = record.clone();
    swapped.account.origin = "https://different.test".to_owned();
    assert!(
        vault
            .show(&swapped, |_| panic!("unexpected callback"))
            .is_err()
    );
    let (other, _) = Profile::open(root.path(), &ProfileName::parse("second").unwrap()).unwrap();
    let other = Home::from_profile(&other);
    fs::write(other.0.join(NAME), &sealed).unwrap();
    assert!(matches!(other.open(), Err(Error::Protection)));
    assert!(fs::read(other.0.join(NAME)).unwrap() == sealed);
    vault
        .put(Some(id), "https://example.test", "changed", "new")
        .unwrap();
    drop(vault);
    let mut vault = home.open().unwrap();
    assert!(vault.entries().next().unwrap().username == "changed");
    vault
        .show(&vault.db.records[0], |value| assert!(value == "new"))
        .unwrap();
    // Another name for the same account keeps the password, which is sealed again.
    vault.move_to(id, "https://moved.test", "renamed").unwrap();
    assert_eq!(vault.entries().next().unwrap().origin, "https://moved.test");
    vault
        .show(&vault.db.records[0], |value| assert!(value == "new"))
        .unwrap();
    vault.delete(id).unwrap();
    assert_eq!(vault.delete(id), Err(Error::Missing));
    drop(vault);
    let mut vault = home.open().unwrap();
    assert_eq!(vault.entries().len(), 0);
    assert_ne!(vault.put(None, "https://new.test", "", "a").unwrap(), id);
}

#[test]
fn import_is_atomic_skips_duplicates_and_never_overwrites() {
    let root = tempfile::tempdir().unwrap();
    let (_profile, home) = home(root.path());
    let mut vault = home.open().unwrap();
    vault.put(None, "https://a.test", "a", "initial").unwrap();
    let bytes = b"url,username,password\nhttps://a.test/,a,new\nhttps://b.test/,b,new\nhttp://c.test/,c,plain\nhttps://B.test/p,b,dup\nhttps://d.test/,d,\nhttps://b.test/again,b,new\n";
    assert_eq!(
        vault.import(bytes),
        Ok(ImportReport {
            added: 1,
            duplicates: 1,
            different: 2,
            skipped: 2
        })
    );
    vault
        .show(&vault.db.records[0], |value| assert!(value == "initial"))
        .unwrap();
    let before = fs::read(home.0.join(NAME)).unwrap();
    assert_eq!(
        vault.import(b"url,username,password\nhttps://d.test,d,x\ntruncated"),
        Err(Error::InvalidCsv)
    );
    assert_eq!(vault.entries().len(), 2);
    assert!(fs::read(home.0.join(NAME)).unwrap() == before);
    drop(vault);
    assert_eq!(home.open().unwrap().entries().len(), 2);
}

#[test]
fn public_operations_fail_closed_before_unsealing_or_touching_an_export() {
    let root = tempfile::tempdir().unwrap();
    let (_profile, home) = home(root.path());
    let mut vault = home.open().unwrap();
    let secret = || Secret::new("synthetic".into()).unwrap();
    let id = vault.put(None, "https://a.test", "a", "initial").unwrap();
    let before = fs::read(home.0.join(NAME)).unwrap();
    assert_eq!(
        vault.reveal(0, id, |_| panic!("unexpected reveal")),
        Err(Error::Denied)
    );
    assert_eq!(
        vault.add(0, "https://b.test", "b", secret()),
        Err(Error::Denied)
    );
    assert_eq!(
        vault.update(0, id, "https://a.test", "c", Some(secret())),
        Err(Error::Denied)
    );
    assert_eq!(
        vault.update(0, id, "https://a.test", "c", None),
        Err(Error::Denied)
    );
    assert_eq!(
        vault.copy(0, id, |_| panic!("unexpected copy")),
        Err(Error::Denied)
    );
    assert_eq!(vault.remove(0, id), Err(Error::Denied));
    assert_eq!(
        vault.import_csv(0, &root.path().join("missing.csv")),
        Err(Error::Denied)
    );
    assert!(fs::read(home.0.join(NAME)).unwrap() == before);
    drop(vault);
    fs::write(home.0.join(NAME), &before[..16]).unwrap();
    assert!(home.open().is_err());
    assert!(fs::read(home.0.join(NAME)).unwrap() == before[..16]);
}

#[test]
fn a_failed_replace_preserves_the_previous_index_and_live_state() {
    let root = tempfile::tempdir().unwrap();
    let (_profile, home) = home(root.path());
    let mut vault = home.open().unwrap();
    let id = vault.put(None, "https://a.test", "a", "initial").unwrap();
    let file = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(home.0.join(NAME))
        .unwrap();
    assert_eq!(vault.delete(id), Err(Error::Storage));
    assert_eq!(vault.entries().len(), 1);
    drop(file);
    drop(vault);
    assert_eq!(home.open().unwrap().entries().len(), 1);
}
