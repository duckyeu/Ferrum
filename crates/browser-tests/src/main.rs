//! End-to-end tests. Every case runs in a process of its own on a desktop of its own,
//! with a fresh profile and a local web server. Nothing appears on the desktop of the
//! person running them, and nothing leaves the machine.
//!
//! `cargo run -p browser-tests -- [--release] [--exe <path>] [--keep] [case...]`
//! `cargo run -p browser-tests -- --measure [--release] [start|pages...]`
#![cfg(windows)]
mod browser;
mod cases;
mod desktop;
mod measure;
mod process;
mod site;
mod sound;
mod uia;

use browser::Browser;
use site::Site;
use std::collections::VecDeque;
use std::os::windows::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Browsers are heavy. More at once would make their timing unreliable.
const MAX_PARALLEL: usize = 3;
const LIMIT: Duration = Duration::from_secs(180);

pub type Case = (&'static str, fn(&Test));

/// What a case works with.
pub struct Test {
    pub root: PathBuf,
    pub exe: PathBuf,
    pub site: Site,
    keep: bool,
}

impl Test {
    pub fn browser(&self, arguments: &[&str]) -> Browser {
        Browser::start(self, arguments)
    }

    /// Ferrum with folders of its own, so nothing touches the profile of this user.
    pub fn command(&self, arguments: &[&str]) -> Command {
        const NO_WINDOW: u32 = 0x0800_0000;
        let temp = self.root.join("temp");
        let mut command = Command::new(&self.exe);
        command
            .args(arguments)
            .current_dir(self.exe.parent().unwrap_or(Path::new(".")))
            .env("LOCALAPPDATA", &self.root)
            .env("APPDATA", self.root.join("roaming"))
            .env("TEMP", &temp)
            .env("TMP", &temp)
            .env("FERRUM_TEST_DOWNLOADS", self.downloads())
            // Windows Hello must never ask whoever runs the tests. Release browsers do
            // not know this, so no case confirms anything in them.
            .env("FERRUM_TEST_VERIFIER", "cancel")
            .creation_flags(NO_WINDOW);
        command
    }

    pub fn downloads(&self) -> PathBuf {
        self.root.join("downloads")
    }

    /// Release browsers only know the Downloads folder of the user, which tests must
    /// not touch.
    pub fn can_download(&self) -> bool {
        let debug = self.is_debug();
        if !debug {
            self.note("not tested: only debug builds can save to a folder of the test");
        }
        debug
    }

    /// A browser that lets pages rest after so many milliseconds: freezing, closing.
    /// Its camera and microphone are made up by Chromium.
    /// Release browsers only know the deadlines that people can choose.
    pub fn resting(&self, deadlines: &str) -> Option<Browser> {
        if !self.is_debug() {
            self.note("not tested: only debug builds have short deadlines");
            return None;
        }
        let mut command = self.command(&["--profile", "test"]);
        command.env("FERRUM_TEST_REST", deadlines);
        command.env("FERRUM_TEST_CAMERA", "1");
        Some(Browser::launch(command))
    }

    /// A browser where Windows always gives this answer to the question who is there:
    /// `allow`, `cancel` or `missing`.
    pub fn verified(&self, answer: &str) -> Option<Browser> {
        if !self.is_debug() {
            self.note("not tested: release builds always ask with Windows Hello");
            return None;
        }
        let mut command = self.command(&["--profile", "test"]);
        command.env("FERRUM_TEST_VERIFIER", answer);
        Some(Browser::launch(command))
    }

    pub fn is_debug(&self) -> bool {
        self.exe.parent().is_some_and(|dir| dir.ends_with("debug"))
    }

    /// The saved state of a profile.
    pub fn state(&self, profile: &str) -> Option<serde_json::Value> {
        let path = format!("Ferrum/Profiles/{profile}/state.json");
        serde_json::from_slice(&std::fs::read(self.root.join(path)).ok()?).ok()
    }

    /// The addresses in the history file of a profile, oldest first.
    pub fn visited(&self, profile: &str) -> Vec<String> {
        let path = format!("Ferrum/Profiles/{profile}/history.log");
        let text = std::fs::read_to_string(self.root.join(path)).unwrap_or_default();
        text.lines()
            .skip(1)
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter_map(|line| line[2].as_str().map(str::to_owned))
            .collect()
    }

    pub fn note(&self, text: &str) {
        println!("{text}");
    }

    /// A picture for people, only kept on request.
    pub fn picture(&self, browser: &Browser, name: &str) {
        if self.keep {
            std::thread::sleep(Duration::from_millis(250));
            browser.capture(&self.root, name);
        }
    }
}

struct Options {
    exe: PathBuf,
    keep: bool,
    measure: bool,
    wanted: Vec<String>,
}

impl Options {
    fn cases(&self) -> &'static [Case] {
        if self.measure {
            measure::ALL
        } else {
            cases::ALL
        }
    }
}

fn target() -> PathBuf {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    target.canonicalize().map_or(target, |path| plain(&path))
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, name, root, exe, keep] = &arguments[..]
        && flag == "--worker"
    {
        return work(name, root.into(), exe.into(), keep == "keep");
    }
    let mut options = Options {
        exe: PathBuf::new(),
        keep: false,
        measure: false,
        wanted: Vec::new(),
    };
    let mut mode = "debug";
    let mut rest = arguments.into_iter();
    while let Some(argument) = rest.next() {
        match argument.as_str() {
            "--release" => mode = "release",
            "--measure" => options.measure = true,
            "--keep" => options.keep = true,
            "--exe" => options.exe = rest.next().unwrap_or_default().into(),
            _ => options.wanted.push(argument),
        }
    }
    if options.exe.as_os_str().is_empty() {
        options.exe = target().join(mode).join("Ferrum.exe");
    }
    let Ok(exe) = options.exe.canonicalize() else {
        eprintln!("There is no browser at {}.", options.exe.display());
        return ExitCode::FAILURE;
    };
    options.exe = plain(&exe);
    run(&options)
}

/// Without the `\\?\` prefix, which some programs do not accept as a directory.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

fn run(options: &Options) -> ExitCode {
    let chosen: VecDeque<&Case> = options
        .cases()
        .iter()
        .filter(|(name, _)| {
            options.wanted.is_empty() || options.wanted.iter().any(|w| name.contains(w.as_str()))
        })
        .collect();
    if chosen.is_empty() {
        eprintln!("No case matches.");
        return ExitCode::FAILURE;
    }
    let total = chosen.len();
    let queue = Mutex::new(chosen);
    let failed = Mutex::new(Vec::new());
    let workers = std::env::var("FERRUM_TEST_JOBS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, MAX_PARALLEL);
    // Measurements would disturb each other.
    let workers = if options.measure { 1 } else { workers };
    std::thread::scope(|scope| {
        for _ in 0..workers.min(total) {
            scope.spawn(|| {
                loop {
                    let Some((name, _)) = queue.lock().unwrap().pop_front() else {
                        return;
                    };
                    if !supervise(name, options) {
                        failed.lock().unwrap().push(*name);
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    println!("{} of {total} passed", total - failed.len());
    if failed.is_empty() {
        ExitCode::SUCCESS
    } else {
        println!("failed: {}", failed.join(", "));
        ExitCode::FAILURE
    }
}

fn supervise(name: &str, options: &Options) -> bool {
    let start = Instant::now();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let unique = format!("{name}-{}-{nonce:x}", std::process::id());
    let root = target().join("browser-tests").join(&unique);
    let attempt = || -> windows::core::Result<Option<u32>> {
        std::fs::create_dir_all(target().join("browser-tests"))?;
        std::fs::create_dir(&root)?;
        std::fs::create_dir(root.join("temp"))?;
        std::fs::create_dir(root.join("roaming"))?;
        let root = plain(&root.canonicalize()?);
        let desktop = desktop::Desktop::create(&format!("FerrumTest-{unique}"))?;
        let worker = desktop.start(
            &std::env::current_exe()?,
            &[
                "--worker",
                name,
                &root.to_string_lossy(),
                &options.exe.to_string_lossy(),
                if options.keep { "keep" } else { "discard" },
            ],
            &root.join("log.txt"),
        )?;
        Ok(worker.wait(LIMIT))
    };
    let code = attempt();
    let passed = matches!(code, Ok(Some(0)));
    let log = std::fs::read_to_string(root.join("log.txt")).unwrap_or_default();
    let verdict = match code {
        Ok(Some(0)) => "passed".into(),
        Ok(Some(_)) => "FAILED".into(),
        Ok(None) => format!("FAILED: no result after {} seconds", LIMIT.as_secs()),
        Err(e) => format!("FAILED to start: {}", e.message()),
    };
    let mut report = format!(
        "{name:<16} {verdict} ({:.1} s)\n",
        start.elapsed().as_secs_f32()
    );
    for line in log.lines().filter(|l| !l.is_empty()) {
        report.push_str(&format!("    {line}\n"));
    }
    if passed && !options.keep {
        // Chromium's helpers can hold files for a moment after the browser is gone.
        for _ in 0..40 {
            if std::fs::remove_dir_all(&root).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    } else {
        report.push_str(&format!("    evidence: {}\n", root.display()));
    }
    print!("{report}");
    passed
}

fn work(name: &str, root: PathBuf, exe: PathBuf, keep: bool) -> ExitCode {
    let Some((_, case)) = cases::ALL.iter().chain(measure::ALL).find(|c| c.0 == name) else {
        return ExitCode::FAILURE;
    };
    if !desktop::is_private() {
        eprintln!("Browser tests need a desktop of their own.");
        return ExitCode::FAILURE;
    }
    desktop::use_pixels();
    let test = Test {
        root,
        exe,
        site: Site::start().expect("no local web server"),
        keep,
    };
    let result = catch_unwind(AssertUnwindSafe(|| case(&test)));
    if result.is_err() {
        browser::evidence(&test.root);
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
