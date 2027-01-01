//! Reads only the explicit local export selected by the user. CSV is a
//! plaintext interchange format. Never make a copy on disk or change the source.
use crate::{Error, Result};
use csv_core::{ReadRecordResult, Reader};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, Prefix};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};
use zeroize::{Zeroize, Zeroizing};

const MAX_EXPORT: u64 = 16 * 1024 * 1024;
const MAX_RECORD: usize = 64 * 1024;
const MAX_FIELDS: usize = 64;

fn open(path: &Path) -> Result<File> {
    let mut parts = path.components();
    if !path.is_absolute()
        || !matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        || path
            .extension()
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("csv"))
        || parts.any(|part| match part {
            Component::Normal(name) => name.as_encoded_bytes().contains(&b':'),
            Component::RootDir => false,
            _ => true,
        })
    {
        return Err(Error::UnsafeFile);
    }
    let mut prefix = std::path::PathBuf::new();
    for part in path.components() {
        prefix.push(part.as_os_str());
        if let Component::Normal(_) = part {
            let metadata = prefix.symlink_metadata().map_err(|_| Error::Storage)?;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(Error::UnsafeFile);
            }
        }
    }
    let file = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| Error::Storage)?;
    let info = file.metadata().map_err(|_| Error::Storage)?;
    if !info.is_file() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(Error::UnsafeFile);
    }
    Ok(file)
}

pub fn read(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let mut file = open(path)?;
    let length = file.metadata().map_err(|_| Error::Storage)?.len();
    if length > MAX_EXPORT {
        return Err(Error::Limit);
    }
    let mut bytes = Zeroizing::new(vec![0u8; length as usize]);
    file.read_exact(&mut bytes).map_err(|_| Error::Storage)?;
    Ok(bytes)
}

/// csv-core deliberately recovers from malformed quotes. For passwords the
/// best guess can be the wrong secret, so reject ambiguous input first.
fn validate(input: &[u8]) -> Result<()> {
    enum Field {
        Start,
        Bare,
        Quoted,
        Closed,
    }
    use Field::*;
    let mut field = Start;
    for &byte in input {
        field = match (field, byte) {
            (_, 0) => return Err(Error::InvalidCsv),
            (Start | Closed, b'"') => Quoted,
            (Quoted, b'"') => Closed,
            (Quoted, _) => Quoted,
            (_, b',' | b'\r' | b'\n') => Start,
            (Closed, _) | (Bare, b'"') => return Err(Error::InvalidCsv),
            _ => Bare,
        };
    }
    if matches!(field, Quoted) || std::str::from_utf8(input).is_err() {
        return Err(Error::InvalidCsv);
    }
    Ok(())
}

struct Header {
    count: usize,
    url: usize,
    user: usize,
    password: usize,
    realm: Option<usize>,
}

fn column(row: &[&str], name: &str) -> Result<Option<usize>> {
    let mut matches = row
        .iter()
        .enumerate()
        .filter_map(|(i, label)| label.trim().eq_ignore_ascii_case(name).then_some(i));
    let first = matches.next();
    if matches.next().is_some() {
        return Err(Error::InvalidCsv);
    }
    Ok(first)
}

impl Header {
    fn parse(row: &[&str]) -> Result<Self> {
        Ok(Self {
            count: row.len(),
            url: column(row, "url")?.ok_or(Error::InvalidCsv)?,
            user: column(row, "username")?.ok_or(Error::InvalidCsv)?,
            password: column(row, "password")?.ok_or(Error::InvalidCsv)?,
            realm: column(row, "httpRealm")?,
        })
    }
}

/// The callback sees only borrowed fields of the current zeroized row.
/// Returns the number of HTTP authentication entries that were omitted.
pub fn parse(
    input: &[u8],
    mut accept: impl FnMut(&str, &str, &str) -> Result<()>,
) -> Result<usize> {
    let mut input = input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input);
    validate(input)?;
    let mut header: Option<Header> = None;
    let mut skipped = 0;
    let mut reader = Reader::new();
    let mut record = Zeroizing::new(vec![0; MAX_RECORD]);
    let mut ends = [0; MAX_FIELDS];
    let (mut length, mut count) = (0, 0);
    loop {
        let (result, used, written, fields) =
            reader.read_record(input, &mut record[length..], &mut ends[count..]);
        input = &input[used..];
        length += written;
        count += fields;
        match result {
            ReadRecordResult::InputEmpty => continue,
            ReadRecordResult::End => break,
            ReadRecordResult::OutputFull | ReadRecordResult::OutputEndsFull => {
                return Err(Error::Limit);
            }
            ReadRecordResult::Record => {}
        }
        let mut row = [""; MAX_FIELDS];
        let mut start = 0;
        for (index, &end) in ends[..count].iter().enumerate() {
            row[index] = std::str::from_utf8(&record[start..end]).map_err(|_| Error::InvalidCsv)?;
            start = end;
        }
        if let Some(h) = &header {
            if count != h.count {
                return Err(Error::InvalidCsv);
            }
            if h.realm.is_some_and(|i| !row[i].is_empty()) {
                skipped += 1;
            } else {
                accept(row[h.url], row[h.user], row[h.password])?;
            }
        } else {
            header = Some(Header::parse(&row[..count])?);
        }
        record[..length].zeroize();
        (length, count) = (0, 0);
    }
    header.map(|_| skipped).ok_or(Error::InvalidCsv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bom_quotes_unicode_and_last_line_without_terminator() {
        let input = "\u{feff}name,url,username,password,note\r\n,https://example.test/a,\"x,y\",\"ü\"\"test\r\nx\",n\r\n,https://b.test,,two,";
        let mut rows = 0;
        parse(input.as_bytes(), |url, user, secret| {
            rows += 1;
            if rows == 1 {
                assert!(user == "x,y" && secret == "ü\"test\r\nx" && url.ends_with("/a"));
            } else {
                assert!(user.is_empty() && secret == "two");
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(rows, 2);
    }

    #[test]
    fn firefox_headers_are_named_and_http_auth_is_skipped() {
        let input = b"\"username\",\"password\",\"url\",\"httpRealm\"\nuser,one,https://a.test/,realm\nb,two,https://b.test/,";
        let skipped = parse(input, |url, user, secret| {
            assert!(url.ends_with("b.test/") && user == "b" && secret == "two");
            Ok(())
        })
        .unwrap();
        assert_eq!(skipped, 1);
    }

    #[test]
    fn ambiguous_columns_truncation_and_unsafe_paths_fail() {
        for input in [
            "",
            "url,username",
            "url,password,username,Password\n",
            "url,username,password\nurl,one",
            "url,username,password\nu,a,\"x",
            "url,username,password\nu,a,x\"y",
            "url,username,password\nu,a,\"x\"y",
        ] {
            assert_eq!(
                parse(input.as_bytes(), |_, _, _| Ok(())),
                Err(Error::InvalidCsv)
            );
        }
        for path in [
            r"..\file.csv",
            r"\\server\share\file.csv",
            r"C:\p.txt:stream.csv",
            r"C:\folder\passwords.json",
        ] {
            assert!(matches!(read(Path::new(path)), Err(Error::UnsafeFile)));
        }
    }
}
