//! One file with many files inside: a list with a hash for each of them, then all contents
//! one after another in blocks that Windows packed.
//!
//! The hash of a package was compared before it is opened. Everything is checked again
//! here, because unpacking writes files that will run.
use crate::crypto::{Sha256, hex, sha256, sha256_of, unhex};
use crate::damaged;
use crate::lzms::{BLOCK, MARGIN, Packer, Unpacker};
use crate::manifest::{Kind, Version};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const MAGIC: &[u8; 8] = b"FERRUMP1";
const MAX_INDEX: u32 = 1 << 20;
const MAX_FILES: usize = 2000;

/// Lists of the files of a version, kept beside them.
pub fn index_name(kind: Kind) -> &'static str {
    match kind {
        Kind::App => "app.index",
        Kind::Engine => "engine.index",
    }
}

/// What comes from CEF unchanged, besides everything in `locales`. Its starter does too, but
/// it has the name of the program that runs, so it stays with the app.
pub const ENGINE: [&str; 14] = [
    "chrome_elf.dll",
    "libcef.dll",
    "icudtl.dat",
    "v8_context_snapshot.bin",
    "resources.pak",
    "chrome_100_percent.pak",
    "chrome_200_percent.pak",
    "d3dcompiler_47.dll",
    "dxcompiler.dll",
    "vk_swiftshader.dll",
    "vk_swiftshader_icd.json",
    "vulkan-1.dll",
    "LICENSE.txt",
    "CREDITS.html",
];

pub fn is_engine(path: &str) -> bool {
    path.starts_with("locales/") || ENGINE.contains(&path)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    /// With `/` between folders.
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub kind: Kind,
    /// Of Ferrum or of Chromium.
    pub version: String,
    /// Sorted by path.
    pub files: Vec<Item>,
}

/// A relative path that means the same everywhere: no way out of the folder, no stream, no
/// device, nothing that Windows would quietly rename.
fn is_safe(path: &str) -> bool {
    let part = |part: &str| {
        let stem = part.split('.').next().unwrap_or_default();
        let stem = stem.to_ascii_lowercase();
        let device = matches!(
            stem.as_str(),
            "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
        ) || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit());
        !part.is_empty()
            && part.len() <= 80
            && !device
            && !part.starts_with('.')
            && !part.ends_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
    };
    path.len() <= 160 && path.split('/').count() <= 4 && path.split('/').all(part)
}

fn is_index(path: &str) -> bool {
    [Kind::App, Kind::Engine]
        .iter()
        .any(|k| path.eq_ignore_ascii_case(index_name(*k)))
}

impl Index {
    /// Hashes files of a folder.
    pub fn of(
        folder: &Path,
        kind: Kind,
        version: &str,
        mut paths: Vec<String>,
    ) -> io::Result<Self> {
        paths.sort_unstable();
        let mut files = Vec::with_capacity(paths.len());
        for path in paths {
            let (digest, size) = sha256_of(File::open(folder.join(&path))?)?;
            files.push(Item {
                path,
                size,
                sha256: hex(&digest),
            });
        }
        let index = Self {
            kind,
            version: version.into(),
            files,
        };
        index.check()?;
        Ok(index)
    }

    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > MAX_INDEX as usize {
            return Err(damaged("The list of files is too long"));
        }
        let index: Self = serde_json::from_slice(bytes)
            .map_err(|_| damaged("The list of files is unreadable"))?;
        index.check()?;
        Ok(index)
    }

    pub fn bytes(&self) -> io::Result<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }

    pub fn unpacked(&self) -> u64 {
        self.files.iter().fold(0, |n, f| n.saturating_add(f.size))
    }

    pub fn find(&self, path: &str) -> Option<&Item> {
        self.files.iter().find(|f| f.path == path)
    }

    fn check(&self) -> io::Result<()> {
        let mut seen = HashSet::new();
        let mut folders = HashSet::new();
        for file in &self.files {
            let path = file.path.to_ascii_lowercase();
            let parents = path.match_indices('/').map(|(at, _)| path[..at].to_owned());
            folders.extend(parents);
            if !is_safe(&path)
                || is_index(&path)
                || unhex::<32>(&file.sha256).is_none()
                || !seen.insert(path)
            {
                return Err(damaged("The list of files is not acceptable"));
            }
        }
        let version = match self.kind {
            Kind::App => Version::parse(&self.version).is_some(),
            Kind::Engine => {
                self.version.len() <= 40
                    && self
                        .version
                        .bytes()
                        .all(|b| b.is_ascii_digit() || b == b'.')
            }
        };
        let fits = version
            && (1..=MAX_FILES).contains(&self.files.len())
            && self.files.is_sorted_by(|a, b| a.path < b.path)
            && self.unpacked() <= self.kind.limits().1
            && folders.is_disjoint(&seen);
        fits.then_some(())
            .ok_or_else(|| damaged("The list of files is not acceptable"))
    }
}

/// The list of files of a version on the disk, and the hash of this list.
pub fn stored_index(folder: &Path, kind: Kind) -> io::Result<(Index, String)> {
    let mut bytes = Vec::new();
    File::open(folder.join(index_name(kind)))?
        .take(u64::from(MAX_INDEX) + 1)
        .read_to_end(&mut bytes)?;
    let index = Index::parse(&bytes)?;
    if index.kind != kind {
        return Err(damaged("The list of files is not acceptable"));
    }
    Ok((index, hex(&sha256(&bytes)?)))
}

/// Ends long work between two blocks.
fn go_on(stop: &AtomicBool) -> io::Result<()> {
    if stop.load(Ordering::Acquire) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(())
}

/// Whether every file of a list is still what it was.
pub fn verify(folder: &Path, index: &Index, stop: &AtomicBool) -> io::Result<()> {
    for item in &index.files {
        go_on(stop)?;
        let file = File::open(folder.join(&item.path))?;
        if file.metadata()?.len() != item.size {
            return Err(damaged("A file has another size"));
        }
        let (digest, size) = sha256_of(file)?;
        if size != item.size || hex(&digest) != item.sha256 {
            return Err(damaged("A file has other contents"));
        }
    }
    Ok(())
}

/// Makes a new file inside a folder that did not exist before.
fn create(folder: &Path, path: &str) -> io::Result<File> {
    let file = folder.join(path);
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    OpenOptions::new().write(true).create_new(true).open(file)
}

fn store_index(folder: &Path, kind: Kind, bytes: &[u8]) -> io::Result<()> {
    let mut file = create(folder, index_name(kind))?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Brings the files of a list from another folder on this disk. Links cost no space and no
/// time. Where the disk has none, or the files must be separate, they are copied.
pub fn transfer(
    from: &Path,
    to: &Path,
    index: &Index,
    link: bool,
    stop: &AtomicBool,
) -> io::Result<()> {
    for item in &index.files {
        go_on(stop)?;
        let (source, target) = (from.join(&item.path), to.join(&item.path));
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        if link && fs::hard_link(&source, &target).is_ok() {
            continue;
        }
        let mut out = create(to, &item.path)?;
        io::copy(&mut File::open(&source)?, &mut out)?;
        out.sync_all()?;
    }
    store_index(to, index.kind, &index.bytes()?)
}

/// Contents of several files as one stream.
struct Chain<'a> {
    folder: &'a Path,
    rest: std::slice::Iter<'a, Item>,
    now: Option<File>,
}

impl Read for Chain<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            if let Some(file) = &mut self.now {
                let n = file.read(buffer)?;
                if n > 0 {
                    return Ok(n);
                }
                self.now = None;
            }
            let Some(item) = self.rest.next() else {
                return Ok(0);
            };
            self.now = Some(File::open(self.folder.join(&item.path))?);
        }
    }
}

fn blocks(total: u64) -> impl Iterator<Item = usize> {
    let whole = total / BLOCK as u64;
    let rest = (total % BLOCK as u64) as usize;
    (0..whole).map(|_| BLOCK).chain((rest > 0).then_some(rest))
}

/// Writes a package.
pub fn pack(folder: &Path, index: &Index, mut out: impl Write) -> io::Result<()> {
    index.check()?;
    let list = index.bytes()?;
    out.write_all(MAGIC)?;
    out.write_all(&(list.len() as u32).to_le_bytes())?;
    out.write_all(&list)?;
    let mut contents = Chain {
        folder,
        rest: index.files.iter(),
        now: None,
    };
    let mut packer = Packer::new()?;
    let mut block = vec![0; BLOCK];
    for size in blocks(index.unpacked()) {
        contents.read_exact(&mut block[..size])?;
        let packed = packer.pack(&block[..size])?;
        out.write_all(&(packed.len() as u32).to_le_bytes())?;
        out.write_all(&packed)?;
    }
    if contents.read(&mut [0])? != 0 {
        return Err(damaged("A file changed while it was packed"));
    }
    out.flush()
}

fn number(from: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    from.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_index(from: &mut impl Read) -> io::Result<(Index, Vec<u8>)> {
    let mut magic = [0; 8];
    from.read_exact(&mut magic)?;
    let length = number(from)?;
    if &magic != MAGIC || length > MAX_INDEX {
        return Err(damaged("This is not a package"));
    }
    let mut list = vec![0; length as usize];
    from.read_exact(&mut list)?;
    Ok((Index::parse(&list)?, list))
}

/// The file that is written now, with what is still missing.
struct Target<'a> {
    item: &'a Item,
    file: File,
    hash: Sha256,
    missing: u64,
}

impl<'a> Target<'a> {
    fn new(folder: &Path, item: &'a Item) -> io::Result<Self> {
        Ok(Self {
            item,
            file: create(folder, &item.path)?,
            hash: Sha256::new()?,
            missing: item.size,
        })
    }

    fn finish(self) -> io::Result<()> {
        if hex(&self.hash.finish()?) != self.item.sha256 {
            return Err(damaged("A file has other contents"));
        }
        // The switch to this version must never reach the disk before its files.
        self.file.sync_all()
    }
}

/// Unpacks into a folder. `expected` is the signed hash of the list of files.
/// What was written before an error is worthless and belongs to the caller.
pub fn unpack(
    mut from: impl Read,
    kind: Kind,
    expected: &str,
    folder: &Path,
    stop: &AtomicBool,
) -> io::Result<Index> {
    let (index, list) = read_index(&mut from)?;
    if index.kind != kind || hex(&sha256(&list)?) != expected {
        return Err(damaged("This is another package"));
    }
    let mut unpacker = Unpacker::new()?;
    let mut block = vec![0; BLOCK.min(index.unpacked() as usize)];
    let mut packed = Vec::new();
    let mut items = index.files.iter();
    let mut target: Option<Target> = None;
    for size in blocks(index.unpacked()) {
        go_on(stop)?;
        let length = number(&mut from)? as usize;
        if length == 0 || length > size + MARGIN {
            return Err(damaged("A block has an impossible size"));
        }
        packed.resize(length, 0);
        from.read_exact(&mut packed)?;
        unpacker.unpack(&packed, &mut block[..size])?;
        let mut rest = &block[..size];
        while !rest.is_empty() {
            let mut now = match target.take() {
                Some(now) => now,
                None => Target::new(folder, items.next().ok_or_else(|| damaged("Too much"))?)?,
            };
            let part = rest
                .len()
                .min(usize::try_from(now.missing).unwrap_or(rest.len()));
            now.file.write_all(&rest[..part])?;
            now.hash.add(&rest[..part])?;
            now.missing -= part as u64;
            rest = &rest[part..];
            if now.missing == 0 {
                now.finish()?;
            } else {
                target = Some(now);
            }
        }
    }
    // Only empty files can be left.
    for item in items {
        Target::new(folder, item)?.finish()?;
    }
    if from.read(&mut [0])? != 0 {
        return Err(damaged("The package has something at its end"));
    }
    store_index(folder, kind, &list)?;
    Ok(index)
}

/// Every file below a folder, with `/` between folders. Links are refused.
pub fn files_in(folder: &Path) -> io::Result<Vec<String>> {
    let mut found = Vec::new();
    let mut open = vec![(PathBuf::from(folder), String::new())];
    while let Some((path, prefix)) = open.pop() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(|| damaged("A strange name"))?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                open.push((entry.path(), format!("{prefix}{name}/")));
            } else if kind.is_file() {
                found.push(format!("{prefix}{name}"));
            } else {
                return Err(damaged("A link among the files"));
            }
        }
    }
    found.sort_unstable();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    static GO: AtomicBool = AtomicBool::new(false);

    fn write(folder: &Path, path: &str, bytes: &[u8]) {
        let file = folder.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }

    fn sample(folder: &Path) -> Index {
        write(folder, "Ferrum.exe", b"program");
        write(folder, "empty.txt", b"");
        write(folder, "locales/en-US.pak", &vec![7; 300_000]);
        write(folder, "zero", b"");
        let noise: Vec<u8> = (0..200_000u32)
            .map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        write(folder, "noise.bin", &noise);
        Index::of(folder, Kind::App, "1.2.3", files_in(folder).unwrap()).unwrap()
    }

    fn packed(index: &Index, folder: &Path) -> (Vec<u8>, String) {
        let mut out = Vec::new();
        pack(folder, index, &mut out).unwrap();
        (out, hex(&sha256(&index.bytes().unwrap()).unwrap()))
    }

    /// A package with any list of files, as only somebody with a stolen key could make it.
    fn forged(list: &str, contents: &[u8]) -> (Vec<u8>, String) {
        let mut out = MAGIC.to_vec();
        out.extend((list.len() as u32).to_le_bytes());
        out.extend(list.as_bytes());
        for part in contents.chunks(BLOCK) {
            let packed = Packer::new().unwrap().pack(part).unwrap();
            out.extend((packed.len() as u32).to_le_bytes());
            out.extend(packed);
        }
        (out, hex(&sha256(list.as_bytes()).unwrap()))
    }

    #[test]
    fn a_package_brings_back_every_file() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        let index = sample(&from);
        let (bytes, hash) = packed(&index, &from);
        assert!(bytes.len() < 300_000);
        fs::create_dir(&to).unwrap();
        let found = unpack(&bytes[..], Kind::App, &hash, &to, &GO).unwrap();
        assert_eq!(found, index);
        for item in &index.files {
            let read = |folder: &Path| fs::read(folder.join(&item.path)).unwrap();
            assert_eq!(read(&from), read(&to), "{}", item.path);
        }
        assert_eq!(stored_index(&to, Kind::App).unwrap(), (index.clone(), hash));
        verify(&to, &index, &GO).unwrap();
        fs::write(to.join("Ferrum.exe"), b"Program").unwrap();
        assert!(verify(&to, &index, &GO).is_err());
    }

    /// More than one block, and files that cross from one into the next.
    #[test]
    fn large_files_cross_blocks() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        write(&from, "a", &vec![1; BLOCK - 5]);
        write(&from, "b", &vec![2; BLOCK + 10]);
        write(&from, "c", b"end");
        let index = Index::of(&from, Kind::Engine, "158.0.1", files_in(&from).unwrap()).unwrap();
        let (bytes, hash) = packed(&index, &from);
        fs::create_dir(&to).unwrap();
        unpack(&bytes[..], Kind::Engine, &hash, &to, &GO).unwrap();
        verify(&to, &index, &GO).unwrap();
    }

    #[test]
    fn damaged_packages_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let from = root.path().join("from");
        let index = sample(&from);
        let (bytes, hash) = packed(&index, &from);
        let mut n = 0;
        let mut refuse = |bytes: &[u8], kind, hash: &str| {
            n += 1;
            let to = root.path().join(format!("to{n}"));
            fs::create_dir(&to).unwrap();
            assert!(unpack(bytes, kind, hash, &to, &GO).is_err(), "case {n}");
            // Without its list no version is complete.
            assert!(stored_index(&to, Kind::App).is_err());
        };
        for cut in [0, 7, 11, 100, bytes.len() / 2, bytes.len() - 1] {
            refuse(&bytes[..cut], Kind::App, &hash);
        }
        refuse(&[&bytes[..], b"x"].concat(), Kind::App, &hash);
        refuse(&bytes, Kind::Engine, &hash);
        refuse(&bytes, Kind::App, &"0".repeat(64));
        for at in (0..bytes.len()).step_by(bytes.len() / 40) {
            let mut changed = bytes.clone();
            changed[at] ^= 0x10;
            refuse(&changed, Kind::App, &hash);
        }
        // A block that claims to be four gigabytes.
        let list = index.bytes().unwrap().len();
        let mut huge = bytes.clone();
        huge[12 + list..][..4].fill(0xff);
        refuse(&huge, Kind::App, &hash);
    }

    #[test]
    fn no_path_leaves_the_folder_or_means_something_else() {
        let root = tempfile::tempdir().unwrap();
        let inner = root.path().join("inner");
        let content = b"evil";
        let digest = hex(&sha256(content).unwrap());
        for (n, path) in [
            "../evil.exe",
            "..",
            "a/../../evil.exe",
            "/evil.exe",
            "\\\\evil.exe",
            "..\\\\evil.exe",
            "C:evil.exe",
            "C:/evil.exe",
            "a//b",
            "a/",
            "./a",
            "file:stream",
            "nul",
            "NUL.txt",
            "a/com1.dll",
            "trailing.",
            "space ",
            " a",
            "a\\u0000b",
            "\\u00e9",
            "a/b/c/d/e",
            ".hidden",
            "app.index",
            "ENGINE.INDEX",
            "",
        ]
        .into_iter()
        .enumerate()
        {
            let list = format!(
                "{{\"kind\":\"app\",\"version\":\"1.0.0\",\"files\":[{{\"path\":\"{path}\",\"size\":4,\"sha256\":\"{digest}\"}}]}}"
            );
            let (bytes, hash) = forged(&list, content);
            let to = inner.join(format!("{n}"));
            fs::create_dir_all(&to).unwrap();
            assert!(
                unpack(&bytes[..], Kind::App, &hash, &to, &GO).is_err(),
                "{path}"
            );
            assert_eq!(fs::read_dir(&to).unwrap().count(), 0, "{path}");
        }
        let list = format!(
            "{{\"kind\":\"app\",\"version\":\"1.0.0\",\"files\":[{{\"path\":\"good.exe\",\"size\":4,\"sha256\":\"{digest}\"}}]}}"
        );
        let (bytes, hash) = forged(&list, content);
        fs::create_dir_all(inner.join("good")).unwrap();
        unpack(&bytes[..], Kind::App, &hash, &inner.join("good"), &GO).unwrap();
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn lists_with_tricks_are_refused() {
        let item = |path: &str, size| Item {
            path: path.into(),
            size,
            sha256: "00".repeat(32),
        };
        let list = |version: &str, files| Index {
            kind: Kind::App,
            version: version.into(),
            files,
        };
        assert!(list("1.0.0", vec![item("a", 1)]).check().is_ok());
        for bad in [
            list("1.0.0", vec![]),
            list("1.0", vec![item("a", 1)]),
            list("1.0.0", vec![item("a", 1), item("a", 1)]),
            list("1.0.0", vec![item("A", 1), item("a", 1)]),
            list("1.0.0", vec![item("b", 1), item("a", 1)]),
            list("1.0.0", vec![item("a", 1), item("a/b", 1)]),
            list("1.0.0", vec![item("a", u64::MAX), item("b", u64::MAX)]),
            list("1.0.0", vec![item("a", 200 << 20)]),
            list(
                "1.0.0",
                (0..=MAX_FILES)
                    .map(|n| item(&format!("f{n:05}"), 1))
                    .collect(),
            ),
        ] {
            assert!(bad.check().is_err());
        }
    }

    #[test]
    fn work_ends_when_the_browser_does() {
        let root = tempfile::tempdir().unwrap();
        let from = root.path().join("from");
        let index = sample(&from);
        let (bytes, hash) = packed(&index, &from);
        let stopped = AtomicBool::new(true);
        let to = root.path().join("to");
        fs::create_dir(&to).unwrap();
        let end = unpack(&bytes[..], Kind::App, &hash, &to, &stopped).unwrap_err();
        assert_eq!(end.kind(), io::ErrorKind::Interrupted);
        assert!(verify(&from, &index, &stopped).is_err());
    }
}
