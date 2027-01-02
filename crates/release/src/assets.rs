//! The files of a release: two packages, the manifest and its signature.
use crate::key::Key;
use ferrum_update::crypto::{PublicKey, hex, sha256_of};
use ferrum_update::manifest::{
    FILE, Kind, MAX_BYTES, Manifest, Package, SCHEMA, SIGNATURE_FILE, Standing, Verdict, Version,
};
use ferrum_update::package::{self, Index, files_in, index_name, stored_index};
use ferrum_update::{CHANNEL, PLATFORM, PRODUCT, now};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;

const KINDS: [Kind; 2] = [Kind::App, Kind::Engine];
const DAY: u64 = 24 * 3600;
static GO: AtomicBool = AtomicBool::new(false);

/// What comes from CEF unchanged. `Ferrum.exe` does too, but it carries the name of the
/// program that runs, so it stays with the app.
fn is_engine(path: &str) -> bool {
    path.starts_with("locales/")
        || matches!(
            path,
            "chrome_elf.dll"
                | "libcef.dll"
                | "icudtl.dat"
                | "v8_context_snapshot.bin"
                | "resources.pak"
                | "chrome_100_percent.pak"
                | "chrome_200_percent.pak"
                | "d3dcompiler_47.dll"
                | "dxcompiler.dll"
                | "vk_swiftshader.dll"
                | "vk_swiftshader_icd.json"
                | "vulkan-1.dll"
                | "LICENSE.txt"
                | "CREDITS.html"
        )
}

fn refuse(text: impl Into<String>) -> io::Error {
    io::Error::other(text.into())
}

/// Writes the two lists of files into a folder that is ready to run.
pub fn index(folder: &Path, version: &str, engine: &str) -> io::Result<()> {
    Version::parse(version).ok_or_else(|| refuse("The version must be three numbers"))?;
    let (ours, chromium): (Vec<_>, Vec<_>) = files_in(folder)?
        .into_iter()
        .filter(|path| KINDS.iter().all(|k| path != index_name(*k)))
        .partition(|path| !is_engine(path));
    for (kind, version, files) in [
        (Kind::App, version, ours),
        (Kind::Engine, engine, chromium),
    ] {
        let list = Index::of(folder, kind, version, files)?.bytes()?;
        fs::write(folder.join(index_name(kind)), list)?;
    }
    Ok(())
}

fn pack(folder: &Path, kind: Kind, out: &Path) -> io::Result<Package> {
    let (index, list) = stored_index(folder, kind)?;
    // The folder may have changed since its lists were written.
    package::verify(folder, &index, &GO)?;
    let passing = out.join(format!("{}.part", kind.name()));
    let mut file = BufWriter::new(File::create(&passing)?);
    package::pack(folder, &index, &mut file)?;
    file.flush()?;
    file.get_ref().sync_all()?;
    drop(file);
    let (digest, size) = sha256_of(File::open(&passing)?)?;
    let sha256 = hex(&digest);
    let name = Package::file_name(kind, &sha256);
    fs::rename(passing, out.join(&name))?;
    Ok(Package {
        kind,
        name,
        size,
        sha256,
        unpacked: index.unpacked(),
        index: list,
    })
}

/// Everything in a folder must be in one of its lists, so nothing is left out by mistake.
fn check_complete(folder: &Path) -> io::Result<()> {
    let lists = [
        stored_index(folder, Kind::App)?.0,
        stored_index(folder, Kind::Engine)?.0,
    ];
    for path in files_in(folder)? {
        let listed = lists.iter().any(|l| l.find(&path).is_some());
        if !listed && KINDS.iter().all(|k| path != index_name(*k)) {
            return Err(refuse(format!("{path} is in no list")));
        }
    }
    Ok(())
}

fn sign(manifest: &Manifest, keys: &[Key], out: &Path) -> io::Result<()> {
    let text = serde_json::to_vec_pretty(manifest)?;
    if manifest.check().is_none() || text.len() > MAX_BYTES {
        return Err(refuse("No browser would accept this manifest"));
    }
    let mut signatures = Vec::new();
    for key in keys {
        signatures.extend(key.private.sign(&text)?);
    }
    fs::write(out.join(FILE), text)?;
    fs::write(out.join(SIGNATURE_FILE), signatures)
}

pub fn make(folder: &Path, out: &Path, keys: &[Key], days: u64) -> io::Result<Manifest> {
    check_complete(folder)?;
    let version = stored_index(folder, Kind::App)?.0.version;
    let build = Version::parse(&version).map_or(0, Version::build);
    fs::create_dir_all(out)?;
    if fs::read_dir(out)?.next().is_some() {
        return Err(refuse("The folder for the release is not empty"));
    }
    let packages = KINDS
        .into_iter()
        .map(|kind| pack(folder, kind, out))
        .collect::<io::Result<_>>()?;
    let released = now();
    let manifest = Manifest {
        schema: SCHEMA,
        product: PRODUCT.into(),
        channel: CHANNEL.into(),
        platform: PLATFORM.into(),
        build,
        version,
        released,
        expires: released + days * DAY,
        packages,
    };
    sign(&manifest, keys, out)?;
    Ok(manifest)
}

fn read(assets: &Path, trusted: &[PublicKey]) -> io::Result<Manifest> {
    let bytes = fs::read(assets.join(FILE))?;
    let signatures = fs::read(assets.join(SIGNATURE_FILE))?;
    Manifest::read(&bytes, &signatures, trusted).map_err(|p| refuse(p.text()))
}

/// The same release with a later end. Packages stay as they are.
pub fn renew(
    assets: &Path,
    trusted: &[PublicKey],
    keys: &[Key],
    days: u64,
) -> io::Result<Manifest> {
    let mut manifest = read(assets, trusted)?;
    manifest.released = now();
    manifest.expires = manifest.released + days * DAY;
    sign(&manifest, keys, assets)?;
    Ok(manifest)
}

/// Does what a browser does with a release, in a folder that is deleted afterwards.
pub fn verify(assets: &Path, trusted: &[PublicKey], scratch: &Path) -> io::Result<Manifest> {
    let manifest = read(assets, trusted)?;
    match manifest.judge(&Standing::default(), now()) {
        Ok(Verdict::New(_)) => {}
        Ok(Verdict::Current) => return Err(refuse("This is no new version")),
        Err(problem) => return Err(refuse(problem.text())),
    }
    fs::create_dir(scratch)?;
    let result = manifest.packages.iter().try_for_each(|package| {
        let file = assets.join(&package.name);
        let (digest, size) = sha256_of(File::open(&file)?)?;
        if size != package.size || hex(&digest) != package.sha256 {
            return Err(refuse(format!("{} was changed", package.name)));
        }
        let index = package::unpack(
            File::open(&file)?,
            package.kind,
            &package.index,
            scratch,
            &GO,
        )?;
        let same = index.unpacked() == package.unpacked
            && (package.kind != Kind::App || index.version == manifest.version);
        same.then_some(())
            .ok_or_else(|| refuse("The package does not fit the manifest"))
    });
    let result = result.and_then(|()| {
        ferrum_update::setup::is_unpacked(scratch)
            .then_some(())
            .ok_or_else(|| refuse("The packages do not make a complete browser"))
    });
    fs::remove_dir_all(scratch)?;
    result.map(|()| manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_update::install::LAUNCHER;

    fn folder(at: &Path) {
        for (path, text) in [
            ("Ferrum.exe", "bootstrap"),
            ("ferrum.dll", "ours"),
            (LAUNCHER, "launcher"),
            ("licenses/one-1.0.0+x/LICENSE", "text"),
            ("libcef.dll", "chromium"),
            ("locales/de.pak", "words"),
        ] {
            let file = at.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
    }

    #[test]
    fn a_release_is_made_checked_and_renewed() {
        let temp = tempfile::tempdir().unwrap();
        let at = |name: &str| temp.path().join(name);
        folder(&at("app"));
        index(&at("app"), "0.2.0", "1.2.3").unwrap();
        Key::create(&at("key"), true).unwrap();
        Key::create(&at("other"), true).unwrap();
        let keys = [Key::open(&at("key")).unwrap()];
        let trusted = [keys[0].private.public()];
        let made = make(&at("app"), &at("out"), &keys, 90).unwrap();
        assert_eq!(verify(&at("out"), &trusted, &at("v")).unwrap(), made);
        assert!(!at("v").exists());
        let stranger = [Key::open(&at("other")).unwrap().private.public()];
        assert!(verify(&at("out"), &stranger, &at("v")).is_err());
        let renewed = renew(&at("out"), &trusted, &keys, 200).unwrap();
        assert!(renewed.expires > made.expires && renewed.packages == made.packages);
        assert!(renew(&at("out"), &trusted, &keys, 1000).is_err(), "years");
        assert!(make(&at("app"), &at("out"), &keys, 90).is_err(), "not empty");
        let package = at("out").join(&made.packages[0].name);
        let mut bytes = fs::read(&package).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(package, bytes).unwrap();
        assert!(verify(&at("out"), &trusted, &at("v")).is_err());
    }

    #[test]
    fn a_folder_that_changed_after_its_lists_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let at = |name: &str| temp.path().join(name);
        folder(&at("app"));
        index(&at("app"), "0.2.0", "1.2.3").unwrap();
        Key::create(&at("key"), true).unwrap();
        let keys = [Key::open(&at("key")).unwrap()];
        fs::write(at("app").join("extra.pdb"), "x").unwrap();
        assert!(make(&at("app"), &at("one"), &keys, 90).is_err());
        fs::remove_file(at("app").join("extra.pdb")).unwrap();
        fs::write(at("app").join("ferrum.dll"), "else").unwrap();
        assert!(make(&at("app"), &at("two"), &keys, 90).is_err());
    }
}
