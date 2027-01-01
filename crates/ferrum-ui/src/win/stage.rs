//! Shows layers with DirectComposition. Layers of the window itself lie above its child
//! windows, so they can cover a page without resizing it. Popups get their own window.
use super::gfx::Gfx;
use super::paint::paint;
use super::proc::{self, Proc, Spec};
use super::px;
use crate::Id;
use crate::element::{Frame, Place};
use crate::geom::{Point, point, rect};
use crate::scene::{Prim, damage};
use std::rc::{Rc, Weak};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::{ClientToScreen, CreateRoundRectRgn, SetWindowRgn};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, Result, w};

/// Room for the shadow around a popup.
const MARGIN: f32 = 24.0;
/// Surfaces grow in steps so that resizing a window does not allocate for every pixel.
const STEP: i32 = 64;

/// Receives pointer messages that arrive at the window of a popup.
pub(crate) trait Owner {
    fn pointer(&self, source: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT>;
}

enum Home {
    Main,
    Own {
        hwnd: HWND,
        _target: IDCompositionTarget,
    },
}

struct Shown {
    id: Id,
    home: Home,
    visual: IDCompositionVisual3,
    surface: Option<(IDCompositionSurface, i32, i32)>,
    /// Position and size in physical pixels.
    area: [i32; 4],
    opacity: f32,
    offset: Point,
    scale: f32,
    prims: Vec<Prim>,
}

pub(crate) struct Stage {
    gfx: Rc<Gfx>,
    hwnd: HWND,
    owner: Weak<dyn Owner>,
    _target: IDCompositionTarget,
    root: IDCompositionVisual2,
    shown: Vec<Shown>,
}

struct Satellite {
    owner: Weak<dyn Owner>,
    passive: bool,
    child: bool,
    margin: i32,
}

impl Proc for Satellite {
    fn message(&self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_NCHITTEST => {
                let mut r = RECT::default();
                // SAFETY: The output is a live local.
                unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
                let (x, y) = (i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16));
                let m = self.margin;
                let inside =
                    x >= r.left + m && x < r.right - m && y >= r.top + m && y < r.bottom - m;
                Some(LRESULT(if self.passive || !inside {
                    HTTRANSPARENT as isize
                } else {
                    HTCLIENT as isize
                }))
            }
            // The keyboard stays where it is.
            WM_MOUSEACTIVATE if !self.child => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_ERASEBKGND => Some(LRESULT(1)),
            _ => self.owner.upgrade()?.pointer(hwnd, msg, wp, lp),
        }
    }
}

impl Stage {
    pub fn new(gfx: Rc<Gfx>, hwnd: HWND, owner: Weak<dyn Owner>) -> Result<Self> {
        // SAFETY: The window belongs to this thread and outlives the stage.
        unsafe {
            let target = gfx.comp.CreateTargetForHwnd(hwnd, true)?;
            let root = gfx.comp.CreateVisual()?;
            target.SetRoot(&root)?;
            Ok(Self {
                gfx,
                hwnd,
                owner,
                _target: target,
                root,
                shown: Vec::new(),
            })
        }
    }

    /// Makes the screen show exactly these layers, in this order from back to front.
    pub fn present(&mut self, frames: Vec<Frame>, scale: f32) -> Result<()> {
        let order = |shown: &[Shown]| -> Vec<Id> {
            shown
                .iter()
                .filter(|s| matches!(s.home, Home::Main))
                .map(|s| s.id)
                .collect()
        };
        let before = order(&self.shown);
        let mut old = std::mem::take(&mut self.shown);
        let mut changed = false;
        for frame in frames {
            let own = matches!(frame.place, Place::Popup { .. } | Place::Panel(..));
            let found = old
                .iter()
                .position(|s| s.id == frame.id && matches!(s.home, Home::Own { .. }) == own);
            let mut shown = match found {
                Some(i) => old.swap_remove(i),
                // A layer that fades has to be on the screen already.
                None if frame.prims.is_none() => continue,
                None => self.open(&frame, scale)?,
            };
            changed |= found.is_none();
            let result = self.update(&mut shown, frame, scale);
            self.shown.push(shown);
            changed |= result?;
        }
        changed |= !old.is_empty();
        for gone in old {
            close(&gone);
        }
        if order(&self.shown) != before {
            // SAFETY: All visuals belong to this device and window.
            unsafe {
                self.root.RemoveAllVisuals()?;
                let mut below: Option<&IDCompositionVisual3> = None;
                for s in self.shown.iter().filter(|s| matches!(s.home, Home::Main)) {
                    match below {
                        Some(b) => self.root.AddVisual(&s.visual, true, b)?,
                        None => self.root.AddVisual(&s.visual, true, None)?,
                    }
                    below = Some(&s.visual);
                }
            }
        }
        if changed {
            // SAFETY: Sends the finished batch to the compositor.
            unsafe { self.gfx.comp.Commit()? };
        }
        Ok(())
    }

    fn open(&self, frame: &Frame, scale: f32) -> Result<Shown> {
        // SAFETY: The device lives on this thread.
        let visual: IDCompositionVisual3 = unsafe { self.gfx.comp.CreateVisual()?.cast()? };
        let home = match frame.place {
            Place::Base(_) | Place::Overlay(_) => Home::Main,
            Place::Popup { .. } | Place::Panel(..) => {
                let child = matches!(frame.place, Place::Panel(..));
                let mut ex = WS_EX_NOREDIRECTIONBITMAP;
                if !child {
                    ex |= WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
                }
                let hwnd = proc::create(
                    &Spec {
                        class: w!("Ferrum.Popup"),
                        title: "",
                        ex,
                        style: if child {
                            WS_CHILD | WS_CLIPSIBLINGS
                        } else {
                            WS_POPUP
                        },
                        at: (0, 0),
                        size: (1, 1),
                        parent: Some(self.hwnd),
                    },
                    Rc::new(Satellite {
                        owner: self.owner.clone(),
                        passive: frame.passive,
                        child,
                        margin: if child { 0 } else { px(MARGIN * scale) },
                    }),
                )?;
                // SAFETY: The new window belongs to this thread.
                let target = unsafe {
                    let target = self.gfx.comp.CreateTargetForHwnd(hwnd, true)?;
                    target.SetRoot(&visual)?;
                    target
                };
                Home::Own {
                    hwnd,
                    _target: target,
                }
            }
        };
        Ok(Shown {
            id: frame.id,
            home,
            visual,
            surface: None,
            area: [0; 4],
            opacity: 1.0,
            offset: Point::default(),
            scale,
            prims: Vec::new(),
        })
    }

    /// Returns whether anything has to be committed.
    fn update(&self, s: &mut Shown, frame: Frame, scale: f32) -> Result<bool> {
        let popup = matches!(frame.place, Place::Popup { .. });
        let whole = if popup {
            frame.rect.grow(MARGIN)
        } else {
            frame.rect
        };
        let (left, top) = (px(whole.x * scale), px(whole.y * scale));
        let (w, h) = (
            (px(whole.right() * scale) - left).max(0),
            (px(whole.bottom() * scale) - top).max(0),
        );
        let area = [left, top, w, h];
        let origin = point(left as f32 / scale, top as f32 / scale);
        let mut changed = false;
        let Some(prims) = frame.prims else {
            return self.ease(s, frame.opacity, frame.offset, scale);
        };
        if w == 0 || h == 0 {
            // Nothing to show. The surface goes, the next frame starts afresh.
            if s.surface.take().is_some() {
                // SAFETY: Detaches the content of an own visual.
                unsafe { s.visual.SetContent(None)? };
                s.prims.clear();
                s.area = area;
                return Ok(true);
            }
            return Ok(false);
        }
        let round = |v: i32| (v + STEP - 1) / STEP * STEP;
        let fits = s.surface.as_ref().is_some_and(|&(_, sw, sh)| {
            (w..=round(w) + STEP * 4).contains(&sw) && (h..=round(h) + STEP * 4).contains(&sh)
        });
        // Text is rasterized for one scale, and coordinates are relative to the origin.
        let moved = s.area[..2] != area[..2];
        let dirty = if !fits {
            let (sw, sh) = if popup { (w, h) } else { (round(w), round(h)) };
            // SAFETY: Sizes are positive. The visual keeps the surface alive.
            let surface = unsafe {
                let surface = self.gfx.comp.CreateSurface(
                    sw as u32,
                    sh as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )?;
                s.visual.SetContent(&surface)?;
                surface
            };
            s.surface = Some((surface, sw, sh));
            Some([0, 0, sw, sh])
        } else if moved || s.scale != scale {
            s.surface.as_ref().map(|&(_, sw, sh)| [0, 0, sw, sh])
        } else {
            damage(&s.prims, &prims).and_then(|d| {
                let l = ((d.x - origin.x) * scale).floor() as i32;
                let t = ((d.y - origin.y) * scale).floor() as i32;
                let r = ((d.right() - origin.x) * scale).ceil() as i32;
                let b = ((d.bottom() - origin.y) * scale).ceil() as i32;
                let clipped = [l.max(0), t.max(0), r.min(w), b.min(h)];
                (clipped[0] < clipped[2] && clipped[1] < clipped[3]).then_some(clipped)
            })
        };
        if let (Some(dirty), Some((surface, ..))) = (dirty, &s.surface) {
            self.draw(surface, &prims, dirty, origin, scale)?;
            changed = true;
        }
        s.prims = prims;
        s.scale = scale;
        if s.area != area || !fits {
            s.area = area;
            if let (Place::Panel(_, radius), Home::Own { hwnd, .. }) = (frame.place, &s.home) {
                let round = px(radius * 2.0 * scale);
                // SAFETY: Own window. Windows takes over the new region.
                unsafe {
                    let shape = CreateRoundRectRgn(0, 0, w + 1, h + 1, round, round);
                    SetWindowRgn(*hwnd, Some(shape), false);
                }
            }
            changed = true;
            self.put(s, frame.offset, scale)?;
            // SAFETY: Own visual, values are copied.
            unsafe {
                s.visual.SetClip2(&D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w as f32,
                    bottom: h as f32,
                })?;
            }
        }
        changed |= self.ease(s, frame.opacity, frame.offset, scale)?;
        if let Home::Own { hwnd, .. } = s.home {
            self.place(hwnd, area, popup);
        }
        Ok(changed)
    }

    /// Fades and moves the finished picture.
    fn ease(&self, s: &mut Shown, opacity: f32, offset: Point, scale: f32) -> Result<bool> {
        let changed = s.opacity != opacity || s.offset != offset;
        if s.opacity != opacity {
            s.opacity = opacity;
            // SAFETY: Own visual, the value is copied.
            unsafe { s.visual.SetOpacity2(opacity)? };
        }
        if s.offset != offset {
            self.put(s, offset, scale)?;
        }
        Ok(changed)
    }

    fn put(&self, s: &mut Shown, offset: Point, scale: f32) -> Result<()> {
        s.offset = offset;
        let (x, y) = if matches!(s.home, Home::Main) {
            (s.area[0] as f32, s.area[1] as f32)
        } else {
            (0.0, 0.0)
        };
        // SAFETY: Own visual, values are copied.
        unsafe {
            s.visual.SetOffsetX2(x + offset.x * scale)?;
            s.visual.SetOffsetY2(y + offset.y * scale)
        }
    }

    /// Follows the main window, and keeps panels above pages created later.
    fn place(&self, hwnd: HWND, [x, y, w, h]: [i32; 4], popup: bool) {
        let mut at = POINT { x, y };
        // SAFETY: Both windows live on this thread, outputs are live locals.
        unsafe {
            let mut now = RECT::default();
            let _ = GetWindowRect(hwnd, &mut now);
            let mut screen = at;
            let _ = ClientToScreen(self.hwnd, &mut screen);
            if popup {
                at = screen;
            }
            let same = (
                now.left,
                now.top,
                now.right - now.left,
                now.bottom - now.top,
            ) == (screen.x, screen.y, w, h);
            let shown = IsWindowVisible(hwnd).as_bool();
            let top = popup || GetWindow(hwnd, GW_HWNDPREV).is_err();
            if !same || !shown || !top {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    at.x,
                    at.y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
                );
            }
        }
    }

    fn draw(
        &self,
        surface: &IDCompositionSurface,
        prims: &[Prim],
        [left, top, right, bottom]: [i32; 4],
        origin: Point,
        scale: f32,
    ) -> Result<()> {
        let update = RECT {
            left,
            top,
            right,
            bottom,
        };
        let mut offset = POINT::default();
        // SAFETY: Only one surface is open at a time on this thread, and EndDraw follows
        // on every path after the context is released.
        unsafe {
            let dc: ID2D1DeviceContext = surface.BeginDraw(Some(&update), &mut offset)?;
            let shift = point(
                (offset.x - left) as f32 / scale - origin.x,
                (offset.y - top) as f32 / scale - origin.y,
            );
            let area = rect(
                left as f32 / scale + origin.x,
                top as f32 / scale + origin.y,
                (right - left) as f32 / scale,
                (bottom - top) as f32 / scale,
            );
            let painted = paint(&self.gfx, &dc, prims, area, shift, scale);
            drop(dc);
            surface.EndDraw()?;
            painted
        }
    }
}

fn close(shown: &Shown) {
    if let Home::Own { hwnd, .. } = shown.home {
        // SAFETY: Created by this stage on this thread. Fails harmlessly if the owner
        // window already took it down.
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.shown.iter().for_each(close);
    }
}
