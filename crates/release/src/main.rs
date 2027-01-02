//! Makes, signs and checks the files of a release. `tools/release.ps1` calls it, and
//! `docs/releasing.md` explains the steps. It never publishes anything.
#![cfg(windows)]

mod assets;
mod key;

use ferrum_update::crypto::{PublicKey, hex, parse_keys};
use ferrum_update::manifest::Manifest;
use key::Key;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use windows_sys::Win32::System::Console::*;

const USAGE: &str = "ferrum-release <command>
  keygen  --out FILE [--test]                     make a key pair, print the public half
  public  --key FILE                              print the public half and whether it is a test key
  backup  --key FILE --out FILE                   copy protected by a passphrase
  restore --from FILE --out FILE                  key file from such a copy
  index   --folder DIR --version V --engine V     write the lists of files
  make    --folder DIR --out DIR --key FILE [--key FILE] [--days N]
  renew   --assets DIR --key FILE [--key FILE] [--days N]
  verify  --assets DIR --scratch DIR [--key FILE]
make, renew and verify trust only the keys in crates/update/release-keys.txt. With a test
key they trust that key instead, and say so.";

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

/// Reads a line that does not appear on the screen.
fn passphrase(question: &str) -> io::Result<String> {
    eprint!("{question}: ");
    io::stderr().flush()?;
    let mut mode = 0;
    // SAFETY: The output is a live local. Without a console the call fails and nothing is
    // changed.
    let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    // SAFETY: As above.
    let is_console = unsafe { GetConsoleMode(input, &mut mode) } != 0;
    if is_console {
        // SAFETY: A console handle and a mode that it had, without the echo.
        unsafe { SetConsoleMode(input, mode & !ENABLE_ECHO_INPUT) };
    }
    let mut line = String::new();
    let result = io::stdin().lock().read_line(&mut line);
    if is_console {
        // SAFETY: The mode from before.
        unsafe { SetConsoleMode(input, mode) };
    }
    eprintln!();
    result?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

/// Opens the keys and decides who is trusted. The first one must be known to this browser. A
/// second one may be an old key that only installed copies still know. A test key never
/// stands beside a real one.
fn trust(files: &[String]) -> io::Result<(Vec<Key>, Vec<PublicKey>)> {
    let known = parse_keys(include_str!("../../update/release-keys.txt"))
        .ok_or_else(|| io::Error::other("release-keys.txt is damaged"))?;
    let keys = files
        .iter()
        .map(|file| Key::open(file.as_ref()))
        .collect::<io::Result<Vec<_>>>()?;
    if !keys.is_empty() && keys.iter().all(|k| k.test) {
        eprintln!("TEST KEY. No browser that was built for release accepts this.");
        let public = keys.iter().map(|k| k.private.public()).collect();
        return Ok((keys, public));
    }
    if keys.iter().any(|k| k.test) {
        return Err(io::Error::other("A test key beside a real one"));
    }
    if known.is_empty() {
        return Err(io::Error::other("release-keys.txt has no key yet"));
    }
    let first = keys.first().map(|k| k.private.public());
    if first.is_some_and(|k| !known.contains(&k)) {
        return Err(io::Error::other(
            "release-keys.txt does not have this key, so no browser would accept it",
        ));
    }
    Ok((keys, known))
}

fn signers(files: &[String]) -> io::Result<(Vec<Key>, Vec<PublicKey>)> {
    if !(1..=2).contains(&files.len()) {
        return Err(io::Error::other("One or two --key are needed"));
    }
    trust(files)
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
            println!("{}", hex(&Key::create(&out, test)?));
        }
        "public" => {
            let file = args.path("--key")?;
            args.end()?;
            let key = Key::open(&file)?;
            let name = if key.test { "test" } else { "real" };
            println!("{} {name}", hex(&key.private.public()));
        }
        "backup" => {
            let (file, out) = (args.path("--key")?, args.path("--out")?);
            args.end()?;
            let key = Key::open(&file)?;
            let first = passphrase("Passphrase, at least 16 characters")?;
            if first != passphrase("Once more")? {
                return Err(io::Error::other("The two differ"));
            }
            key.back_up(&out, first.as_bytes())?;
        }
        "restore" => {
            let (from, out) = (args.path("--from")?, args.path("--out")?);
            args.end()?;
            let phrase = passphrase("Passphrase")?;
            println!("{}", hex(&Key::restore(&from, phrase.as_bytes(), &out)?));
        }
        "index" => {
            let folder = args.path("--folder")?;
            let (version, engine) = (args.one("--version")?, args.one("--engine")?);
            args.end()?;
            assets::index(&folder, &version, &engine)?;
        }
        "make" => {
            let (folder, out) = (args.path("--folder")?, args.path("--out")?);
            let (files, days) = (args.all("--key")?, args.days()?);
            args.end()?;
            let (keys, _) = signers(&files)?;
            describe(&assets::make(&folder, &out, &keys, days)?);
        }
        "renew" => {
            let folder = args.path("--assets")?;
            let (files, days) = (args.all("--key")?, args.days()?);
            args.end()?;
            let (keys, trusted) = signers(&files)?;
            describe(&assets::renew(&folder, &trusted, &keys, days)?);
        }
        "verify" => {
            let (folder, scratch) = (args.path("--assets")?, args.path("--scratch")?);
            let files = args.all("--key")?;
            args.end()?;
            let (_, trusted) = trust(&files)?;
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
