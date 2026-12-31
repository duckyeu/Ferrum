//! Input methods for languages that compose characters.
use crate::editor::Preedit;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::Ime::*;

struct Context {
    hwnd: HWND,
    raw: HIMC,
}

impl Context {
    fn new(hwnd: HWND) -> Option<Self> {
        // SAFETY: The window belongs to this thread. Drop releases the context.
        let raw = unsafe { ImmGetContext(hwnd) };
        (!raw.is_invalid()).then_some(Self { hwnd, raw })
    }

    fn string(&self, what: IME_COMPOSITION_STRING) -> Option<String> {
        // SAFETY: The first call asks for the size in bytes, the second fills a buffer of
        // exactly that size.
        unsafe {
            let bytes = ImmGetCompositionStringW(self.raw, what, None, 0);
            let bytes = u32::try_from(bytes).ok()?;
            let mut units = vec![0u16; bytes as usize / 2];
            ImmGetCompositionStringW(self.raw, what, Some(units.as_mut_ptr().cast()), bytes);
            Some(String::from_utf16_lossy(&units))
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: Releases exactly the context that ImmGetContext returned.
        let _ = unsafe { ImmReleaseContext(self.hwnd, self.raw) };
    }
}

/// Without a text field, keys must reach the browser and not start a composition.
pub(crate) fn enable(hwnd: HWND, on: bool) {
    // SAFETY: Changes the association of this thread's own window.
    let _ =
        unsafe { ImmAssociateContextEx(hwnd, HIMC::default(), if on { IACE_DEFAULT } else { 0 }) };
}

/// Shows candidates next to the caret, in physical client pixels.
pub(crate) fn place(hwnd: HWND, caret: RECT) {
    let Some(context) = Context::new(hwnd) else {
        return;
    };
    let at = POINT {
        x: caret.left,
        y: caret.top,
    };
    // SAFETY: Both structures are live for the calls.
    unsafe {
        let _ = ImmSetCompositionWindow(
            context.raw,
            &COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: at,
                rcArea: caret,
            },
        );
        let _ = ImmSetCandidateWindow(
            context.raw,
            &CANDIDATEFORM {
                dwIndex: 0,
                dwStyle: CFS_EXCLUDE,
                ptCurrentPos: at,
                rcArea: caret,
            },
        );
    }
}

pub(crate) fn result(hwnd: HWND) -> Option<String> {
    Context::new(hwnd)?
        .string(GCS_RESULTSTR)
        .filter(|s| !s.is_empty())
}

pub(crate) fn preedit(hwnd: HWND) -> Option<Preedit> {
    let context = Context::new(hwnd)?;
    let text = context.string(GCS_COMPSTR)?;
    // SAFETY: Without a buffer this index returns the caret in UTF-16 units.
    let caret = unsafe { ImmGetCompositionStringW(context.raw, GCS_CURSORPOS, None, 0) };
    let mut left = usize::try_from(caret & 0xffff).unwrap_or(0);
    let caret = text
        .char_indices()
        .find(|(_, c)| {
            let here = left == 0;
            left = left.saturating_sub(c.len_utf16());
            here
        })
        .map_or(text.len(), |(i, _)| i);
    Some(Preedit { text, caret })
}
