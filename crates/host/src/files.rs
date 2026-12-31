//! Bookmark files the user picks in the dialogs of Windows. Dialog, reading and writing
//! run on a thread of their own, so pages and tabs go on meanwhile.
use crate::events::{Event, Events};
use ferrum_contract::Bookmark;
use ferrum_core::bookmarks::{self, Import, MAX_FILE};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::core::w;

static OPEN: AtomicBool = AtomicBool::new(false);

/// What came of a file. Nothing at all when the user cancelled.
pub enum Outcome {
    Imported(io::Result<Import>),
    Exported(io::Result<usize>),
}

fn pick(owner: isize, save: bool) -> Option<PathBuf> {
    let mut path = [0u16; 4096];
    if save {
        for (to, from) in path.iter_mut().zip("bookmarks.html".encode_utf16()) {
            *to = from;
        }
    }
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as HWND,
        lpstrFilter: w!("Bookmark files\0*.html;*.htm\0All files\0*.*\0"),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrTitle: if save {
            w!("Export bookmarks")
        } else {
            w!("Import bookmarks")
        },
        lpstrDefExt: if save { w!("html") } else { null() },
        Flags: OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_DONTADDTORECENT
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    // SAFETY: Every pointer refers to a literal or to the live buffer, whose length is
    // given. The dialog keeps its owner disabled until it returns.
    let chosen = unsafe {
        if save {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        }
    } != 0;
    let length = path.iter().position(|&c| c == 0).unwrap_or(path.len());
    chosen.then(|| OsString::from_wide(&path[..length]).into())
}

fn read(path: &Path) -> io::Result<Import> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(ErrorKind::FileTooLarge.into());
    }
    Ok(bookmarks::parse(&String::from_utf8_lossy(&bytes)))
}

fn ask(owner: isize, bus: Events, save: Option<Arc<[Bookmark]>>) {
    if OPEN.swap(true, Ordering::AcqRel) {
        return;
    }
    let started = std::thread::Builder::new()
        .name("bookmark-file".into())
        .spawn(move || {
            let path = pick(owner, save.is_some());
            OPEN.store(false, Ordering::Release);
            let Some(path) = path else { return };
            let outcome = match save {
                Some(list) => {
                    let text = bookmarks::to_html(&list);
                    Outcome::Exported(fs::write(path, text).map(|()| list.len()))
                }
                None => Outcome::Imported(read(&path)),
            };
            bus.send(Event::Files(outcome));
        });
    if started.is_err() {
        OPEN.store(false, Ordering::Release);
    }
}

pub fn import(owner: isize, bus: Events) {
    ask(owner, bus, None);
}

pub fn export(owner: isize, bus: Events, list: Arc<[Bookmark]>) {
    ask(owner, bus, Some(list));
}
