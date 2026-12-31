//! Desktops that nobody sees, and processes that start on them.
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::StationsAndDesktops::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, Result};

const PREFIX: &str = "FerrumTest-";

pub struct Desktop {
    handle: HDESK,
    name: String,
}

pub struct Worker {
    process: HANDLE,
    /// Ends every browser of the case when the case is over.
    job: HANDLE,
}

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

impl Desktop {
    pub fn create(name: &str) -> Result<Self> {
        assert!(name.starts_with(PREFIX));
        const ALL: u32 = 0x1ff;
        // SAFETY: The name is alive during the call. The handle is closed on drop.
        let handle = unsafe {
            CreateDesktopW(
                &HSTRING::from(name),
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                ALL,
                None,
            )
        }?;
        Ok(Self {
            handle,
            name: name.into(),
        })
    }

    pub fn start(&self, exe: &Path, arguments: &[&str], log: &Path) -> Result<Worker> {
        let output = std::fs::File::create(log)?;
        let output = HANDLE(output.as_raw_handle());
        let mut command = format!("\"{}\"", exe.display());
        for argument in arguments {
            assert!(!argument.contains('"') && !argument.ends_with('\\'));
            command.push_str(&format!(" \"{argument}\""));
        }
        let mut command = wide(command);
        let mut desktop = wide(&self.name);
        let start = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(desktop.as_mut_ptr()),
            dwFlags: STARTF_USESTDHANDLES,
            hStdOutput: output,
            hStdError: output,
            ..Default::default()
        };
        let mut info = PROCESS_INFORMATION::default();
        // SAFETY: All buffers outlive the call. The process starts suspended, so it is in
        // the job before it can start others. Handles are closed here or on drop.
        unsafe {
            let job = CreateJobObjectW(None, PCWSTR::null())?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )?;
            SetHandleInformation(output, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)?;
            CreateProcessW(
                None,
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                true,
                CREATE_NO_WINDOW | CREATE_SUSPENDED,
                None,
                None,
                &start,
                &mut info,
            )?;
            let ready = AssignProcessToJobObject(job, info.hProcess);
            ResumeThread(info.hThread);
            let _ = CloseHandle(info.hThread);
            let worker = Worker {
                process: info.hProcess,
                job,
            };
            ready?;
            Ok(worker)
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // SAFETY: The handle is ours. Windows removes the desktop with its last process.
        let _ = unsafe { CloseDesktop(self.handle) };
    }
}

impl Worker {
    /// The exit code, or nothing if it takes too long.
    pub fn wait(&self, limit: Duration) -> Option<u32> {
        let mut code = 0;
        // SAFETY: The handle is open and the output is a live local.
        unsafe {
            if WaitForSingleObject(self.process, limit.as_millis() as u32) != WAIT_OBJECT_0 {
                return None;
            }
            GetExitCodeProcess(self.process, &mut code).ok()?;
        }
        Some(code)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // SAFETY: Both handles are ours and closed once.
        unsafe {
            let _ = CloseHandle(self.job);
            let _ = CloseHandle(self.process);
        }
    }
}

/// True on a desktop made by this program.
pub fn is_private() -> bool {
    let mut name = [0u16; 128];
    // SAFETY: The buffer is live and its size in bytes is passed.
    let known = unsafe {
        GetThreadDesktop(GetCurrentThreadId())
            .and_then(|desktop| {
                GetUserObjectInformationW(
                    HANDLE(desktop.0),
                    UOI_NAME,
                    Some(name.as_mut_ptr().cast()),
                    size_of_val(&name) as u32,
                    None,
                )
            })
            .is_ok()
    };
    known && String::from_utf16_lossy(&name).starts_with(PREFIX)
}

/// All coordinates are physical pixels from now on.
pub fn use_pixels() {
    // SAFETY: Called before this process creates any window.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}
