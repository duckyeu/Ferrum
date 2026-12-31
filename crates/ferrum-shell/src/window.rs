use crate::{
    layout::{Interaction, LayoutContext},
    menu,
    paint::Painter,
    platform::{self, EditStyle},
    scene::{Action, Palette, Scene},
};
use ferrum_contract::{Bounds, Command, CommandSink, Layout, Page, Snapshot, TabId};
use std::cell::{Cell, RefCell};
use std::io;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{
                EM_LIMITTEXT, EM_SETCUEBANNER, EM_SETSEL, TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW,
                TTM_POP, TTM_UPDATETIPTEXTW, TTS_NOPREFIX, TTTOOLINFOW, WM_MOUSELEAVE,
            },
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const CLASS: *const u16 = w!("Ferrum.BrowserWindow");
const ADDRESS: usize = 1001;
const SEARCH: usize = 1002;

pub struct Window(Rc<State>);

struct State {
    hwnd: Cell<HWND>,
    address: Cell<HWND>,
    search: Cell<HWND>,
    emit: CommandSink,
    view: RefCell<Snapshot>,
    input: RefCell<Interaction>,
    scene: RefCell<Scene>,
    palette: Cell<Palette>,
    style: RefCell<EditStyle>,
    painter: RefCell<Option<Painter>>,
    dpi: Cell<u32>,
    width: Cell<i32>,
    height: Cell<i32>,
    editing: Cell<bool>,
    updating: Cell<bool>,
    pressed: RefCell<Option<(Action, i32, i32)>>,
    tooltip: Cell<HWND>,
    hint: RefCell<Vec<u16>>,
    last_bounds: Cell<Option<Bounds>>,
    last_search: Cell<Option<Bounds>>,
    last_address: Cell<Option<Bounds>>,
}

impl Window {
    pub fn create(view: &Snapshot, emit: CommandSink) -> io::Result<Self> {
        let colors = platform::palette(view.settings.theme);
        let painter =
            Painter::new().map_err(|_| io::Error::other("Direct2D initialization failed"))?;
        let state = Rc::new(State {
            hwnd: Cell::new(null_mut()),
            address: Cell::new(null_mut()),
            search: Cell::new(null_mut()),
            emit,
            view: RefCell::new(view.clone()),
            input: RefCell::new(Interaction {
                reveal_active: true,
                ..Default::default()
            }),
            scene: RefCell::new(Scene::default()),
            palette: Cell::new(colors),
            style: RefCell::new(EditStyle::new(96, colors)),
            painter: RefCell::new(Some(painter)),
            dpi: Cell::new(96),
            width: Cell::new(1),
            height: Cell::new(1),
            editing: Cell::new(false),
            updating: Cell::new(false),
            pressed: RefCell::new(None),
            tooltip: Cell::new(null_mut()),
            hint: RefCell::new(vec![0]),
            last_bounds: Cell::new(None),
            last_search: Cell::new(None),
            last_address: Cell::new(None),
        });
        // SAFETY: All HWNDs are created and destroyed on the owning thread. The
        // Rc allocation passed to WM_NCCREATE stays alive through WM_NCDESTROY.
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(io::Error::last_os_error());
            }
            let display_dpi = windows_sys::Win32::UI::HiDpi::GetDpiForSystem().max(96) as i32;
            let width = (1200 * display_dpi / 96)
                .min(GetSystemMetrics(SM_CXSCREEN) * 9 / 10)
                .max(640);
            let height = (830 * display_dpi / 96)
                .min(GetSystemMetrics(SM_CYSCREEN) * 9 / 10)
                .max(420);
            let hwnd = CreateWindowExW(
                0,
                CLASS,
                w!("Ferrum"),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                width,
                height,
                null_mut(),
                null_mut(),
                instance,
                Rc::as_ptr(&state).cast(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let window = Self(state);
            for (id, field) in [(ADDRESS, &window.0.address), (SEARCH, &window.0.search)] {
                let edit = CreateWindowExW(
                    0,
                    w!("EDIT"),
                    null(),
                    WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                    0,
                    0,
                    1,
                    1,
                    hwnd,
                    id as HMENU,
                    instance,
                    null(),
                );
                if edit.is_null() {
                    return Err(io::Error::last_os_error());
                }
                field.set(edit);
                if SetWindowSubclass(edit, Some(edit_proc), id, Rc::as_ptr(&window.0) as usize) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                SendMessageW(edit, EM_LIMITTEXT, 8192, 0);
            }
            let tooltip = CreateWindowExW(
                WS_EX_TOPMOST,
                w!("tooltips_class32"),
                null(),
                WS_POPUP | TTS_NOPREFIX,
                0,
                0,
                0,
                0,
                hwnd,
                null_mut(),
                instance,
                null(),
            );
            window.0.tooltip.set(tooltip);
            window.0.tooltip_text("", TTM_ADDTOOLW);
            window.0.apply_theme();
            window.0.on_size();
            window.0.refresh_text(true);
            Ok(window)
        }
    }

    pub fn hwnd(&self) -> isize {
        self.0.hwnd.get() as isize
    }

    pub fn content_bounds(&self) -> Bounds {
        self.0.scene.borrow().content.pixels(self.0.dpi.get())
    }

    pub fn show(&self) {
        // SAFETY: The registered top-level HWND belongs to this Window.
        unsafe {
            ShowWindow(self.0.hwnd.get(), SW_SHOWNORMAL);
            UpdateWindow(self.0.hwnd.get());
        }
    }

    pub fn update(&mut self, snapshot: &Snapshot) {
        let (changed, theme, old_page) = {
            let old = self.0.view.borrow();
            (
                old.active != snapshot.active
                    || old.settings.layout != snapshot.settings.layout
                    || old.tabs.len() != snapshot.tabs.len(),
                old.settings.theme != snapshot.settings.theme,
                old.selected().map(|t| t.page),
            )
        };
        let page_changed = old_page != snapshot.selected().map(|t| t.page);
        let selection_changed = self.0.view.borrow().active != snapshot.active;
        self.0.view.replace(snapshot.clone());
        if changed {
            self.0.input.borrow_mut().reveal_active = true;
        }
        if theme {
            self.0.apply_theme();
        }
        if selection_changed || page_changed {
            let mut input = self.0.input.borrow_mut();
            input.filter.clear();
            input.page_offset = 0;
            input.keyboard = None;
            self.0.editing.set(false);
        }
        self.0.refresh_text(selection_changed || page_changed);
        self.0.reflow();
    }

    pub fn focus_address(&mut self) {
        self.0.focus_edit(ADDRESS);
    }

    pub fn focus_content(&self) {
        if self.0.scene.borrow().search.is_some() {
            self.0.focus_edit(SEARCH);
        } else {
            // SAFETY: The window lives on this thread.
            unsafe {
                SetFocus(self.0.hwnd.get());
            }
        }
    }

    pub fn destroy(&mut self) {
        let hwnd = self.0.hwnd.get();
        if !hwnd.is_null() {
            // SAFETY: Only this owner destroys the HWND. WM_NCDESTROY clears it.
            unsafe {
                DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.destroy();
    }
}

impl State {
    fn apply_theme(&self) {
        let hwnd = self.hwnd.get();
        // SAFETY: Queried while the top-level window exists.
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        self.dpi.set(dpi);
        let c = platform::palette(self.view.borrow().settings.theme);
        self.palette.set(c);
        platform::caption(hwnd, c);
        let style = EditStyle::new(dpi, c);
        style.assign(self.address.get());
        style.assign(self.search.get());
        self.style.replace(style);
    }

    fn logical(&self, n: i32) -> i32 {
        (n * 96 + self.dpi.get() as i32 / 2) / self.dpi.get() as i32
    }

    fn on_size(&self) {
        let mut r = RECT::default();
        // SAFETY: The output rectangle is live for this call.
        if unsafe { GetClientRect(self.hwnd.get(), &mut r) } == 0 || r.right == 0 || r.bottom == 0 {
            return;
        }
        self.width.set(r.right);
        self.height.set(r.bottom);
        if !self.search.get().is_null() {
            self.input.borrow_mut().reveal_active = true;
            self.reflow();
        }
    }

    fn reflow(&self) {
        if self.search.get().is_null() || self.hwnd.get().is_null() {
            return;
        }
        let scene = LayoutContext {
            view: &self.view.borrow(),
            input: &self.input.borrow(),
            width: self.logical(self.width.get()),
            height: self.logical(self.height.get()),
            colors: self.palette.get(),
        }
        .build();
        let dpi = self.dpi.get();
        let content = scene.content.pixels(dpi);
        let address = scene.address.pixels(dpi);
        let search = scene.search.map(|r| r.pixels(dpi));
        {
            let mut input = self.input.borrow_mut();
            input.reveal_active = false;
            input.first_tab = scene.start;
            input.page_offset = input.page_offset.clamp(0, scene.scroll_limit);
        }
        self.scene.replace(scene);
        // Never hold a mutable model borrow across a call back into Win32.
        for (hwnd, position, old) in [
            (self.address.get(), Some(address), &self.last_address),
            (self.search.get(), search, &self.last_search),
        ] {
            if old.replace(position) == position {
                continue;
            }
            // SAFETY: Both EDIT controls are children owned by this window.
            unsafe {
                if let Some(b) = position {
                    SetWindowPos(
                        hwnd,
                        HWND_TOP,
                        b.x,
                        b.y,
                        b.width,
                        b.height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                } else {
                    ShowWindow(hwnd, SW_HIDE);
                }
            }
        }
        if self.last_bounds.replace(Some(content)) != Some(content) {
            (self.emit)(Command::LayoutChanged);
        }
        // SAFETY: A null rectangle invalidates this HWND's client region.
        unsafe {
            InvalidateRect(self.hwnd.get(), null(), 0);
        }
    }

    fn paint(&self, dc: HDC) {
        let Ok(mut painter) = self.painter.try_borrow_mut() else {
            return;
        };
        if painter.is_none() {
            *painter = Painter::new().ok();
        }
        if let Some(active) = painter.as_mut()
            && active
                .draw(
                    dc,
                    self.width.get(),
                    self.height.get(),
                    self.dpi.get(),
                    &self.scene.borrow(),
                )
                .is_err()
        {
            // Direct2D targets become invalid on display/driver changes.
            *painter = None;
            // SAFETY: This message targets a live HWND.
            unsafe {
                InvalidateRect(self.hwnd.get(), null(), 0);
            }
        }
    }

    fn refresh_text(&self, reset: bool) {
        let view = self.view.borrow();
        let Some(tab) = view.selected() else { return };
        let caption = if view.private {
            format!("{}  —  Ferrum  ·  Private", tab.title)
        } else {
            format!("{}  —  Ferrum", tab.title)
        };
        let address = if tab.page == Page::NewTab {
            ""
        } else {
            tab.url.as_str()
        };
        self.updating.set(true);
        if (reset || !self.editing.get()) && platform::edit_text(self.address.get()) != address {
            platform::set_text(self.address.get(), address);
        }
        if reset {
            platform::set_text(self.search.get(), "");
            let cue = match tab.page {
                Page::Settings => w!("Search settings"),
                Page::Bookmarks => w!("Search bookmarks"),
                Page::History => w!("Search history"),
                _ => w!("Search or enter an address"),
            };
            // SAFETY: Cue text is a static UTF-16 literal copied by the native EDIT.
            unsafe {
                SendMessageW(self.search.get(), EM_SETCUEBANNER, 1, cue as isize);
                SendMessageW(
                    self.address.get(),
                    EM_SETCUEBANNER,
                    1,
                    w!("Search or enter an address") as isize,
                );
            }
        }
        if platform::edit_text(self.hwnd.get()) != caption {
            platform::set_text(self.hwnd.get(), &caption);
        }
        self.updating.set(false);
    }

    fn focus_edit(&self, id: usize) {
        let edit = if id == SEARCH {
            self.search.get()
        } else {
            self.address.get()
        };
        self.input.borrow_mut().keyboard = None;
        // SAFETY: The native edit is live and receives no borrowed data.
        unsafe {
            SetFocus(edit);
            SendMessageW(edit, EM_SETSEL, 0, -1);
        }
    }

    fn changed(&self, id: usize) {
        if self.updating.get() {
            return;
        }
        if id == ADDRESS {
            self.editing.set(true);
        }
        if id == SEARCH
            && self
                .view
                .borrow()
                .selected()
                .is_some_and(|t| t.page != Page::NewTab)
        {
            let filter = platform::edit_text(self.search.get());
            {
                let mut input = self.input.borrow_mut();
                input.filter = filter;
                input.page_offset = 0;
            }
            self.reflow();
        }
    }

    fn submit(&self, id: usize) {
        if id == SEARCH
            && self
                .view
                .borrow()
                .selected()
                .is_some_and(|t| t.page != Page::NewTab)
        {
            self.cycle_controls(false);
            return;
        }
        self.editing.set(false);
        let hwnd = if id == SEARCH {
            self.search.get()
        } else {
            self.address.get()
        };
        (self.emit)(Command::Submit(platform::edit_text(hwnd)));
    }

    fn scroll_tabs(&self, step: i32) {
        {
            let mut input = self.input.borrow_mut();
            input.first_tab = input.first_tab.saturating_add_signed(step as isize);
        }
        self.reflow();
    }

    fn issue(&self, action: Action) {
        match action {
            Action::Send(Command::ClearHistory) => {
                if platform::prompt(
                    self.hwnd.get(),
                    "Clear the Ferrum history list and recently closed tabs? This leaves cookies and open tabs in place.",
                ) {
                    (self.emit)(Command::ClearHistory);
                }
            }
            Action::Send(command) => (self.emit)(command),
            Action::Tab(id) => (self.emit)(Command::Select(id)),
            Action::ScrollTabs(step) => self.scroll_tabs(step),
            Action::Menu => self.show_menu(None),
            Action::Address => self.focus_edit(ADDRESS),
            Action::Search => self.focus_edit(SEARCH),
            Action::Resize => {}
        }
    }

    fn show_menu(&self, tab: Option<TabId>) {
        let view = self.view.borrow().clone();
        if let Some(command) = menu::open(self.hwnd.get(), &view, tab, platform::cursor()) {
            (self.emit)(command);
        }
    }

    fn cycle_controls(&self, reverse: bool) {
        let len = self.scene.borrow().hits.len();
        if len == 0 {
            return;
        }
        let current = self.input.borrow().keyboard;
        let mut index = if reverse {
            current.unwrap_or(0)
        } else {
            current.unwrap_or(len - 1)
        };
        for _ in 0..len {
            index = if reverse {
                (index + len - 1) % len
            } else {
                (index + 1) % len
            };
            if self.scene.borrow().hits[index].action != Action::Resize {
                break;
            }
        }
        self.input.borrow_mut().keyboard = Some(index);
        // SAFETY: Transfer keyboard focus back to the owner of the painted controls.
        unsafe {
            SetFocus(self.hwnd.get());
        }
        self.reflow();
    }

    fn key(&self, key: u32) -> bool {
        if let Some(command) = platform::keyboard(key) {
            (self.emit)(command);
            return true;
        }
        match key as u16 {
            VK_TAB => self.cycle_controls(shift_down()),
            VK_RETURN | VK_SPACE => {
                let target = self
                    .input
                    .borrow()
                    .keyboard
                    .and_then(|i| self.scene.borrow().hits.get(i).map(|h| h.action.clone()));
                if let Some(action) = target {
                    self.issue(action);
                } else {
                    return false;
                }
            }
            VK_ESCAPE => {
                self.input.borrow_mut().keyboard = None;
                (self.emit)(Command::FocusContent);
            }
            VK_APPS => self.show_menu(Some(self.view.borrow().active)),
            _ => return false,
        }
        true
    }

    fn hit(&self, x: i32, y: i32) -> Option<Action> {
        self.scene.borrow().hit(x, y).map(|hit| hit.action.clone())
    }

    fn tab_at(&self, x: i32, y: i32) -> Option<TabId> {
        match self.hit(x, y) {
            Some(Action::Tab(id) | Action::Send(Command::CloseTab(id))) => Some(id),
            _ => None,
        }
    }

    fn tooltip_text(&self, label: &str, message: u32) {
        let tip = self.tooltip.get();
        if tip.is_null() {
            return;
        }
        let previous = self.hint.replace(platform::wide(label));
        let mut info = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            hwnd: self.hwnd.get(),
            uId: self.hwnd.get() as usize,
            uFlags: TTF_IDISHWND | TTF_SUBCLASS,
            lpszText: self.hint.borrow_mut().as_mut_ptr(),
            ..Default::default()
        };
        // SAFETY: Both old and new backing strings remain valid throughout
        // the synchronous update. Windows destroys owned tips with the HWND.
        unsafe {
            SendMessageW(tip, TTM_POP, 0, 0);
            SendMessageW(tip, message, 0, (&raw mut info) as isize);
        }
        drop(previous);
    }

    fn pointer_move(&self, x: i32, y: i32) {
        let hwnd = self.hwnd.get();
        let before = self.input.borrow().hover;
        let action = self.hit(x, y);
        if before.is_none() {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: Track one leave event for this window's client area.
            unsafe {
                TrackMouseEvent(&mut track);
            }
        }
        let pressed = self.pressed.borrow().clone();
        if let Some((Action::Resize, _, _)) = pressed {
            let mut cfg = self.view.borrow().settings;
            let size = if cfg.layout == Layout::Right {
                self.logical(self.width.get()) - x
            } else {
                x
            };
            let size = size.clamp(160, 480) as u16;
            if cfg.sidebar_width != size {
                cfg.sidebar_width = size;
                (self.emit)(Command::SetSettings(cfg));
            }
        }
        let mut drag_changed = false;
        if let Some((Action::Tab(id), sx, sy)) = pressed
            && (sx.abs_diff(x) + sy.abs_diff(y) > 6)
        {
            let mut input = self.input.borrow_mut();
            drag_changed = input.drag.is_none();
            input.drag = Some(id);
        }
        let cursor = match action {
            Some(Action::Resize) => IDC_SIZEWE,
            Some(Action::Address | Action::Search) => IDC_IBEAM,
            _ => IDC_ARROW,
        };
        // SAFETY: All cursor IDs are system resources.
        unsafe {
            SetCursor(LoadCursorW(null_mut(), cursor));
        }
        let old = before.and_then(|(px, py)| self.hit(px, py));
        self.input.borrow_mut().hover = Some((x, y));
        if old != action || drag_changed {
            let label = self
                .scene
                .borrow()
                .hit(x, y)
                .map(|h| h.label.clone())
                .unwrap_or_default();
            self.tooltip_text(&label, TTM_UPDATETIPTEXTW);
            self.reflow();
        }
    }

    fn pointer_up(&self, x: i32, y: i32) {
        let pressed = self.pressed.take();
        let dragging = self.input.borrow_mut().drag.take();
        // SAFETY: Release only this thread's capture after our mouse-down sequence.
        unsafe {
            if GetCapture() == self.hwnd.get() {
                ReleaseCapture();
            }
        }
        if let Some(id) = dragging {
            if let Some(target) = self.tab_at(x, y)
                && let Some(index) = self.view.borrow().tabs.iter().position(|t| t.id == target)
            {
                (self.emit)(Command::Move(id, index));
            }
            self.reflow();
        } else if let Some((action, _, _)) = pressed
            && self.hit(x, y).as_ref() == Some(&action)
        {
            self.issue(action);
        }
    }
}

fn shift_down() -> bool {
    // SAFETY: Query only this UI thread's key state.
    unsafe { GetKeyState(VK_SHIFT as i32) < 0 }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: Each subclass is registered with Rc::as_ptr on a child HWND.
    // The parent holds that Rc until after both children are destroyed.
    let state = unsafe { &*(data as *const State) };
    match msg {
        WM_SETFOCUS => {
            state.input.borrow_mut().edit_focus = Some(if id == ADDRESS {
                Action::Address
            } else {
                Action::Search
            });
            state.reflow();
        }
        WM_KILLFOCUS => {
            state.input.borrow_mut().edit_focus = None;
            if id == ADDRESS && state.editing.replace(false) {
                state.refresh_text(false);
            }
            state.reflow();
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Some(cmd) = platform::keyboard(wp as u32) {
                (state.emit)(cmd);
                return 0;
            }
            match wp as u16 {
                VK_RETURN => {
                    state.submit(id);
                    return 0;
                }
                VK_ESCAPE => {
                    state.editing.set(false);
                    if id == SEARCH {
                        platform::set_text(hwnd, "");
                    }
                    state.refresh_text(false);
                    (state.emit)(Command::FocusContent);
                    return 0;
                }
                VK_TAB => {
                    state.cycle_controls(shift_down());
                    return 0;
                }
                _ => {}
            }
        }
        WM_CHAR if matches!(wp, 9 | 13 | 27) => return 0,
        WM_CHAR if wp == 1 => {
            // SAFETY: Ctrl+A selects all in the originating single-line EDIT.
            unsafe {
                SendMessageW(hwnd, EM_SETSEL, 0, -1);
            }
            return 0;
        }
        _ => {}
    }
    // SAFETY: Forward unhandled messages along the original subclass chain.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: lp is the CREATESTRUCT supplied by Windows from Window::create.
        let ptr = unsafe { (*(lp as *const CREATESTRUCTW)).lpCreateParams as *const State };
        if ptr.is_null() {
            return 0;
        }
        // SAFETY: The creating Window owns the Rc throughout the HWND lifetime.
        unsafe {
            (*ptr).hwnd.set(hwnd);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        }
    }
    // SAFETY: During pre-create and post-destroy the pointer is null. Otherwise
    // it borrows the UI thread's stable Rc allocation. No &mut reference escapes.
    let state = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() };
    let Some(state) = state else {
        // SAFETY: Preserve the system's normal handling for pre-creation messages.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    };
    let point = || {
        (
            state.logical(lp as i16 as i32),
            state.logical((lp >> 16) as i16 as i32),
        )
    };
    match msg {
        WM_SIZE => {
            state.on_size();
            return 0;
        }
        WM_GETMINMAXINFO => {
            // SAFETY: WM_GETMINMAXINFO supplies writable tracking constraints.
            let info = unsafe { &mut *(lp as *mut MINMAXINFO) };
            info.ptMinTrackSize.x = 640 * state.dpi.get() as i32 / 96;
            info.ptMinTrackSize.y = 430 * state.dpi.get() as i32 / 96;
            return 0;
        }
        WM_DPICHANGED => {
            state.apply_theme();
            // SAFETY: WM_DPICHANGED supplies the suggested physical window rect.
            unsafe {
                let r = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            state.on_size();
            return 0;
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE if !state.search.get().is_null() => {
            state.apply_theme();
            state.reflow();
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: Paint DC is used only between the paired calls.
            unsafe {
                let dc = BeginPaint(hwnd, &mut ps);
                if !dc.is_null() {
                    state.paint(dc);
                }
                EndPaint(hwnd, &ps);
            }
            return 0;
        }
        WM_PRINTCLIENT if wp != 0 => {
            state.paint(wp as HDC);
            return 0;
        }
        WM_CTLCOLOREDIT => return state.style.borrow().apply(wp as HDC, state.palette.get()),
        WM_COMMAND if (wp >> 16) as u32 == EN_CHANGE => {
            state.changed(wp & 0xffff);
            return 0;
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if state.key(wp as u32) => return 0,
        WM_LBUTTONDOWN => {
            let (x, y) = point();
            let action = state.hit(x, y);
            state.input.borrow_mut().keyboard = None;
            if let Some(action) = action {
                state.pressed.replace(Some((action, x, y)));
                // SAFETY: Capture holds the current drag on our own thread.
                unsafe {
                    SetCapture(hwnd);
                }
            } else {
                // SAFETY: Only a click on the native chrome can reach this path.
                unsafe {
                    SetFocus(hwnd);
                }
            }
            return 0;
        }
        WM_MOUSEMOVE => {
            let (x, y) = point();
            state.pointer_move(x, y);
            return 0;
        }
        WM_MOUSELEAVE => {
            state.tooltip_text("", TTM_UPDATETIPTEXTW);
            state.input.borrow_mut().hover = None;
            state.reflow();
            return 0;
        }
        WM_LBUTTONUP => {
            let (x, y) = point();
            state.pointer_up(x, y);
            return 0;
        }
        WM_CAPTURECHANGED => {
            state.pressed.take();
            state.input.borrow_mut().drag = None;
        }
        WM_RBUTTONUP => {
            let (x, y) = point();
            let tab = state.tab_at(x, y);
            if tab.is_some() || state.scene.borrow().strip.hit(x, y) {
                state.show_menu(tab);
            }
            return 0;
        }
        WM_MBUTTONUP => {
            let (x, y) = point();
            if let Some(id) = state.tab_at(x, y) {
                (state.emit)(Command::CloseTab(id));
            }
            return 0;
        }
        WM_XBUTTONUP => {
            (state.emit)(if wp >> 16 == 1 {
                Command::Back
            } else {
                Command::Forward
            });
            return 1;
        }
        WM_MOUSEWHEEL => {
            let step = -((wp >> 16) as i16 as i32).signum();
            let mut pos = POINT {
                x: lp as i16 as i32,
                y: (lp >> 16) as i16 as i32,
            };
            // SAFETY: Wheel coordinates are screen-relative and pos is writable.
            unsafe {
                ScreenToClient(hwnd, &mut pos);
            }
            let over_strip = state
                .scene
                .borrow()
                .strip
                .hit(state.logical(pos.x), state.logical(pos.y));
            if over_strip {
                state.scroll_tabs(step);
            } else {
                state.input.borrow_mut().page_offset += step;
                state.reflow();
            }
            return 0;
        }
        WM_CLOSE => {
            (state.emit)(Command::CloseWindow);
            return 0;
        }
        WM_NCDESTROY => {
            state.hwnd.set(null_mut());
            // SAFETY: No later message may dereference the instance pointer.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
        }
        _ => {}
    }
    // SAFETY: Restore Windows' standard non-client, maximize, Snap and system behavior.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
