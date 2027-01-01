//! Read a bounded, quiescent SQLite image into a read-only in-memory
//! connection. SQLite never opens the original path or its journal files.
use crate::{Batch, Issue, Source};
use ferrum_contract::{Bookmark, PageVisit};
use ferrum_core::bookmarks::MAX_BOOKMARKS;
use ferrum_core::history::MAX_HISTORY;
use ferrum_core::navigation::{WebUrl, clean_title};
use rusqlite::{Connection, config::DbConfig, limits::Limit};
use std::io::Read;

const MAX_DATABASE: u64 = 128 * 1024 * 1024;
const MAX_ADDRESS: usize = 2048;
const WINDOWS_EPOCH: i64 = 11_644_473_600;

fn damaged(_: rusqlite::Error) -> Issue {
    Issue::InvalidData
}

pub(super) fn open(source: &Source, name: &'static str) -> Result<Connection, Issue> {
    let (mut file, size) = source.file(name, MAX_DATABASE)?;
    let mut header = [0; 100];
    file.read_exact(&mut header)
        .map_err(|_| Issue::InvalidData)?;
    if &header[..16] != b"SQLite format 3\0" || !matches!(&header[18..20], [1, 1] | [2, 2]) {
        return Err(Issue::InvalidData);
    }
    let page_size = match u16::from_be_bytes([header[16], header[17]]) {
        1 => 65536,
        n if n >= 512 && n.is_power_of_two() => usize::from(n),
        _ => return Err(Issue::InvalidData),
    };
    if !size.is_multiple_of(page_size) {
        return Err(Issue::InvalidData);
    }
    // sqlite3_deserialize cannot read WAL format. Only change the in-memory
    // image, after ruling out pending journal pages under a write-denying handle.
    header[18..20].copy_from_slice(&[1, 1]);
    let mut db = Connection::open_in_memory().map_err(damaged)?;
    db.deserialize_read_exact("main", header.as_slice().chain(file), size, true)
        .map_err(damaged)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .map_err(damaged)?;
    for flag in [
        DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA,
        DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER,
        DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW,
        DbConfig::SQLITE_DBCONFIG_DQS_DML,
    ] {
        db.set_db_config(flag, false).map_err(damaged)?;
    }
    for (limit, value) in [
        (Limit::SQLITE_LIMIT_ATTACHED, 0),
        (Limit::SQLITE_LIMIT_COLUMN, 128),
        (Limit::SQLITE_LIMIT_EXPR_DEPTH, 64),
        (Limit::SQLITE_LIMIT_LENGTH, 2 * 1024 * 1024),
        (Limit::SQLITE_LIMIT_SQL_LENGTH, 8192),
        (Limit::SQLITE_LIMIT_VDBE_OP, 25_000),
    ] {
        db.set_limit(limit, value).map_err(damaged)?;
    }
    let mut remaining = 30_000u32;
    db.progress_handler(
        1_000,
        Some(move || {
            remaining = remaining.saturating_sub(1);
            remaining == 0
        }),
    )
    .map_err(damaged)?;
    db.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA query_only=ON;")
        .map_err(damaged)?;
    Ok(db)
}

pub(super) fn firefox_bookmarks(db: &Connection) -> Result<Batch<Bookmark>, Issue> {
    let mut statement = db.prepare(
        "SELECT CASE WHEN typeof(p.url)='text' AND length(cast(p.url AS blob))<=8192
                  AND instr(p.url,char(0))=0 THEN p.url END, substr(coalesce(nullif(b.title,''),p.title,''),1,1024),
                substr(coalesce(f.title,''),1,256)
         FROM moz_bookmarks b JOIN moz_places p ON p.id=b.fk
         LEFT JOIN moz_bookmarks f ON f.id=b.parent
         WHERE b.type=1 ORDER BY b.parent,b.position,b.id LIMIT ?1"
    ).map_err(|_| Issue::Unsupported)?;
    let mut rows = statement
        .query([MAX_BOOKMARKS as i64 + 1])
        .map_err(damaged)?;
    let mut batch = Batch::default();
    let mut count = 0;
    while let Some(row) = rows.next().map_err(damaged)? {
        count += 1;
        if count > MAX_BOOKMARKS {
            batch.truncated = true;
            break;
        }
        match (row.get_ref(0), row.get_ref(1), row.get_ref(2)) {
            (Ok(url), Ok(title), Ok(folder)) => {
                match (url.as_str(), title.as_str(), folder.as_str()) {
                    (Ok(url), Ok(title), Ok(folder)) => batch.bookmark(url, title, folder),
                    _ => batch.skipped += 1,
                }
            }
            _ => batch.skipped += 1,
        }
    }
    Ok(batch)
}

pub(super) fn chromium_history(db: &Connection) -> Result<Batch<PageVisit>, Issue> {
    history(db,
        "SELECT CASE WHEN typeof(url)='text' AND length(cast(url AS blob))<=2048
                  AND instr(url,char(0))=0 THEN url END, substr(coalesce(title,''),1,1024), last_visit_time, visit_count
         FROM urls WHERE hidden=0 AND visit_count>0 AND last_visit_time>0
         ORDER BY last_visit_time DESC, id DESC LIMIT ?1", WINDOWS_EPOCH)
}

pub(super) fn firefox_history(db: &Connection) -> Result<Batch<PageVisit>, Issue> {
    history(db,
        "SELECT CASE WHEN typeof(url)='text' AND length(cast(url AS blob))<=2048
                  AND instr(url,char(0))=0 THEN url END, substr(coalesce(title,''),1,1024), last_visit_date, visit_count
         FROM moz_places WHERE hidden=0 AND visit_count>0 AND last_visit_date>0
         ORDER BY last_visit_date DESC, id DESC LIMIT ?1", 0)
}

fn history(db: &Connection, sql: &'static str, epoch: i64) -> Result<Batch<PageVisit>, Issue> {
    let mut statement = db.prepare(sql).map_err(|_| Issue::Unsupported)?;
    let mut rows = statement.query([MAX_HISTORY as i64 + 1]).map_err(damaged)?;
    let mut batch = Batch::default();
    let mut count = 0;
    while let Some(row) = rows.next().map_err(damaged)? {
        count += 1;
        if count > MAX_HISTORY {
            batch.truncated = true;
            break;
        }
        if let Some(entry) = visit(row, epoch) {
            batch.items.push(entry);
        } else {
            batch.skipped += 1;
        }
    }
    Ok(batch)
}

fn visit(row: &rusqlite::Row<'_>, epoch: i64) -> Option<PageVisit> {
    let text = row.get_ref(0).ok()?.as_str().ok()?;
    if text.len() > MAX_ADDRESS {
        return None;
    }
    let url = WebUrl::parse(text)?.into_string();
    if url.len() > MAX_ADDRESS {
        return None;
    }
    let title = clean_title(row.get_ref(1).ok()?.as_str().ok()?);
    let seconds = row
        .get::<_, i64>(2)
        .ok()?
        .checked_div(1_000_000)?
        .checked_sub(epoch)?;
    let visits = row.get::<_, u32>(3).ok()?;
    // Accept only times that can fit Ferrum's calendar, up to 9999-12-31.
    if !(1..=253_402_300_799).contains(&seconds) || visits == 0 {
        return None;
    }
    Some(PageVisit {
        url: url.into(),
        title: title.into(),
        time: local_time(seconds)?,
        visits,
    })
}

#[cfg(windows)]
fn local_time(seconds: i64) -> Option<i64> {
    use ferrum_contract::{DAY, day_number};
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx,
    };
    let ticks = seconds
        .checked_add(WINDOWS_EPOCH)?
        .checked_mul(10_000_000)?;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: All inputs and outputs are live local values. A null zone uses
    // the machine time zone with the rules applicable to that visit's date.
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) == 0
        {
            return None;
        }
    }
    Some(
        day_number(local.wYear.into(), local.wMonth.into(), local.wDay.into()) * DAY
            + i64::from(local.wHour) * 3600
            + i64::from(local.wMinute) * 60
            + i64::from(local.wSecond),
    )
}

#[cfg(not(windows))]
fn local_time(seconds: i64) -> Option<i64> {
    Some(seconds)
}
