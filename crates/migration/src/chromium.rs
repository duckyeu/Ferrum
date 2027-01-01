//! Chromium bookmark JSON. Inspect only the declared bookmark roots. The
//! immediate parent maps to Ferrum's single folder field.
use crate::{Batch, Issue, Source};
use ferrum_contract::Bookmark;
use ferrum_core::bookmarks::{MAX_BOOKMARKS, clean_folder};
use ferrum_core::navigation::{WebUrl, clean_title};
use serde_json::Value;
use std::io::Read;

const MAX_JSON: u64 = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 32;

impl Batch<Bookmark> {
    pub(super) fn bookmark(&mut self, url: &str, title: &str, folder: &str) {
        let Some(url) = WebUrl::parse(url) else {
            self.skipped += 1;
            return;
        };
        if self.items.len() >= MAX_BOOKMARKS {
            self.truncated = true;
            return;
        }
        self.items.push(Bookmark {
            title: clean_title(title),
            folder: clean_folder(folder),
            url: url.into_string(),
        });
    }

    fn folder(&mut self, value: &Value, parent: &str, depth: usize) {
        let Some(children) = value.get("children").and_then(Value::as_array) else {
            self.skipped += 1;
            return;
        };
        if depth >= MAX_DEPTH {
            self.truncated |= !children.is_empty();
            return;
        }
        for child in children {
            if self.items.len() >= MAX_BOOKMARKS {
                self.truncated = true;
                break;
            }
            let name = child.get("name").and_then(Value::as_str).unwrap_or("");
            match child.get("type").and_then(Value::as_str) {
                Some("folder") => self.folder(child, name, depth + 1),
                Some("url") => {
                    let url = child.get("url").and_then(Value::as_str).unwrap_or("");
                    self.bookmark(url, name, parent);
                }
                _ => self.skipped += 1,
            }
        }
    }
}

pub(super) fn bookmarks(source: &Source) -> Result<Batch<Bookmark>, Issue> {
    let (mut file, length) = source.file("Bookmarks", MAX_JSON)?;
    let mut bytes = vec![0; length];
    file.read_exact(&mut bytes)
        .map_err(|_| Issue::Unavailable)?;
    drop(file);
    let json: Value = serde_json::from_slice(&bytes).map_err(|_| Issue::InvalidData)?;
    let roots = json
        .get("roots")
        .and_then(Value::as_object)
        .ok_or(Issue::Unsupported)?;
    let mut batch = Batch::default();
    let mut found = false;
    for key in ["bookmark_bar", "other", "synced"] {
        if let Some(value) = roots.get(key) {
            found = true;
            batch.folder(value, "", 0);
        }
    }
    found.then_some(batch).ok_or(Issue::Unsupported)
}
