//! One look for an update, from the question to the version that starts next. Every step
//! can fail or stop, and only the last one changes what starts.
use crate::crypto::{MAX_SIGNATURES, PublicKey, SIGNATURE};
use crate::fetch::{self, go_on};
use crate::install::{Installed, Staging, Work};
use crate::manifest::{Kind, MAX_BYTES, Manifest, Package, Verdict, Version};
use crate::source::Source;
use crate::{Problem, package};
use std::fs::{self, File};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Before a pair of files that do not belong together is fetched once more.
const WAIT: Duration = Duration::from_millis(100);
const AGAIN: u32 = if cfg!(test) { 1 } else { 30 };

pub struct Request<'a> {
    pub source: &'a Source,
    pub keys: &'a [PublicKey],
    /// Seconds since 1970.
    pub now: u64,
    pub stop: &'a AtomicBool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Bytes that arrived and all bytes that are needed.
    Downloading(String, u64, u64),
    /// Comparing and unpacking.
    Preparing(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Current,
    /// This version starts next.
    Ready(String),
}

fn download(
    installed: &Installed,
    request: &Request,
    version: Version,
    wanted: &[&Package],
    report: &mut dyn FnMut(Step),
) -> Result<Vec<PathBuf>, Problem> {
    let folder = installed.root.downloads();
    fs::create_dir_all(&folder)?;
    let names: Vec<String> = wanted
        .iter()
        .map(|p| format!("{}.part", p.sha256))
        .collect();
    // What belongs to another release will never be finished.
    for entry in fs::read_dir(&folder)?.flatten() {
        if !names.iter().any(|n| entry.file_name() == n.as_str()) {
            let _ = fs::remove_file(entry.path());
        }
    }
    let total = wanted.iter().map(|p| p.size).sum();
    let mut before = 0;
    let mut files = Vec::new();
    let mut shown = 0;
    report(Step::Downloading(version.to_string(), 0, total));
    for (package, name) in wanted.iter().zip(names) {
        let file = folder.join(name);
        let url = request.source.package(version, package);
        fetch::package(
            &request.source.allowed,
            &url,
            package,
            &file,
            request.stop,
            &mut |done| {
                // One message for each percent is enough.
                let percent = (before + done) * 100 / total;
                if percent != shown {
                    shown = percent;
                    report(Step::Downloading(version.to_string(), before + done, total));
                }
            },
        )?;
        before += package.size;
        files.push(file);
    }
    Ok(files)
}

fn unpack(
    staging: &Staging,
    package: &Package,
    file: &PathBuf,
    stop: &AtomicBool,
) -> Result<(), Problem> {
    let file = File::open(file)?;
    package::unpack(file, package.kind, &package.index, staging.folder(), stop)?;
    Ok(())
}

/// Looks for a newer release and prepares it. Blocks for as long as the network and the
/// disk need.
pub fn run(
    installed: &Installed,
    request: &Request,
    report: &mut dyn FnMut(Step),
) -> Result<Outcome, Problem> {
    let work = installed.root.work()?;
    let result = look(installed, request, &work, report);
    if !matches!(result, Err(Problem::Stopped)) {
        // A server with trouble is not asked more often than others.
        installed.root.change(|state| state.checked = request.now)?;
    }
    result
}

/// The manifest with its signature, which are two files.
fn announced(request: &Request) -> Result<Manifest, Problem> {
    let (source, stop) = (request.source, request.stop);
    let bytes = fetch::get(&source.allowed, &source.manifest(), MAX_BYTES, stop)?;
    let most = SIGNATURE * MAX_SIGNATURES;
    let signature = fetch::get(&source.allowed, &source.signature(), most, stop)?;
    Manifest::read(&bytes, &signature, request.keys)
}

fn look(
    installed: &Installed,
    request: &Request,
    work: &Work,
    report: &mut dyn FnMut(Step),
) -> Result<Outcome, Problem> {
    let root = &installed.root;
    let _ = root.tidy(work);
    let stop = request.stop;
    let manifest = match announced(request) {
        Err(Problem::Unsigned) => {
            // A release may have been published or renewed between the two files.
            for _ in 0..AGAIN {
                go_on(stop)?;
                std::thread::sleep(WAIT);
            }
            announced(request)?
        }
        other => other?,
    };
    let verdict = root.state()?;
    let verdict = manifest.judge(&verdict.standing(), request.now);
    // Also if it is refused: from now on nothing older is accepted.
    root.change(|state| state.highest = state.highest.max(manifest.build))?;
    let version = match verdict? {
        Verdict::New(version) => version,
        Verdict::Current if root.state()?.current != installed.entry => {
            return Ok(Outcome::Ready(manifest.version));
        }
        Verdict::Current => return Ok(Outcome::Current),
    };
    let (app, engine) = manifest
        .package(Kind::App)
        .zip(manifest.package(Kind::Engine))
        .ok_or(Problem::Unknown)?;
    let present = root.engine(&engine.index, stop);
    let wanted = match present {
        Some(_) => vec![app],
        None => vec![app, engine],
    };
    let files = download(installed, request, version, &wanted, report)?;
    report(Step::Preparing(manifest.version.clone()));
    let staging = root.stage(work)?;
    for (package, file) in wanted.iter().zip(&files) {
        unpack(&staging, package, file, stop)?;
    }
    if let Some((folder, index)) = present {
        package::transfer(&folder, staging.folder(), &index, true, stop)?;
    }
    staging.fits(&manifest)?;
    let entry = root.complete(staging, work)?;
    root.switch(entry, work)?;
    for file in files {
        let _ = fs::remove_file(file);
    }
    Ok(Outcome::Ready(manifest.version))
}

#[cfg(all(test, debug_assertions))]
mod tests;
