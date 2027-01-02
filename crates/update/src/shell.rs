//! Shortcuts and the taskbar. A pinned Ferrum must start the launcher, because the folder of
//! a version disappears some updates later.
use std::io;
use std::mem::ManuallyDrop;
use std::path::Path;
use windows::Win32::Foundation::{HWND, PROPERTYKEY};
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, Interface, PWSTR, Result};

/// COM on a thread that has not used it yet.
pub struct Apartment(());

impl Apartment {
    pub fn enter() -> Option<Self> {
        // SAFETY: Balanced by the drop on the same thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
            .is_ok()
            .then_some(Self(()))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Only made after a successful initialization on this thread.
        unsafe { CoUninitialize() };
    }
}

/// Windows groups windows and shortcuts with the same name into one button.
pub fn identity(profile: &str) -> String {
    match profile {
        "default" => "Ferrum.Browser".into(),
        other => format!("Ferrum.Browser.{other}"),
    }
}

fn set(store: &IPropertyStore, key: &PROPERTYKEY, text: &str) -> Result<()> {
    let text = HSTRING::from(text);
    // The value borrows the text. Dropping it would release memory that is not its own.
    let value = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_LPWSTR,
                Anonymous: PROPVARIANT_0_0_0 {
                    pwszVal: PWSTR(text.as_ptr().cast_mut()),
                },
                ..Default::default()
            }),
        },
    });
    // SAFETY: Key and value are alive during the call, which copies the text.
    unsafe { store.SetValue(key, &*value) }
}

/// Saves a shortcut beside its place first, so nobody finds half of one.
pub fn shortcut(file: &Path, program: &Path) -> io::Result<()> {
    let _com = Apartment::enter().ok_or_else(|| io::Error::other("COM is unavailable"))?;
    let folder = program.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let temporary = file.with_extension("tmp.lnk");
    let save = || -> Result<()> {
        // SAFETY: Calls on COM objects of this thread. All strings outlive their calls.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
            link.SetPath(&HSTRING::from(program))?;
            link.SetWorkingDirectory(&HSTRING::from(folder))?;
            link.SetDescription(&HSTRING::from("Browse the web with Ferrum"))?;
            link.SetIconLocation(&HSTRING::from(program), 0)?;
            let store: IPropertyStore = link.cast()?;
            set(&store, &PKEY_AppUserModel_ID, &identity("default"))?;
            store.Commit()?;
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(temporary.as_path()), true)
        }
    };
    save()?;
    std::fs::rename(&temporary, file)
}

/// Tells the taskbar how to start this window again once it is pinned.
pub fn describe_window(window: isize, launcher: &Path, profile: &str) -> bool {
    let mut command = format!("\"{}\"", launcher.display());
    if profile != "default" {
        command.push_str(&format!(" --profile {profile}"));
    }
    let set_all = || -> Result<()> {
        // SAFETY: The window belongs to this process. Strings are copied.
        unsafe {
            let store: IPropertyStore = SHGetPropertyStoreForWindow(HWND(window as _))?;
            set(&store, &PKEY_AppUserModel_ID, &identity(profile))?;
            set(&store, &PKEY_AppUserModel_RelaunchCommand, &command)?;
            set(
                &store,
                &PKEY_AppUserModel_RelaunchDisplayNameResource,
                "Ferrum",
            )?;
            let icon = format!("{},0", launcher.display());
            set(&store, &PKEY_AppUserModel_RelaunchIconResource, &icon)?;
            store.Commit()
        }
    };
    set_all().is_ok()
}
