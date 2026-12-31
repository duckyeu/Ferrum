//! Connects window handles with Rust objects.
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HSTRING, PCWSTR, Result};

pub(crate) trait Proc {
    /// Returns `None` for the default behaviour. Windows can call this again before an
    /// earlier call returned, so implementations hold no borrow across Win32 calls.
    fn message(&self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT>;
}

pub(crate) struct Spec<'a> {
    pub class: PCWSTR,
    pub title: &'a str,
    pub ex: WINDOW_EX_STYLE,
    pub style: WINDOW_STYLE,
    /// Position and size in physical pixels.
    pub at: (i32, i32),
    pub size: (i32, i32),
    pub parent: Option<HWND>,
}

pub(crate) fn create(spec: &Spec, proc: Rc<dyn Proc>) -> Result<HWND> {
    // SAFETY: Strings outlive the calls. The boxed pointer passes to the window in
    // WM_NCCREATE and is freed in WM_NCDESTROY, or here if it never got that far.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(dispatch),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: spec.class,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            let error = Error::from_thread();
            if error.code() != ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
                return Err(error);
            }
        }
        let mut carrier = Some(Box::new(proc));
        CreateWindowExW(
            spec.ex,
            spec.class,
            &HSTRING::from(spec.title),
            spec.style,
            spec.at.0,
            spec.at.1,
            spec.size.0,
            spec.size.1,
            spec.parent,
            None,
            Some(instance),
            Some((&raw mut carrier).cast()),
        )
    }
}

unsafe extern "system" fn dispatch(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: The parameter is the carrier in `create`, alive during CreateWindowExW.
        unsafe {
            let carrier = (*(lp.0 as *const CREATESTRUCTW)).lpCreateParams;
            if let Some(proc) = (*carrier.cast::<Option<Box<Rc<dyn Proc>>>>()).take() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(proc) as isize);
            }
        }
    }
    // SAFETY: The value is null or the box stored above. Cloning the Rc keeps the object
    // alive even if the window is destroyed during the call.
    let result = unsafe {
        let stored = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Rc<dyn Proc>;
        let proc = stored.as_ref().cloned();
        if msg == WM_NCDESTROY && !stored.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(stored));
        }
        proc.and_then(|proc| proc.message(hwnd, msg, wp, lp))
    };
    // SAFETY: Unhandled messages go to Windows with their original parameters.
    result.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}
