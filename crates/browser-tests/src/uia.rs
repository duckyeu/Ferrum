//! Finds controls the way a screen reader does.
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::*;
use windows::core::{BSTR, Interface, Result};

pub struct Automation {
    root: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    all: IUIAutomationCondition,
}

pub struct Element {
    raw: IUIAutomationElement,
    pub id: String,
    pub name: String,
    pub kind: UIA_CONTROLTYPE_ID,
    pub area: RECT,
    pub enabled: bool,
}

impl Automation {
    pub fn new() -> Result<Self> {
        // SAFETY: COM is initialized for this thread, which owns all of these objects.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let root: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_ALL)?;
            let cache = root.CreateCacheRequest()?;
            for property in [
                UIA_AutomationIdPropertyId,
                UIA_NamePropertyId,
                UIA_ControlTypePropertyId,
                UIA_NativeWindowHandlePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsEnabledPropertyId,
            ] {
                cache.AddProperty(property)?;
            }
            let all = root.CreateTrueCondition()?;
            Ok(Self { root, cache, all })
        }
    }

    /// Everything the shell shows. It stops at child windows, because asking a web page
    /// would switch on its accessibility tree.
    pub fn elements(&self, window: HWND) -> Result<Vec<Element>> {
        let mut found = Vec::new();
        // SAFETY: Calls on live COM objects of this thread.
        unsafe {
            let mut open = vec![self.root.ElementFromHandle(window)?];
            while let Some(parent) = open.pop() {
                let children =
                    parent.FindAllBuildCache(TreeScope_Children, &self.all, &self.cache)?;
                let mut kept = Vec::new();
                for i in 0..children.Length()? {
                    let raw = children.GetElement(i)?;
                    let kind = raw.CachedControlType()?;
                    // Windows describes the frame of the window itself.
                    if !raw.CachedNativeWindowHandle()?.is_invalid()
                        || kind == UIA_TitleBarControlTypeId
                    {
                        continue;
                    }
                    kept.push(raw.clone());
                    found.push(Element {
                        id: raw.CachedAutomationId()?.to_string(),
                        name: raw.CachedName()?.to_string(),
                        area: raw.CachedBoundingRectangle()?,
                        enabled: raw.CachedIsEnabled()?.as_bool(),
                        kind,
                        raw,
                    });
                }
                open.extend(kept.into_iter().rev());
            }
        }
        Ok(found)
    }
}

impl Element {
    /// Where the control is now.
    pub fn place(&self) -> Result<RECT> {
        // SAFETY: Asks a live element.
        unsafe { self.raw.CurrentBoundingRectangle() }
    }

    fn pattern<T: Interface>(&self, id: UIA_PATTERN_ID) -> Result<T> {
        // SAFETY: A query on a live COM object of this thread.
        unsafe { self.raw.GetCurrentPatternAs(id) }
    }

    pub fn value(&self) -> Result<String> {
        let value: IUIAutomationValuePattern = self.pattern(UIA_ValuePatternId)?;
        // SAFETY: As above.
        unsafe { value.CurrentValue() }.map(|v| v.to_string())
    }

    pub fn set_value(&self, text: &str) -> Result<()> {
        let value: IUIAutomationValuePattern = self.pattern(UIA_ValuePatternId)?;
        // SAFETY: The string is copied during the call.
        unsafe { value.SetValue(&BSTR::from(text)) }
    }

    pub fn focus(&self) -> Result<()> {
        // SAFETY: As above.
        unsafe { self.raw.SetFocus() }
    }

    pub fn is_on(&self) -> Result<bool> {
        let toggle: IUIAutomationTogglePattern = self.pattern(UIA_TogglePatternId)?;
        // SAFETY: As above.
        unsafe { toggle.CurrentToggleState() }.map(|s| s == ToggleState_On)
    }

    pub fn is_selected(&self) -> Result<bool> {
        let item: IUIAutomationSelectionItemPattern = self.pattern(UIA_SelectionItemPatternId)?;
        // SAFETY: As above.
        unsafe { item.CurrentIsSelected() }.map(|s| s.as_bool())
    }
}
