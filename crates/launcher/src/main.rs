//! `Ferrum.exe` at the one place that never changes. It starts the current version and is
//! gone a moment later. Shortcuts, the taskbar and Windows' list of apps point to it.
//!
//! The same program lies among the files of each version as `Install-Ferrum.exe`. Started
//! from a folder that somebody unpacked, it installs that folder for the current user.
#![windows_subsystem = "windows"]
#![cfg(windows)]

use ferrum_update::install::{Root, Starter, launch};
use ferrum_update::process::{End, Started, identity};
use ferrum_update::setup::{self, Places};
use std::ffi::OsString;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
use std::ptr::null_mut;
use std::time::Duration;
use windows_sys::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

const PROFILES: &str = "Also delete your profiles?\n\nThat removes all saved passwords, bookmarks, history, open tabs, cookies and settings of Ferrum for good. Choose No to keep them for a later installation.";

/// How long the first start of a new version is watched. Chromium needs about a second.
const WATCH: Duration = Duration::from_secs(60);

fn say(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: The text is alive during the call and ends with a zero.
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), w!("Ferrum"), style) }
}

struct Programs {
    root: PathBuf,
    arguments: Vec<OsString>,
    last: Option<(Child, Started)>,
}

impl Starter for Programs {
    fn start(&mut self, program: &Path) -> io::Result<(u32, u64)> {
        let mut child = Command::new(program)
            .args(&self.arguments)
            // A process keeps its folder from being removed.
            .current_dir(&self.root)
            .creation_flags(CREATE_SUSPENDED)
            .spawn()?;
        match Started::expect(child.id()) {
            Ok(event) => {
                let identity = identity(&child);
                self.last = Some((child, event));
                Ok(identity)
            }
            Err(error) => {
                let _ = child.kill();
                Err(error)
            }
        }
    }

    fn go(&mut self) -> io::Result<()> {
        let (child, _) = self.last.as_mut().ok_or(io::ErrorKind::NotFound)?;
        resume(child).inspect_err(|_| {
            let _ = child.kill();
        })
    }

    fn wait(&mut self) -> End {
        match &self.last {
            Some((child, event)) => event.wait(child, WATCH),
            None => End::Gone,
        }
    }
}

fn resume(child: &Child) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtResumeProcess(process: *mut std::ffi::c_void) -> i32;
    }
    // SAFETY: The handle is open and has all rights, because this process made the child.
    match unsafe { NtResumeProcess(child.as_raw_handle()) } {
        0 => Ok(()),
        status => Err(io::Error::other(format!("status {status:#x}"))),
    }
}

fn start(root: &Root, arguments: Vec<OsString>) -> ExitCode {
    let mut programs = Programs {
        root: root.path().to_owned(),
        arguments,
        last: None,
    };
    if launch(root, &mut programs).is_err() {
        say(
            "Ferrum is damaged and cannot start. Install it again. Your bookmarks, tabs and settings are still there.",
            MB_OK | MB_ICONERROR,
        );
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn install(places: &Places, folder: &Path, quiet: bool) -> ExitCode {
    if !quiet
        && say(
            "Install Ferrum for your Windows account?\n\nIt goes to your own program folder and needs no administrator. You find it in the Start menu afterwards. Ferrum then keeps itself up to date: it asks GitHub a few times a day, which shows GitHub your IP address. You can turn that off in the settings.",
            MB_OKCANCEL | MB_ICONQUESTION,
        ) != IDOK
    {
        return ExitCode::SUCCESS;
    }
    match setup::install(places, folder) {
        Ok(_) if quiet => ExitCode::SUCCESS,
        Ok(version) => {
            let text = format!("Ferrum {version} is installed.\n\nStart it now?");
            match Root::open(&places.root) {
                Some(root) if say(&text, MB_YESNO | MB_ICONINFORMATION) == IDYES => {
                    start(&root, Vec::new())
                }
                _ => ExitCode::SUCCESS,
            }
        }
        Err(refusal) => {
            if !quiet {
                say(&refusal.text(), MB_OK | MB_ICONERROR);
            }
            ExitCode::FAILURE
        }
    }
}

fn uninstall(places: &Places, quiet: bool) -> ExitCode {
    let mut profiles = false;
    if !quiet {
        if say(
            "Remove Ferrum from this computer?",
            MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) != IDOK
        {
            return ExitCode::SUCCESS;
        }
        profiles = say(PROFILES, MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES;
    }
    if let Err(refusal) = setup::uninstall(places, profiles) {
        if !quiet {
            say(&refusal.text(), MB_OK | MB_ICONERROR);
        }
        return ExitCode::FAILURE;
    }
    let own = std::env::current_exe().map(|own| setup::set_aside(&own));
    if !quiet {
        say("Ferrum was removed.", MB_OK | MB_ICONINFORMATION);
    }
    if let Ok(own) = own {
        // The last thing, because it only tries for a minute.
        forget(&own, &places.root);
    }
    ExitCode::SUCCESS
}

/// No program can delete its own file. A hidden command line does it a moment later. Its
/// text is fixed, and the paths only travel as variables.
fn forget(own: &Path, root: &Path) {
    let Some(system) = std::env::var_os("SystemRoot") else {
        return;
    };
    let shell = Path::new(&system).join(r"System32\cmd.exe");
    let _ = Command::new(shell)
        .raw_arg(
            r#"/d /v:off /c "for /l %i in (1,1,60) do @if exist "%FERRUM_OLD%" (ping -n 2 127.0.0.1 >nul & del /f /q "%FERRUM_OLD%" 2>nul) & rmdir "%FERRUM_ROOT%" 2>nul""#,
        )
        .env("FERRUM_OLD", own)
        .env("FERRUM_ROOT", root)
        .current_dir(system)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

fn main() -> ExitCode {
    // What this program loads itself is covered by a flag in its file, see build.rs. This is
    // for what Windows loads later. Nothing may come from the folder of the download.
    // SAFETY: Only changes where this process looks for libraries.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
    // SAFETY: No window exists yet.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some(folder) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.to_owned()))
    else {
        return ExitCode::FAILURE;
    };
    let has = |flag: &str| arguments.iter().any(|a| a == flag);
    let quiet = has("--quiet");
    if has("--uninstall") {
        // Also if only a part of the installation is left.
        return match Places::of_user().filter(|p| p.root == folder) {
            Some(places) => uninstall(&places, quiet),
            None => {
                if !quiet {
                    say(
                        "This copy of Ferrum is not the one that Windows knows.",
                        MB_OK | MB_ICONERROR,
                    );
                }
                ExitCode::FAILURE
            }
        };
    }
    if let Some(root) = Root::open(&folder) {
        return start(&root, arguments);
    }
    match Places::of_user() {
        Some(places) if setup::is_unpacked(&folder) => install(&places, &folder, quiet),
        _ => {
            if !quiet {
                say(
                    "Ferrum is incomplete here. Unpack the whole download and start Install-Ferrum from that folder.",
                    MB_OK | MB_ICONERROR,
                );
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn whoever_deletes_profiles_is_told_about_the_passwords() {
        for lost in ["saved passwords", "bookmarks", "history", "tabs", "cookies"] {
            assert!(super::PROFILES.contains(lost), "{lost}");
        }
    }
}
