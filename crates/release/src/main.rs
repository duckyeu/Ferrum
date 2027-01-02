//! Makes, signs and checks the files of a release. `tools/release.ps1` calls it, and
//! `docs/releasing.md` explains the steps. It never publishes anything.
#![cfg(windows)]

mod assets;
mod key;

use ferrum_update::crypto::{PublicKey, hex, parse_keys};
use ferrum_update::manifest::Manifest;
use key::{Key, Passphrase, look};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use windows_sys::Win32::System::Console::*;

const USAGE: &str = "ferrum-release <command>
  keygen  --out FILE [--test]                     make a key pair, print the public half
  public  --key FILE                              print the public half and whether it is a test key
  backup  --key FILE --out FILE                   copy protected by a passphrase
  restore --from FILE --out FILE                  key file from such a copy
  index   --folder DIR --version V --engine V     write the lists of files
  make    --folder DIR --out DIR [--days N]       packages and manifest, not signed yet
  sign    --assets DIR --key FILE [--key FILE]    the last step, with what make left
  renew   --assets DIR --key FILE [--key FILE] [--days N]
  verify  --assets DIR --scratch DIR [--key FILE]
sign, renew and verify trust only the keys in crates/update/release-keys.txt. With a test key
they trust that key instead, and say so. A passphrase is only ever asked on the console.";

struct Arguments(Vec<String>);

impl Arguments {
    fn all(&mut self, name: &str) -> io::Result<Vec<String>> {
        let mut found = Vec::new();
        while let Some(at) = self.0.iter().position(|a| a == name) {
            if at + 1 >= self.0.len() {
                return Err(io::Error::other(format!("{name} needs a value")));
            }
            found.push(self.0.remove(at + 1));
            self.0.remove(at);
        }
        Ok(found)
    }

    fn one(&mut self, name: &str) -> io::Result<String> {
        let mut all = self.all(name)?;
        match all.pop() {
            Some(value) if all.is_empty() => Ok(value),
            _ => Err(io::Error::other(format!("{name} is needed once"))),
        }
    }

    fn path(&mut self, name: &str) -> io::Result<PathBuf> {
        self.one(name).map(PathBuf::from)
    }

    fn flag(&mut self, name: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|a| a != name);
        self.0.len() != before
    }

    fn days(&mut self) -> io::Result<u64> {
        match self.all("--days")?.pop() {
            None => Ok(90),
            Some(text) => text
                .parse()
                .ok()
                .filter(|days| (1..=400).contains(days))
                .ok_or_else(|| io::Error::other("--days must be from 1 to 400")),
        }
    }

    fn end(&self) -> io::Result<()> {
        match self.0.first() {
            None => Ok(()),
            Some(other) => Err(io::Error::other(format!("{other} is not known here"))),
        }
    }
}

/// Reads a line that does not appear on the screen. Only from a console: a passphrase that
/// comes from a file or another program could be read by others as well.
fn passphrase(question: &str) -> io::Result<Passphrase> {
    let mut mode = 0;
    // SAFETY: The output is a live local. Without a console the call fails and nothing is
    // changed.
    let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    // SAFETY: As above.
    if unsafe { GetConsoleMode(input, &mut mode) } == 0 {
        return Err(io::Error::other(
            "The passphrase has to be typed in a console",
        ));
    }
    eprint!("{question}: ");
    io::stderr().flush()?;
    // SAFETY: A console handle and a mode that it had, without the echo.
    if unsafe { SetConsoleMode(input, mode & !ENABLE_ECHO_INPUT) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut line = String::new();
    let result = io::stdin().lock().read_line(&mut line);
    // SAFETY: The mode from before.
    unsafe { SetConsoleMode(input, mode) };
    eprintln!();
    result?;
    line.truncate(line.trim_end_matches(['\r', '\n']).len());
    Ok(Passphrase::new(line.into_bytes()))
}

fn new_passphrase() -> io::Result<Passphrase> {
    let first = passphrase("New passphrase, at least 16 characters")?;
    if !first.is_same(&passphrase("Once more")?) {
        return Err(io::Error::other("The two differ"));
    }
    Ok(first)
}

fn open(file: &Path) -> io::Result<Key> {
    Key::open(file, &mut || {
        passphrase(&format!("Passphrase of {}", file.display()))
    })
}

/// Decides who is trusted. The first key must be known to this browser. A second one may be
/// an old key that only installed copies still know. A test key never stands beside a real
/// one. Opens nothing, so nobody is asked for a passphrase.
fn trust(files: &[String], known: Vec<PublicKey>) -> io::Result<Vec<PublicKey>> {
    let keys = files
        .iter()
        .map(|file| look(file.as_ref()))
        .collect::<io::Result<Vec<_>>>()?;
    if !keys.is_empty() && keys.iter().all(|k| k.test) {
        eprintln!("TEST KEY. No browser that was built for release accepts this.");
        return Ok(keys.iter().map(|k| k.public).collect());
    }
    if keys.iter().any(|k| k.test) {
        return Err(io::Error::other("A test key beside a real one"));
    }
    if known.is_empty() {
        return Err(io::Error::other("release-keys.txt has no key yet"));
    }
    if keys.first().is_some_and(|k| !known.contains(&k.public)) {
        return Err(io::Error::other(
            "release-keys.txt does not have this key, so no browser would accept it",
        ));
    }
    Ok(known)
}

fn known() -> io::Result<Vec<PublicKey>> {
    parse_keys(include_str!("../../update/release-keys.txt"))
        .ok_or_else(|| io::Error::other("release-keys.txt is damaged"))
}

fn signers(files: &[String]) -> io::Result<(Vec<Key>, Vec<PublicKey>)> {
    if !(1..=2).contains(&files.len()) {
        return Err(io::Error::other("One or two --key are needed"));
    }
    let trusted = trust(files, known()?)?;
    let keys = files.iter().map(|file| open(file.as_ref()));
    Ok((keys.collect::<io::Result<_>>()?, trusted))
}

/// Whoever releases during a change of keys has to see that both signed.
fn name_signers(keys: &[Key]) {
    println!("{} signature(s), from", keys.len());
    for key in keys {
        println!("  {}", hex(&key.private.public()));
    }
}

fn describe(manifest: &Manifest) {
    println!("version {} build {}", manifest.version, manifest.build);
    let days = (manifest.expires - manifest.released) / 86_400;
    println!("valid for {days} days");
    for package in &manifest.packages {
        println!(
            "{} {} bytes, {} unpacked",
            package.name, package.size, package.unpacked
        );
    }
}

fn run() -> io::Result<()> {
    let mut all: Vec<String> = std::env::args().skip(1).collect();
    if all.is_empty() {
        return Err(io::Error::other(USAGE));
    }
    let command = all.remove(0);
    let mut args = Arguments(all);
    match command.as_str() {
        "keygen" => {
            let (out, test) = (args.path("--out")?, args.flag("--test"));
            args.end()?;
            let phrase = if test { None } else { Some(new_passphrase()?) };
            println!("{}", hex(&Key::create(&out, phrase.as_ref())?));
        }
        "public" => {
            let file = args.path("--key")?;
            args.end()?;
            let key = look(&file)?;
            let name = if key.test { "test" } else { "real" };
            println!("{} {name}", hex(&key.public));
        }
        "backup" => {
            let (file, out) = (args.path("--key")?, args.path("--out")?);
            args.end()?;
            if look(&file)?.test {
                return Err(io::Error::other("Nobody needs a copy of a test key"));
            }
            // The passphrase may differ from that of the key file.
            let key = open(&file)?;
            key.back_up(&out, &new_passphrase()?)?;
        }
        "restore" => {
            let (from, out) = (args.path("--from")?, args.path("--out")?);
            args.end()?;
            let phrase = passphrase("Passphrase")?;
            println!("{}", hex(&Key::restore(&from, &phrase, &out)?));
        }
        "index" => {
            let folder = args.path("--folder")?;
            let (version, engine) = (args.one("--version")?, args.one("--engine")?);
            args.end()?;
            assets::index(&folder, &version, &engine)?;
        }
        "make" => {
            let (folder, out) = (args.path("--folder")?, args.path("--out")?);
            let days = args.days()?;
            args.end()?;
            describe(&assets::make(&folder, &out, days)?);
        }
        "sign" => {
            let folder = args.path("--assets")?;
            let files = args.all("--key")?;
            args.end()?;
            let (keys, _) = signers(&files)?;
            describe(&assets::sign(&folder, &keys)?);
            name_signers(&keys);
        }
        "renew" => {
            let folder = args.path("--assets")?;
            let (files, days) = (args.all("--key")?, args.days()?);
            args.end()?;
            let (keys, trusted) = signers(&files)?;
            describe(&assets::renew(&folder, &trusted, &keys, days)?);
            name_signers(&keys);
        }
        "verify" => {
            let (folder, scratch) = (args.path("--assets")?, args.path("--scratch")?);
            let files = args.all("--key")?;
            args.end()?;
            let trusted = trust(&files, known()?)?;
            describe(&assets::verify(&folder, &trusted, &scratch)?);
        }
        _ => return Err(io::Error::other(USAGE)),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_keys_are_trusted_and_test_keys_stand_alone() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str| folder.path().join(name).to_str().unwrap().to_owned();
        let phrase = Passphrase::new(b"correct horse battery".to_vec());
        let make = |name: &str, phrase| Key::create(file(name).as_ref(), phrase).unwrap();
        let (test, new) = (make("test", None), make("new", Some(&phrase)));
        let old = make("old", Some(&phrase));
        let ask = |names: &[&str], known: &[PublicKey]| {
            let files: Vec<String> = names.iter().map(|n| file(n)).collect();
            trust(&files, known.to_vec()).ok()
        };
        assert_eq!(ask(&["test"], &[new]), Some(vec![test]));
        assert_eq!(ask(&["new", "old"], &[new]), Some(vec![new]));
        assert_eq!(ask(&[], &[new]), Some(vec![new]));
        for (names, known) in [
            (&["old"][..], &[new][..]),
            (&["old", "new"], &[new]),
            (&["new"], &[]),
            (&["new", "test"], &[new]),
            (&["test", "new"], &[new]),
        ] {
            assert!(ask(names, known).is_none(), "{names:?}");
        }
        assert!(new != old);
    }

    /// Tests have no console, like a script that wants to pass the passphrase.
    #[test]
    fn a_passphrase_is_never_read_from_a_file() {
        use std::process::{Command, Stdio};
        if std::env::var_os("FERRUM_ASKS").is_some() {
            let refused = passphrase("?").is_err();
            std::process::exit(if refused { 40 } else { 41 });
        }
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("phrase");
        std::fs::write(&file, b"correct horse battery\n").unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::a_passphrase_is_never_read_from_a_file"])
            .env("FERRUM_ASKS", "1")
            .stdin(std::fs::File::open(file).unwrap())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(40));
    }
}
