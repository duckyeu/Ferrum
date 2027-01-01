//! The top-level window. It translates Win32 messages for the runtime and carries out
//! what the runtime asks for. Whoever creates it also pumps the messages.
use super::clipboard::Clipboard;
use super::clock::Clock;
use super::gfx::Gfx;
use super::proc::{self, Proc, Spec};
use super::stage::{Owner, Stage};
use super::{ime, px, system};
use crate::Id;
use crate::access::ROOT;
use crate::color::Color;
use crate::element::{Cursor, Frame, Region};
use crate::geom::{Point, Rect, Size, point, rect, size};
use crate::runtime::{App, Button, Cx, Effect, Event, Key, Runtime};
use crate::text::TextSystem;
use accesskit::{Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
use accesskit_windows::Adapter;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::Ime::ISC_SHOWUICOMPOSITIONWINDOW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETAUTOHIDEBAREX, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result};

const FRAME: u32 = WM_APP + 0x51;
const ACCESS: u32 = WM_APP + 0x52;
const WAKE: usize = 0x51;
/// How often assistive technology hears about changes while something moves.
const PUBLISH: Duration = Duration::from_millis(120);

pub struct Options {
    pub class: PCWSTR,
    pub title: String,
    pub appearance: Appearance,
    /// Initial and smallest client size in device-independent pixels.
    pub size: Size,
    pub min: Size,
    /// Top left corner in screen pixels, chosen by Windows if absent.
    pub at: Option<(i32, i32)>,
    /// Keeps copied text out of the clipboard history.
    pub private: bool,
}

/// How Windows draws the parts of the window it owns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Appearance {
    pub dark: bool,
    pub background: Color,
}

struct Host<A: App> {
    me: Weak<Self>,
    hwnd: Cell<HWND>,
    rt: RefCell<Runtime<A>>,
    stage: RefCell<Option<Stage>>,
    clock: RefCell<Option<Clock>>,
    access: RefCell<Option<Adapter>>,
    actions: Actions,
    title: RefCell<String>,
    look: Cell<Appearance>,
    min: Size,
    scale: Cell<f32>,
    scheduled: Cell<bool>,
    last_frame: Cell<Instant>,
    /// When assistive technology last heard about changes.
    published: Cell<Instant>,
    armed: Cell<Option<Instant>>,
    editing: Cell<bool>,
    /// The key that is down was used, so the character it produces is not text.
    swallow: Cell<bool>,
    surrogate: Cell<u16>,
    click: Cell<Option<(u32, POINT, Button, u32)>>,
    wheel: Cell<f32>,
    /// Style and place to return to while the window fills a monitor.
    full: Cell<Option<(WINDOW_STYLE, WINDOWPLACEMENT)>>,
}

pub struct Window<A: App>(Rc<Host<A>>);

#[derive(Clone)]
struct Actions {
    hwnd: isize,
    queue: Arc<Mutex<VecDeque<ActionRequest>>>,
}

impl ActionHandler for Actions {
    fn do_action(&mut self, request: ActionRequest) {
        // UI Automation calls from its own threads. Only a notification crosses over,
        // never a pointer, because any program can post messages.
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(request);
        // SAFETY: Posting to a destroyed window fails without effect.
        let _ = unsafe { PostMessageW(Some(HWND(self.hwnd as _)), ACCESS, WPARAM(0), LPARAM(0)) };
    }
}

struct Source<F>(F);

impl<F: FnMut() -> Option<TreeUpdate>> ActivationHandler for Source<F> {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        (self.0)()
    }
}

impl<A: App> Window<A> {
    pub fn create(app: A, options: Options) -> Result<Self> {
        let text = Rc::new(TextSystem::new()?);
        let actions = Actions {
            hwnd: 0,
            queue: Arc::default(),
        };
        let host = Rc::new_cyclic(|me| Host {
            me: me.clone(),
            hwnd: Cell::default(),
            rt: RefCell::new(Runtime::new(
                app,
                text,
                Box::new(Clipboard {
                    hwnd: HWND::default(),
                    private: options.private,
                    secret: false,
                }),
            )),
            stage: RefCell::default(),
            clock: RefCell::default(),
            access: RefCell::default(),
            actions,
            title: RefCell::new(options.title.clone()),
            look: Cell::new(options.appearance),
            min: options.min,
            scale: Cell::new(1.0),
            scheduled: Cell::default(),
            last_frame: Cell::new(Instant::now()),
            published: Cell::new(Instant::now()),
            armed: Cell::default(),
            editing: Cell::new(true),
            swallow: Cell::default(),
            surrogate: Cell::default(),
            click: Cell::default(),
            wheel: Cell::new(system::wheel_step()),
            full: Cell::default(),
        });
        host.rt.borrow_mut().set_blink(system::caret_blink());
        // SAFETY: Plain queries and changes of a window that belongs to this thread.
        unsafe {
            let scale = GetDpiForSystem().max(96) as f32 / 96.0;
            let at = options.at.unwrap_or((CW_USEDEFAULT, CW_USEDEFAULT));
            // Not WS_EX_NOREDIRECTIONBITMAP: Chromium's software fallback paints its
            // child windows with GDI.
            let hwnd = proc::create(
                &Spec {
                    class: options.class,
                    title: &options.title,
                    ex: WINDOW_EX_STYLE(0),
                    style: WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                    at,
                    size: (
                        px(options.size.w * scale).min(GetSystemMetrics(SM_CXSCREEN) * 9 / 10),
                        px(options.size.h * scale).min(GetSystemMetrics(SM_CYSCREEN) * 9 / 10),
                    ),
                    parent: None,
                },
                host.clone(),
            )?;
            host.start(hwnd)?;
        }
        Ok(Self(host))
    }

    pub fn hwnd(&self) -> isize {
        self.0.hwnd.get().0 as isize
    }

    pub fn show(&self) {
        // SAFETY: The window belongs to this thread.
        unsafe {
            let _ = ShowWindow(self.0.hwnd.get(), SW_SHOWNORMAL);
        }
    }

    /// Runs application code that can send messages, then shows the result.
    pub fn with<R>(&self, f: impl FnOnce(&mut A, &mut Cx<A::Msg>) -> R) -> R {
        let result = self.0.rt.borrow_mut().with(f);
        self.0.after();
        result
    }

    pub fn read<R>(&self, f: impl FnOnce(&A) -> R) -> R {
        f(&self.0.rt.borrow().app)
    }

    pub fn copy(&self, text: &str) {
        self.0.rt.borrow_mut().copy(text);
    }

    /// Copies a secret for a while. False means that nothing was copied.
    pub fn copy_secret(&self, text: &str, keep: Duration) -> bool {
        let copied = self.0.rt.borrow_mut().copy_secret(text, keep);
        self.0.after();
        copied
    }

    /// Size of the client area in device-independent pixels, and the scale factor.
    pub fn client(&self) -> (Size, f32) {
        (self.0.rt.borrow().ui.window(), self.0.scale.get())
    }

    pub fn set_title(&self, title: &str) {
        if *self.0.title.borrow() == title {
            return;
        }
        title.clone_into(&mut self.0.title.borrow_mut());
        // SAFETY: The string is alive during the call.
        let _ = unsafe { SetWindowTextW(self.0.hwnd.get(), &HSTRING::from(title)) };
    }

    pub fn set_appearance(&self, look: Appearance) {
        if self.0.look.replace(look) != look {
            self.0.decorate();
        }
    }

    /// Fills the monitor the window is on, or returns to the place it had before.
    pub fn set_fullscreen(&self, on: bool) {
        self.0.set_fullscreen(on);
    }

    pub fn focus(&self) {
        // SAFETY: The window belongs to this thread.
        let _ = unsafe { SetFocus(Some(self.0.hwnd.get())) };
    }

    /// Draws now instead of with the next frame.
    pub fn flush(&self) {
        self.0.render();
    }

    pub fn destroy(&self) {
        let hwnd = self.0.hwnd.get();
        if !hwnd.is_invalid() {
            // Windows would keep a copied secret, and no longer say whose it was.
            self.0.rt.borrow_mut().forget_secret();
            // SAFETY: Only this object destroys the window, on its own thread.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }
}

impl<A: App> Drop for Window<A> {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn cursor(shape: Cursor) -> PCWSTR {
    match shape {
        Cursor::Arrow => IDC_ARROW,
        Cursor::Text => IDC_IBEAM,
        Cursor::ResizeX => IDC_SIZEWE,
        Cursor::Hand => IDC_HAND,
    }
}

fn down(key: VIRTUAL_KEY) -> bool {
    // SAFETY: Reads the key state of this thread's input queue.
    unsafe { GetKeyState(key.0.into()) < 0 }
}

fn coordinates(lp: LPARAM) -> POINT {
    POINT {
        x: i32::from(lp.0 as i16),
        y: i32::from((lp.0 >> 16) as i16),
    }
}

/// Edges of the monitor where an automatically hidden taskbar waits.
fn hidden_bars(monitor: RECT) -> [bool; 4] {
    [ABE_LEFT, ABE_TOP, ABE_RIGHT, ABE_BOTTOM].map(|edge| {
        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            uEdge: edge,
            rc: monitor,
            ..Default::default()
        };
        // SAFETY: The structure is live and carries its size.
        unsafe { SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut data) != 0 }
    })
}

impl<A: App> Host<A> {
    fn start(&self, hwnd: HWND) -> Result<()> {
        self.hwnd.set(hwnd);
        self.clock.replace(Some(Clock::new(hwnd, FRAME)));
        let actions = Actions {
            hwnd: hwnd.0 as isize,
            queue: self.actions.queue.clone(),
        };
        self.access
            .replace(Some(Adapter::new(hwnd, false, actions)));
        self.rt.borrow_mut().set_clipboard_window(hwnd.0 as isize);
        self.decorate();
        // Windows sizes a new window with its own title bar, and asks for the frame that
        // replaces it only when told that the frame changed.
        // SAFETY: Changes this thread's own window.
        unsafe {
            let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(hwnd, None, 0, 0, 0, 0, keep | SWP_FRAMECHANGED)?;
        }
        self.stage.replace(Some(self.build_stage()?));
        self.measure();
        self.render();
        Ok(())
    }

    fn build_stage(&self) -> Result<Stage> {
        let owner: Weak<dyn Owner> = self.me.clone();
        Stage::new(Gfx::new()?, self.hwnd.get(), owner)
    }

    fn decorate(&self) {
        let look = self.look.get();
        let dark = windows::core::BOOL::from(look.dark);
        // SAFETY: Attributes are read during the calls. Older systems reject unknown
        // ones, which leaves their default look.
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.hwnd.get(),
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                size_of_val(&dark) as u32,
            );
            let _ = InvalidateRect(Some(self.hwnd.get()), None, true);
        }
    }

    fn maximized(&self) -> bool {
        // SAFETY: The window belongs to this thread.
        self.full.get().is_none() && unsafe { IsZoomed(self.hwnd.get()).as_bool() }
    }

    fn set_fullscreen(&self, on: bool) {
        if self.full.get().is_some() == on {
            return;
        }
        let hwnd = self.hwnd.get();
        // SAFETY: Changes style and place of this thread's own window. The structure is
        // live and carries its size. No borrow is held, because messages arrive meanwhile.
        unsafe {
            if on {
                let style = WINDOW_STYLE(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32);
                let mut place = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                if GetWindowPlacement(hwnd, &mut place).is_err() {
                    return;
                }
                self.full.set(Some((style, place)));
                let bare = style & !(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE);
                SetWindowLongPtrW(hwnd, GWL_STYLE, bare.0 as isize);
                self.fill_monitor();
            } else if let Some((style, place)) = self.full.take() {
                SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !WS_MAXIMIZE).0 as isize);
                let _ = SetWindowPlacement(hwnd, &place);
                let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, keep | SWP_FRAMECHANGED);
            }
        }
        if self.measure() {
            self.render();
        }
    }

    fn fill_monitor(&self) {
        let r = self.monitor().rcMonitor;
        // SAFETY: Moves this thread's own window.
        let _ = unsafe {
            SetWindowPos(
                self.hwnd.get(),
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
        };
    }

    /// Thickness of the invisible resize border in physical pixels.
    fn border(&self) -> i32 {
        // SAFETY: Plain queries.
        unsafe {
            let dpi = GetDpiForWindow(self.hwnd.get()).max(96);
            GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi)
                + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
        }
    }

    fn monitor(&self) -> MONITORINFO {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: The structure is live and carries its size.
        unsafe {
            let monitor = MonitorFromWindow(self.hwnd.get(), MONITOR_DEFAULTTONEAREST);
            let _ = GetMonitorInfoW(monitor, &mut info);
        }
        info
    }

    /// Takes over size, scale and screen area. Returns false while minimized.
    fn measure(&self) -> bool {
        let hwnd = self.hwnd.get();
        let mut client = RECT::default();
        let mut origin = POINT::default();
        // SAFETY: Outputs are live locals.
        let scale = unsafe {
            let _ = GetClientRect(hwnd, &mut client);
            let _ = ClientToScreen(hwnd, &mut origin);
            GetDpiForWindow(hwnd).max(96) as f32 / 96.0
        };
        self.scale.set(scale);
        // SAFETY: The window belongs to this thread.
        if client.right <= 0 || client.bottom <= 0 || unsafe { IsIconic(hwnd) }.as_bool() {
            return false;
        }
        let work = self.monitor().rcWork;
        let screen = rect(
            (work.left - origin.x) as f32 / scale,
            (work.top - origin.y) as f32 / scale,
            (work.right - work.left) as f32 / scale,
            (work.bottom - work.top) as f32 / scale,
        );
        if let Ok(mut rt) = self.rt.try_borrow_mut() {
            rt.set_maximized(self.maximized());
            rt.set_window(
                size(client.right as f32 / scale, client.bottom as f32 / scale),
                scale,
                screen,
            );
        }
        true
    }

    fn enter<R>(&self, f: impl FnOnce(&mut Runtime<A>) -> R) -> Option<R> {
        let result = f(&mut *self.rt.try_borrow_mut().ok()?);
        self.after();
        Some(result)
    }

    /// Carries out effects with no borrow held, then schedules a frame if needed.
    fn after(&self) {
        loop {
            let Ok(mut rt) = self.rt.try_borrow_mut() else {
                return;
            };
            let effects = rt.take_effects();
            drop(rt);
            if effects.is_empty() {
                break;
            }
            effects.into_iter().for_each(|e| self.carry_out(e));
        }
        let (needs, wake) = {
            let rt = self.rt.borrow();
            (rt.needs_frame(), rt.next_wake())
        };
        if needs {
            self.schedule();
        }
        self.arm(wake);
    }

    fn carry_out(&self, effect: Effect) {
        let hwnd = self.hwnd.get();
        // SAFETY: All calls act on this thread's own window.
        unsafe {
            match effect {
                Effect::TakeKeyboard => {
                    let _ = SetFocus(Some(hwnd));
                }
                Effect::Minimize => {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
                Effect::ToggleMaximize => {
                    let _ = ShowWindow(
                        hwnd,
                        if self.maximized() {
                            SW_RESTORE
                        } else {
                            SW_MAXIMIZE
                        },
                    );
                }
                Effect::CloseWindow => {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                Effect::SystemMenu(at) => self.system_menu(at),
            }
        }
    }

    fn system_menu(&self, at: Point) {
        let hwnd = self.hwnd.get();
        let scale = self.scale.get();
        let mut p = POINT {
            x: px(at.x * scale),
            y: px(at.y * scale),
        };
        let max = self.maximized();
        // SAFETY: The system menu belongs to the window. The chosen command is posted, so
        // no borrow is held while the menu runs its own message loop.
        unsafe {
            let _ = ClientToScreen(hwnd, &mut p);
            let menu = GetSystemMenu(hwnd, false);
            for (command, on) in [
                (SC_RESTORE, max),
                (SC_MOVE, !max),
                (SC_SIZE, !max),
                (SC_MAXIMIZE, !max),
            ] {
                let state = if on { MF_ENABLED } else { MF_GRAYED };
                let _ = EnableMenuItem(menu, command, MF_BYCOMMAND | state);
            }
            let chosen = TrackPopupMenu(menu, TPM_RETURNCMD, p.x, p.y, None, hwnd, None);
            if chosen.0 != 0 {
                let _ = PostMessageW(
                    Some(hwnd),
                    WM_SYSCOMMAND,
                    WPARAM(chosen.0 as usize),
                    LPARAM(0),
                );
            }
        }
    }

    /// Several changes in one refresh interval share a frame.
    fn schedule(&self) {
        if self.scheduled.replace(true) {
            return;
        }
        if self.last_frame.get().elapsed() < Duration::from_millis(4) {
            if let Some(clock) = &mut *self.clock.borrow_mut() {
                clock.request();
            }
        } else {
            // SAFETY: Posts to this thread's own window.
            let _ = unsafe { PostMessageW(Some(self.hwnd.get()), FRAME, WPARAM(0), LPARAM(0)) };
        }
    }

    fn arm(&self, wake: Option<Instant>) {
        if self.armed.replace(wake) == wake {
            return;
        }
        // SAFETY: The timer belongs to this window and only posts messages.
        unsafe {
            match wake {
                Some(at) => {
                    let ms = at.saturating_duration_since(Instant::now()).as_millis() as u32;
                    SetTimer(Some(self.hwnd.get()), WAKE, ms + 1, None);
                }
                None => {
                    let _ = KillTimer(Some(self.hwnd.get()), WAKE);
                }
            }
        }
    }

    fn render(&self) {
        self.scheduled.set(false);
        let scale = self.scale.get();
        let (frames, moving, wake, editing, caret) = {
            let Ok(mut rt) = self.rt.try_borrow_mut() else {
                return;
            };
            rt.frame(Instant::now());
            let frames = rt.ui.take_layers();
            let editing = rt.is_editing();
            (
                frames,
                rt.is_moving(),
                rt.next_wake(),
                rt.composes(),
                editing.then(|| rt.ui.caret_rect()).flatten(),
            )
        };
        self.last_frame.set(Instant::now());
        self.show_frames(frames, scale);
        if self.editing.replace(editing) != editing {
            ime::enable(self.hwnd.get(), editing);
        }
        if let Some(caret) = caret {
            self.caret(caret);
        }
        if moving {
            self.scheduled.set(true);
            if let Some(clock) = &mut *self.clock.borrow_mut() {
                clock.request();
            }
        }
        // A page can load for a long time. What changed must not wait until it is done.
        if !moving || self.published.get().elapsed() >= PUBLISH {
            self.publish();
        }
        self.arm(wake);
        self.after_frame();
    }

    /// Settling a frame can produce effects, for example when a focused element is gone.
    fn after_frame(&self) {
        let pending = self
            .rt
            .try_borrow()
            .is_ok_and(|rt| rt.has_effects() || (rt.needs_frame() && !rt.is_moving()));
        if pending {
            self.after();
        }
    }

    fn show_frames(&self, frames: Vec<Frame>, scale: f32) {
        let Ok(mut stage) = self.stage.try_borrow_mut() else {
            return;
        };
        let shown = match &mut *stage {
            Some(stage) => stage.present(frames, scale),
            None => return,
        };
        if shown.is_err() {
            // The device is gone, for example after a driver update. Start again with a
            // new one, which draws everything.
            *stage = None;
            *stage = self.build_stage().ok();
            drop(stage);
            if let Ok(mut rt) = self.rt.try_borrow_mut() {
                rt.invalidate();
            }
            self.scheduled.set(true);
            if let Some(clock) = &mut *self.clock.borrow_mut() {
                clock.request();
            }
        }
    }

    fn caret(&self, caret: Rect) {
        let s = self.scale.get();
        let area = RECT {
            left: px(caret.x * s),
            top: px(caret.y * s),
            right: px(caret.right() * s),
            bottom: px(caret.bottom() * s),
        };
        ime::place(self.hwnd.get(), area);
    }

    /// Tells assistive technology what changed, if there is any.
    fn publish(&self) {
        self.published.set(Instant::now());
        let events = {
            let Ok(mut adapter) = self.access.try_borrow_mut() else {
                return;
            };
            let Some(adapter) = &mut *adapter else { return };
            let rt = self.rt.borrow();
            adapter.update_if_active(|| rt.access_tree(&self.title.borrow()))
        };
        // Raising events calls back into the window.
        if let Some(events) = events {
            events.raise();
        }
    }

    fn perform(&self, request: ActionRequest) {
        let id = Id(request.target_node.0);
        if request.target_node == ROOT {
            return;
        }
        self.enter(|rt| match (request.action, request.data) {
            (Action::Click, _) => {
                rt.activate(id);
            }
            (Action::Focus, _) => rt.focus(id),
            (Action::ShowContextMenu, _) => {
                rt.open_menu(id);
            }
            (Action::SetValue, Some(ActionData::Value(text))) => {
                rt.set_text(id, &text);
            }
            (Action::SetValue, Some(ActionData::NumericValue(value))) => {
                rt.set_number(id, value);
            }
            (Action::Increment, _) => rt.step_number(id, true),
            (Action::Decrement, _) => rt.step_number(id, false),
            (Action::SetTextSelection, Some(ActionData::SetTextSelection(s))) => {
                rt.select_text(id, s.anchor.character_index, s.focus.character_index);
            }
            (Action::ScrollIntoView, _) => rt.show_element(id),
            _ => {}
        });
    }

    fn dip(&self, p: POINT) -> Point {
        let s = self.scale.get();
        point(p.x as f32 / s, p.y as f32 / s)
    }

    /// Client coordinates of this window from those of one of its popups.
    fn local(&self, source: HWND, p: POINT) -> Point {
        let mut p = [p];
        if source != self.hwnd.get() {
            // SAFETY: Converts one point between two live windows.
            unsafe { MapWindowPoints(Some(source), Some(self.hwnd.get()), &mut p) };
        }
        self.dip(p[0])
    }

    fn screen_point(&self, lp: LPARAM) -> Point {
        let mut p = coordinates(lp);
        // SAFETY: The output is a live local.
        let _ = unsafe { ScreenToClient(self.hwnd.get(), &mut p) };
        self.dip(p)
    }

    fn clicks(&self, button: Button, at: POINT) -> u32 {
        // SAFETY: Plain queries.
        let (time, limit, dx, dy) = unsafe {
            (
                GetMessageTime() as u32,
                GetDoubleClickTime(),
                GetSystemMetrics(SM_CXDOUBLECLK) / 2,
                GetSystemMetrics(SM_CYDOUBLECLK) / 2,
            )
        };
        let count = match self.click.get() {
            Some((then, p, b, n))
                if b == button
                    && time.wrapping_sub(then) <= limit
                    && (p.x - at.x).abs() <= dx
                    && (p.y - at.y).abs() <= dy =>
            {
                n + 1
            }
            _ => 1,
        };
        self.click.set(Some((time, at, button, count)));
        count
    }

    fn track_leave(&self, source: HWND, frame: bool) {
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: if frame {
                TME_LEAVE | TME_NONCLIENT
            } else {
                TME_LEAVE
            },
            hwndTrack: source,
            dwHoverTime: 0,
        };
        // SAFETY: The structure is live and carries its size.
        let _ = unsafe { TrackMouseEvent(&mut track) };
    }

    /// Leave messages can arrive after the pointer came back through another window.
    fn pointer_gone(&self) {
        let mut p = POINT::default();
        // SAFETY: Outputs are live locals.
        let inside = unsafe {
            GetCursorPos(&mut p).is_ok() && {
                let under = WindowFromPoint(p);
                under == self.hwnd.get()
                    || GetWindow(under, GW_OWNER).is_ok_and(|o| o == self.hwnd.get())
            }
        };
        if !inside {
            self.enter(Runtime::pointer_left);
        }
    }

    fn client_pointer(&self, source: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        const LEFT: usize = 1;
        let button = match msg {
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK => Button::Left,
            WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MBUTTONDBLCLK => Button::Middle,
            WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK => Button::Right,
            WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK if (wp.0 >> 16) & 0xffff == 1 => {
                Button::Back
            }
            _ => Button::Forward,
        };
        match msg {
            WM_MOUSEMOVE => {
                let at = self.local(source, coordinates(lp));
                self.track_leave(source, false);
                self.enter(|rt| {
                    if rt.is_pressed() && wp.0 & LEFT == 0 {
                        // The release happened outside, where nobody reported it.
                        rt.pointer_cancelled();
                    }
                    rt.pointer_moved(at);
                });
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN | WM_XBUTTONDOWN => {
                let raw = coordinates(lp);
                let clicks = self.clicks(button, raw);
                let at = self.local(source, raw);
                if button == Button::Left {
                    // SAFETY: Captures for a window of this thread. Released on button up.
                    unsafe { SetCapture(source) };
                }
                self.enter(|rt| rt.pointer_down(at, button, clicks, down(VK_SHIFT)));
            }
            WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP | WM_XBUTTONUP => {
                let at = self.local(source, coordinates(lp));
                self.enter(|rt| rt.pointer_up(at, button));
                if button == Button::Left {
                    // SAFETY: Ends the capture that the press began.
                    let _ = unsafe { ReleaseCapture() };
                }
            }
            WM_MOUSELEAVE => self.pointer_gone(),
            WM_CAPTURECHANGED => {
                self.enter(Runtime::pointer_cancelled);
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let at = self.screen_point(lp);
                let notches = f32::from((wp.0 >> 16) as i16) / 120.0;
                let by = notches * self.wheel.get();
                let sideways = msg == WM_MOUSEHWHEEL || down(VK_SHIFT);
                let delta = if msg == WM_MOUSEHWHEEL {
                    point(by, 0.0)
                } else if sideways {
                    point(-by, 0.0)
                } else {
                    point(0.0, -by)
                };
                let fine = notches.fract() != 0.0;
                self.enter(|rt| rt.wheel(at, delta, fine));
            }
            WM_SETCURSOR if lp.0 as u32 & 0xffff == HTCLIENT => {
                let shape = self.rt.try_borrow().map(|rt| rt.cursor()).ok()?;
                // SAFETY: System cursors are shared and never freed.
                unsafe { SetCursor(Some(LoadCursorW(None, cursor(shape)).ok()?)) };
                return Some(LRESULT(1));
            }
            _ => return None,
        }
        Some(LRESULT(isize::from(matches!(
            msg,
            WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK
        ))))
    }

    /// Caption buttons and the drag area live in the client area but behave like the
    /// parts of a standard frame, including Snap Layouts.
    fn frame_pointer(&self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let part = wp.0 as u32;
        let button = matches!(part, HTMINBUTTON | HTMAXBUTTON | HTCLOSE);
        let at = self.screen_point(lp);
        match msg {
            WM_NCMOUSEMOVE => {
                self.track_leave(self.hwnd.get(), true);
                self.enter(|rt| {
                    if rt.is_pressed() && !down(VK_LBUTTON) {
                        rt.pointer_cancelled();
                    }
                    rt.pointer_moved(at);
                });
                None
            }
            WM_NCMOUSELEAVE => {
                self.pointer_gone();
                None
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if button => {
                self.enter(|rt| rt.pointer_down(at, Button::Left, 1, false));
                Some(LRESULT(0))
            }
            WM_NCLBUTTONUP if button => {
                self.enter(|rt| rt.pointer_up(at, Button::Left));
                Some(LRESULT(0))
            }
            WM_NCLBUTTONDOWN => {
                self.enter(Runtime::dismiss_all);
                None
            }
            WM_NCRBUTTONDOWN if part == HTCAPTION => {
                self.enter(|rt| rt.pointer_down(at, Button::Right, 1, false));
                Some(LRESULT(0))
            }
            WM_NCRBUTTONUP if part == HTCAPTION => {
                let has_menu = self.enter(|rt| rt.pointer_up(at, Button::Right));
                (has_menu == Some(true)).then_some(LRESULT(0))
            }
            WM_NCMBUTTONDOWN if part == HTCAPTION => {
                self.enter(|rt| rt.pointer_down(at, Button::Middle, 1, false));
                Some(LRESULT(0))
            }
            WM_NCMBUTTONUP if part == HTCAPTION => {
                self.enter(|rt| rt.pointer_up(at, Button::Middle));
                Some(LRESULT(0))
            }
            WM_NCXBUTTONUP => {
                let button = if (wp.0 >> 16) & 0xffff == 1 {
                    Button::Back
                } else {
                    Button::Forward
                };
                self.enter(|rt| rt.pointer_up(at, button));
                Some(LRESULT(1))
            }
            _ => None,
        }
    }

    fn hit_test(&self, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if self.full.get().is_some() {
            return LRESULT(HTCLIENT as isize);
        }
        let hwnd = self.hwnd.get();
        // SAFETY: Windows knows the left, right and bottom borders best.
        let standard = unsafe { DefWindowProcW(hwnd, WM_NCHITTEST, wp, lp) };
        if standard.0 != HTCLIENT as isize {
            return standard;
        }
        let at = self.screen_point(lp);
        // The title bar is gone, so the top border is part of the client area.
        let grip = self.border() as f32 / self.scale.get();
        if at.y < grip && !self.maximized() {
            return LRESULT(HTTOP as isize);
        }
        let region = self
            .rt
            .try_borrow()
            .map_or(Region::Client, |rt| rt.region(at));
        LRESULT(match region {
            Region::Client => HTCLIENT,
            Region::Caption => HTCAPTION,
            Region::Minimize => HTMINBUTTON,
            Region::Maximize => HTMAXBUTTON,
            Region::Close => HTCLOSE,
        } as isize)
    }

    /// Tells Windows, and through it UI Automation, where the caption buttons really are.
    fn title_bar(&self, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: Windows supplies a TITLEBARINFOEX for this message, and
        // DefWindowProc fills in the state of each part first.
        unsafe {
            let result = DefWindowProcW(self.hwnd.get(), WM_GETTITLEBARINFOEX, wp, lp);
            let info = &mut *(lp.0 as *mut TITLEBARINFOEX);
            let Ok(rt) = self.rt.try_borrow() else {
                return result;
            };
            let parts = [
                (2, Region::Minimize),
                (3, Region::Maximize),
                (5, Region::Close),
            ];
            for (part, region) in parts {
                let Some(area) = rt.region_rect(region) else {
                    continue;
                };
                let s = self.scale.get();
                let mut corners = [
                    POINT {
                        x: px(area.x * s),
                        y: px(area.y * s),
                    },
                    POINT {
                        x: px(area.right() * s),
                        y: px(area.bottom() * s),
                    },
                ];
                MapWindowPoints(Some(self.hwnd.get()), None, &mut corners);
                info.rgrect[part] = RECT {
                    left: corners[0].x,
                    top: corners[0].y,
                    right: corners[1].x,
                    bottom: corners[1].y,
                };
            }
            result
        }
    }

    /// Keeps the standard borders on three sides and removes the title bar.
    fn frame_size(&self, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if self.full.get().is_some() {
            return LRESULT(0);
        }
        // SAFETY: With wParam TRUE, lParam points to NCCALCSIZE_PARAMS for this call.
        unsafe {
            let area = &mut (*(lp.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0];
            let top = area.top;
            let result = DefWindowProcW(self.hwnd.get(), WM_NCCALCSIZE, wp, lp);
            if result.0 != 0 {
                return result;
            }
            area.top = top;
            if self.maximized() {
                // A maximized window reaches over the edge of the screen by its border.
                area.top += self.border();
                let bars = hidden_bars(self.monitor().rcMonitor);
                // One free pixel row lets the pointer reach a hidden taskbar.
                area.left += i32::from(bars[0]);
                area.top += i32::from(bars[1]);
                area.right -= i32::from(bars[2]);
                area.bottom -= i32::from(bars[3]);
            }
        }
        LRESULT(0)
    }

    fn key(&self, wp: WPARAM) -> bool {
        let key = Key {
            code: wp.0 as u32,
            ctrl: down(VK_CONTROL),
            shift: down(VK_SHIFT),
            alt: down(VK_MENU),
        };
        let used = self.enter(|rt| rt.key(key)).unwrap_or(false);
        self.swallow.set(used);
        used
    }

    fn character(&self, wp: WPARAM) {
        if self.swallow.get() {
            return;
        }
        let unit = wp.0 as u16;
        let units = match unit {
            0xd800..=0xdbff => {
                self.surrogate.set(unit);
                return;
            }
            0xdc00..=0xdfff => vec![self.surrogate.take(), unit],
            _ => vec![unit],
        };
        if let Ok(text) = String::from_utf16(&units) {
            self.enter(|rt| rt.text(&text));
        }
    }

    fn object(&self, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let answer = {
            let mut adapter = self.access.try_borrow_mut().ok()?;
            let mut source = Source(|| {
                let rt = self.rt.try_borrow().ok()?;
                Some(rt.access_tree(&self.title.borrow()))
            });
            adapter.as_mut()?.handle_wm_getobject(wp, lp, &mut source)
        };
        // Handing the provider to UI Automation can call back into the window.
        answer.map(Into::into)
    }

    fn close(&self) {
        self.arm(None);
        self.clock.replace(None);
        self.stage.replace(None);
        self.access.replace(None);
        self.hwnd.set(HWND::default());
    }
}

impl<A: App> Owner for Host<A> {
    fn pointer(&self, source: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        self.client_pointer(source, msg, wp, lp)
    }
}

impl<A: App> Proc for Host<A> {
    fn message(&self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if self.hwnd.get().is_invalid() {
            // Messages during creation. The frame must be right from the start.
            if msg == WM_NCCALCSIZE && wp.0 != 0 {
                self.hwnd.set(hwnd);
                let result = self.frame_size(wp, lp);
                self.hwnd.set(HWND::default());
                return Some(result);
            }
            return None;
        }
        match msg {
            WM_NCCALCSIZE if wp.0 != 0 => Some(self.frame_size(wp, lp)),
            WM_NCHITTEST => Some(self.hit_test(wp, lp)),
            WM_GETTITLEBARINFOEX if lp.0 != 0 => Some(self.title_bar(wp, lp)),
            // SAFETY: Suppresses the classic frame that Windows would draw here.
            WM_NCACTIVATE => Some(unsafe { DefWindowProcW(hwnd, msg, wp, LPARAM(-1)) }),
            WM_NCMOUSEMOVE..=WM_NCXBUTTONDBLCLK | WM_NCMOUSELEAVE => {
                self.frame_pointer(msg, wp, lp)
            }
            WM_ACTIVATE => {
                self.enter(|rt| rt.foreground(wp.0 & 0xffff != 0));
                None
            }
            WM_SETFOCUS => {
                if let Some(adapter) = &mut *self.access.borrow_mut()
                    && let Some(events) = adapter.update_window_focus_state(true)
                {
                    events.raise();
                }
                self.enter(|rt| rt.keyboard(true, false));
                Some(LRESULT(0))
            }
            WM_KILLFOCUS => {
                // SAFETY: Compares two window handles.
                let inside = unsafe { IsChild(hwnd, HWND(wp.0 as _)) }.as_bool();
                if let Some(adapter) = &mut *self.access.borrow_mut()
                    && let Some(events) = adapter.update_window_focus_state(false)
                {
                    events.raise();
                }
                self.enter(|rt| rt.keyboard(false, inside));
                Some(LRESULT(0))
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => self.key(wp).then_some(LRESULT(0)),
            WM_CHAR => {
                self.character(wp);
                Some(LRESULT(0))
            }
            // Without this, Alt with an unused letter beeps after a shortcut was used.
            WM_SYSCHAR if self.swallow.get() => Some(LRESULT(0)),
            WM_CONTEXTMENU => Some(LRESULT(0)),
            WM_IME_SETCONTEXT => {
                // The composition is drawn inside the field.
                let shown = lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as i32 as isize);
                // SAFETY: Forwards the message without the default composition window.
                Some(unsafe { DefWindowProcW(hwnd, msg, wp, LPARAM(shown)) })
            }
            WM_IME_STARTCOMPOSITION => Some(LRESULT(0)),
            WM_IME_ENDCOMPOSITION => {
                self.enter(|rt| rt.compose(None));
                Some(LRESULT(0))
            }
            WM_IME_COMPOSITION => {
                use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_RESULTSTR};
                let flags = lp.0 as u32;
                if flags & GCS_RESULTSTR.0 != 0
                    && let Some(text) = ime::result(hwnd)
                {
                    self.enter(|rt| {
                        rt.compose(None);
                        rt.text(&text);
                    });
                }
                if flags & GCS_COMPSTR.0 != 0 {
                    let preedit = ime::preedit(hwnd);
                    self.enter(|rt| rt.compose(preedit));
                }
                Some(LRESULT(0))
            }
            WM_SIZE => {
                if self.measure() {
                    self.render();
                }
                Some(LRESULT(0))
            }
            WM_MOVE => {
                self.measure();
                None
            }
            WM_ENTERSIZEMOVE => {
                self.enter(Runtime::dismiss_all);
                None
            }
            WM_GETMINMAXINFO => {
                // SAFETY: Windows supplies a writable MINMAXINFO for this message.
                let info = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
                let s = self.scale.get();
                let edge = self.border();
                info.ptMinTrackSize = POINT {
                    x: px(self.min.w * s) + edge * 2,
                    y: px(self.min.h * s) + edge,
                };
                Some(LRESULT(0))
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED if self.full.get().is_some() => {
                self.fill_monitor();
                if self.measure() {
                    self.render();
                }
                Some(LRESULT(0))
            }
            WM_DPICHANGED => {
                // SAFETY: Windows suggests a rectangle for the new scale. WM_SIZE follows.
                unsafe {
                    let r = *(lp.0 as *const RECT);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                if self.measure() {
                    self.render();
                }
                Some(LRESULT(0))
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
                self.wheel.set(system::wheel_step());
                self.enter(|rt| {
                    rt.set_blink(system::caret_blink());
                    rt.event(Event::SystemChanged);
                });
                None
            }
            WM_ERASEBKGND => {
                let color = self.look.get().background.to_hex();
                let bgr = (color & 0xff) << 16 | (color & 0xff00) | color >> 16;
                let mut area = RECT::default();
                // SAFETY: The device context is valid for this message. The brush is
                // created and deleted here.
                unsafe {
                    let _ = GetClientRect(hwnd, &mut area);
                    let brush = CreateSolidBrush(COLORREF(bgr));
                    FillRect(HDC(wp.0 as _), &area, brush);
                    let _ = DeleteObject(brush.into());
                }
                Some(LRESULT(1))
            }
            WM_TIMER if wp.0 == WAKE => {
                self.armed.set(None);
                self.enter(|rt| rt.tick(Instant::now()));
                Some(LRESULT(0))
            }
            FRAME => {
                if self.scheduled.get() {
                    self.render();
                }
                Some(LRESULT(0))
            }
            ACCESS => {
                loop {
                    let next = self
                        .actions
                        .queue
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .pop_front();
                    let Some(request) = next else { break };
                    self.perform(request);
                }
                Some(LRESULT(0))
            }
            WM_GETOBJECT => self.object(wp, lp),
            WM_CLOSE => {
                self.enter(|rt| rt.event(Event::CloseRequested));
                Some(LRESULT(0))
            }
            WM_DESTROY => {
                self.close();
                None
            }
            _ => self.client_pointer(hwnd, msg, wp, lp),
        }
    }
}
