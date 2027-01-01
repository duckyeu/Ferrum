//! Files of downloads on the disk. Everything that can take time runs on a thread of
//! its own, never on the browser's event loop.
use ferrum_core::files::numbered;
use std::io;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, HWND};
use windows::Win32::Storage::FileSystem::{
    GetVolumeInformationW, GetVolumePathNameW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    MoveFileExW,
};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

/// COM for the shell of Windows on a thread that ends soon.
struct Apartment;

impl Apartment {
    fn enter() -> Option<Self> {
        // SAFETY: Balanced by the drop on the same thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
            .is_ok()
            .then_some(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Only constructed after a successful initialization on this thread.
        unsafe { CoUninitialize() };
    }
}

/// The Downloads folder of the user.
pub fn downloads() -> Option<PathBuf> {
    // Tests must not touch the files of the person running them.
    #[cfg(debug_assertions)]
    if let Some(folder) = std::env::var_os("FERRUM_TEST_DOWNLOADS") {
        return Some(folder.into());
    }
    // SAFETY: Windows allocates the string. It is copied and then released.
    let folder = unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_CREATE, None).ok()?;
        let text = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        PathBuf::from(text.ok()?)
    };
    folder.is_dir().then_some(folder)
}

/// A free name for the data that arrives. Chromium creates the file and would choose
/// another name if this one existed.
pub fn part(folder: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let file = tempfile::Builder::new()
        .prefix("Ferrum-")
        .rand_bytes(10)
        .suffix(".part")
        .tempfile_in(folder)?;
    let path = file.path().to_owned();
    file.close()?;
    Ok(path)
}

/// Chromium may still hold the file for a moment after it cancelled.
pub fn remove(part: &Path) {
    for _ in 0..20 {
        match std::fs::remove_file(part) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            _ => return,
        }
    }
}

/// The volume can store a mark beside the data of a file.
fn has_streams(file: &Path) -> bool {
    const NAMED_STREAMS: u32 = 0x0004_0000;
    let mut root = [0u16; 512];
    let mut flags = 0;
    // SAFETY: Strings and outputs are alive during the calls.
    unsafe {
        GetVolumePathNameW(&HSTRING::from(file), &mut root).is_ok()
            && GetVolumeInformationW(
                PCWSTR(root.as_ptr()),
                None,
                None,
                None,
                Some(&mut flags),
                None,
            )
            .is_ok()
            && flags & NAMED_STREAMS != 0
    }
}

/// Makes sure that Windows treats the file as one from the internet. Chromium writes
/// this mark itself, except where the policy of the zone says otherwise. Its mark has
/// the address of the file, which a private window must not leave behind.
pub fn mark(file: &Path, private: bool) -> Result<(), &'static str> {
    let mut stream = file.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let marked = std::fs::read_to_string(&stream).is_ok_and(|text| {
        text.lines()
            .any(|l| matches!(l.trim(), "ZoneId=3" | "ZoneId=4"))
    });
    if marked && !private {
        return Ok(());
    }
    if !file.is_file() {
        return Err("Windows or a security program removed the file");
    }
    match std::fs::write(&stream, "[ZoneTransfer]\r\nZoneId=3\r\n") {
        Err(_) if has_streams(file) => Err("The file could not be marked as downloaded"),
        _ => Ok(()),
    }
}

/// Moves a complete file to its name. An existing file is only replaced if the user
/// agreed to that, otherwise the new one gets a number.
pub fn finish(
    part: &Path,
    folder: &Path,
    name: &str,
    replace: bool,
) -> Result<PathBuf, &'static str> {
    for number in 0..10_000 {
        let file = folder.join(numbered(name, number));
        let mut flags = MOVEFILE_WRITE_THROUGH;
        if replace && number == 0 {
            flags |= MOVEFILE_REPLACE_EXISTING;
        }
        // SAFETY: Both strings are alive during the call.
        let moved =
            unsafe { MoveFileExW(&HSTRING::from(part), &HSTRING::from(file.as_path()), flags) };
        match moved {
            Ok(()) => return Ok(file),
            Err(e)
                if e.code() == ERROR_ALREADY_EXISTS.to_hresult()
                    || e.code() == ERROR_FILE_EXISTS.to_hresult()
                    || file.exists() => {}
            Err(_) => return Err("The file could not get its name"),
        }
    }
    Err("There are too many files with this name")
}

/// Opens a file with its program. Windows checks the mark of the web and asks where it
/// has to.
pub fn open(parent: isize, file: &Path) {
    let _com = Apartment::enter();
    // SAFETY: The string is alive during the call. The window is only used as an owner.
    unsafe {
        ShellExecuteW(
            Some(HWND(parent as _)),
            w!("open"),
            &HSTRING::from(file),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Shows a file in the Windows Explorer.
pub fn show(file: &Path) {
    let Some(_com) = Apartment::enter() else {
        return;
    };
    // SAFETY: The list of identifiers belongs to this function and is released once.
    unsafe {
        let mut item = std::ptr::null_mut();
        if SHParseDisplayName(&HSTRING::from(file), None, &mut item, 0, None).is_ok() {
            let _ = SHOpenFolderAndSelectItems(item, None, 0);
            CoTaskMemFree(Some(item.cast()));
        }
    }
}

fn ask(parent: isize, folder: &Path, name: &str) -> windows::core::Result<PathBuf> {
    // SAFETY: Calls on COM objects of this thread. All strings outlive their calls.
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_FORCEFILESYSTEM
                | FOS_OVERWRITEPROMPT
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT,
        )?;
        // With all files as the only type, Windows never changes the extension.
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("All files"),
            pszSpec: w!("*.*"),
        }])?;
        dialog.SetFileName(&HSTRING::from(name))?;
        if let Ok(place) =
            SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(folder), None)
        {
            dialog.SetFolder(&place)?;
        }
        dialog.Show(Some(HWND(parent as _)))?;
        let raw = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(PathBuf::from(text?))
    }
}

/// Asks for a place with the dialog of Windows. The answer arrives on another thread.
pub fn choose(
    parent: isize,
    folder: PathBuf,
    name: String,
    answer: impl FnOnce(Option<PathBuf>) + Send + 'static,
) {
    std::thread::spawn(move || {
        let com = Apartment::enter();
        let file = com.as_ref().and_then(|_| ask(parent, &folder, &name).ok());
        answer(file);
    });
}
