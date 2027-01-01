//! Drives a real window through Win32 messages and reads it back through UI Automation.
//! It lives on a desktop of its own, so it never gets keys of whoever runs the tests.
#![cfg(windows)]
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::editor::Editor;
use ferrum_ui::element::{FieldStyle, Place, Region, Ui};
use ferrum_ui::geom::{Point, rect, size};
use ferrum_ui::layout::FILL;
use ferrum_ui::runtime::{App, Cx, Event};
use ferrum_ui::scene::Side;
use ferrum_ui::text::{Family, TextStyle};
use ferrum_ui::win::{Appearance, Options, Window};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::StationsAndDesktops::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const TEXT: TextStyle = TextStyle::new(Family::Text, 13.0, 400, 18.0);
const FIELD: Id = Id::new("field");
const BUTTON: Id = Id::new("button");
const MENU: Id = Id::new("menu");

#[derive(Clone)]
enum Msg {
    Clicked,
    Menu,
}

#[derive(Default)]
struct Demo {
    clicks: u32,
    menu: bool,
    closing: bool,
    arrived: bool,
    editor: Editor,
}

impl App for Demo {
    type Msg = Msg;

    fn view(&mut self, ui: &mut Ui<Msg>) {
        let window = ui.window();
        let white = Color::hex(0xffffff);
        ui.layer(
            Id::new("base"),
            Place::Base(rect(0.0, 0.0, window.w, window.h)),
            |ui| {
                ui.column()
                    .fill(Color::hex(0x202124))
                    .region(Region::Client)
                    .children(|ui| {
                        ui.row().h(40.0).region(Region::Caption).children(|ui| {
                            ui.spacer().h(FILL).done();
                            for (name, region) in [
                                ("minimize", Region::Minimize),
                                ("maximize", Region::Maximize),
                                ("close", Region::Close),
                            ] {
                                ui.row()
                                    .id(Id::new(name))
                                    .size(46.0, FILL)
                                    .region(region)
                                    .done();
                            }
                        });
                        ui.row()
                            .id(BUTTON)
                            .size(120.0, 30.0)
                            .fill(Color::hex(0x404040))
                            .on_click(Msg::Clicked)
                            .on_menu(Msg::Menu)
                            .stop(true)
                            .a11y(|a| {
                                a.role = Role::Button;
                                a.automation = Some("button");
                                a.label = Some(format!("Clicked {}", self.clicks).into());
                            })
                            .done();
                        let style = FieldStyle {
                            text: TEXT,
                            color: white,
                            placeholder: white,
                            selection: white,
                            selected: white,
                            caret: white,
                        };
                        ui.field(FIELD, &self.editor, style, "Search")
                            .a11y(|a| {
                                a.label = Some("Address".into());
                                a.automation = Some("field");
                            })
                            .done();
                    });
            },
        );
        if self.menu {
            let place = Place::Popup {
                anchor: rect(10.0, 10.0, 10.0, 10.0),
                side: Side::Bottom,
                modal: true,
            };
            ui.layer(MENU, place, |ui| {
                ui.text("Menu entry", TEXT, white).done();
            });
        }
    }

    fn update(&mut self, message: Msg, _: &mut Cx<Msg>) {
        match message {
            Msg::Clicked => self.clicks += 1,
            Msg::Menu => self.menu = true,
        }
    }

    fn editor(&mut self, id: Id) -> Option<&mut Editor> {
        (id == FIELD).then_some(&mut self.editor)
    }

    fn dismiss(&mut self, _: Id, _: &mut Cx<Msg>) {
        self.menu = false;
    }

    fn event(&mut self, event: Event, _: &mut Cx<Msg>) {
        match event {
            Event::CloseRequested => self.closing = true,
            Event::KeyboardArrived => self.arrived = true,
            _ => {}
        }
    }
}

fn pump(mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    let mut msg = MSG::default();
    while Instant::now() < end {
        // SAFETY: Ordinary message loop of the thread that owns the windows.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if done() {
                return true;
            }
            MsgWaitForMultipleObjects(None, false, 20, QS_ALLINPUT);
        }
    }
    false
}

/// Moves this thread, which has no window yet, to a desktop that nobody sees.
fn leave_the_screen() {
    static DESKTOP: OnceLock<isize> = OnceLock::new();
    let desktop = *DESKTOP.get_or_init(|| {
        const ALL: u32 = 0x1ff;
        let name = w!("FerrumTest-toolkit");
        let none = DESKTOP_CONTROL_FLAGS(0);
        // SAFETY: Plain call. The desktop stays open until the process ends.
        let desktop = unsafe { CreateDesktopW(name, PCWSTR::null(), None, none, ALL, None) };
        desktop.unwrap().0 as isize
    });
    // SAFETY: The handle is never closed.
    unsafe { SetThreadDesktop(HDESK(desktop as _)) }.unwrap();
}

fn window() -> Window<Demo> {
    leave_the_screen();
    let window = Window::create(
        Demo::default(),
        Options {
            class: w!("Ferrum.TestWindow"),
            title: "Toolkit test".into(),
            appearance: Appearance {
                dark: true,
                background: Color::hex(0x202124),
            },
            size: size(700.0, 500.0),
            min: size(300.0, 200.0),
            at: Some((-16000, -16000)),
            private: false,
        },
    )
    .unwrap();
    // SAFETY: Shows the test's own window without giving it the focus.
    unsafe {
        let _ = ShowWindow(HWND(window.hwnd() as _), SW_SHOWNOACTIVATE);
    }
    window
}

fn position(at: Point, scale: f32) -> LPARAM {
    let (x, y) = ((at.x * scale) as i32, (at.y * scale) as i32);
    LPARAM((y << 16 | (x & 0xffff)) as isize)
}

#[test]
fn a_real_window_reports_its_parts_and_survives_resizing() {
    let window = window();
    let hwnd = HWND(window.hwnd() as _);
    let send = |msg, wp, lp| {
        // SAFETY: Sends plain values to the test's own window.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wp)), Some(lp)) }.0
    };
    let (client, scale) = window.client();
    assert!(client.w > 300.0 && client.h > 200.0);

    // Before any resize, Windows must not have a title bar of its own above ours.
    let (mut outer, mut origin) = (RECT::default(), [POINT::default()]);
    // SAFETY: The outputs are live locals.
    unsafe {
        GetWindowRect(hwnd, &mut outer).unwrap();
        windows::Win32::Graphics::Gdi::MapWindowPoints(Some(hwnd), None, &mut origin);
    }
    assert_eq!(origin[0].y, outer.top, "Windows draws a second title bar");

    // Snap Layouts need Windows to see real caption buttons.
    let hit = |x: f32, y: f32| {
        let mut p = POINT {
            x: (x * scale) as i32,
            y: (y * scale) as i32,
        };
        // SAFETY: The output is a live local.
        let _ = unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut p) };
        send(
            WM_NCHITTEST,
            0,
            LPARAM((p.y << 16 | (p.x & 0xffff)) as isize),
        ) as u32
    };
    assert_eq!(hit(client.w - 20.0, 20.0), HTCLOSE);
    assert_eq!(hit(client.w - 66.0, 20.0), HTMAXBUTTON);
    assert_eq!(hit(client.w - 112.0, 20.0), HTMINBUTTON);
    assert_eq!(hit(100.0, 20.0), HTCAPTION);
    assert_eq!(hit(100.0, 1.0), HTTOP);
    assert_eq!(hit(60.0, 55.0), HTCLIENT);
    let mut bar = TITLEBARINFOEX {
        cbSize: size_of::<TITLEBARINFOEX>() as u32,
        ..Default::default()
    };
    send(WM_GETTITLEBARINFOEX, 0, LPARAM((&raw mut bar) as isize));
    let close = bar.rgrect[5];
    assert_eq!(close.right - close.left, (46.0 * scale).round() as i32);
    let mut corner = [POINT {
        x: close.right,
        y: close.top,
    }];
    // SAFETY: Converts one live point.
    unsafe { windows::Win32::Graphics::Gdi::MapWindowPoints(None, Some(hwnd), &mut corner) };
    assert_eq!((corner[0].x as f32 / scale).round(), client.w.round());

    // A click arrives as press and release in client coordinates.
    let at = position(ferrum_ui::geom::point(60.0, 55.0), scale);
    send(WM_LBUTTONDOWN, 1, at);
    send(WM_LBUTTONUP, 0, at);
    assert_eq!(window.read(|app| app.clicks), 1);

    // The menu opens as its own window and closes with a press elsewhere.
    let popups = || {
        let mut found = 0;
        let mut next = None;
        // SAFETY: Enumerates windows by class without touching them.
        while let Ok(popup) = unsafe { FindWindowExW(None, next, w!("Ferrum.Popup"), None) } {
            // SAFETY: Plain queries.
            let ours = unsafe {
                GetWindow(popup, GW_OWNER).is_ok_and(|o| o == hwnd)
                    && IsWindowVisible(popup).as_bool()
            };
            found += u32::from(ours);
            next = Some(popup);
        }
        found
    };
    send(WM_RBUTTONDOWN, 2, at);
    send(WM_RBUTTONUP, 0, at);
    assert!(window.read(|app| app.menu));
    assert!(pump(|| popups() == 1), "the menu window did not appear");
    let empty = position(ferrum_ui::geom::point(300.0, 300.0), scale);
    send(WM_LBUTTONDOWN, 1, empty);
    send(WM_LBUTTONUP, 0, empty);
    assert!(!window.read(|app| app.menu));
    assert!(pump(|| popups() == 0), "the menu window stayed");

    for (w, h) in [(420, 330), (900, 640), (640, 480)] {
        // SAFETY: Resizes the test's own window without activating it.
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                w,
                h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        let (now, scale) = window.client();
        let mut area = RECT::default();
        // SAFETY: The output is a live local.
        unsafe { GetClientRect(hwnd, &mut area).unwrap() };
        assert_eq!((now.w * scale).round() as i32, area.right);
        assert_eq!((now.h * scale).round() as i32, area.bottom);
    }

    send(WM_CLOSE, 0, LPARAM(0));
    assert!(window.read(|app| app.closing));
    // SAFETY: A plain query.
    let alive = || unsafe { IsWindow(Some(hwnd)) }.as_bool();
    assert!(alive(), "only the owner destroys the window");
    drop(window);
    assert!(!alive());
}

/// What a screen reader does, from another thread as UI Automation demands.
fn read_like_a_screen_reader(hwnd: isize) -> windows::core::Result<(String, String, String)> {
    // SAFETY: COM is initialized for this thread before use and outlives every object.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL)?;
        let root = automation.ElementFromHandle(HWND(hwnd as _))?;
        // Windows adds its own caption buttons to the tree, so types are not enough.
        let find = |id: &str| {
            let condition = automation
                .CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(id))?;
            root.FindFirst(TreeScope_Descendants, &condition)
        };
        let button = find("button")?;
        let before = button.CurrentName()?.to_string();
        let invoke: IUIAutomationInvokePattern = button.GetCurrentPatternAs(UIA_InvokePatternId)?;
        invoke.Invoke()?;
        let end = Instant::now() + Duration::from_secs(5);
        let mut after = before.clone();
        while after == before && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
            after = button.CurrentName()?.to_string();
        }
        let field = find("field")?;
        let value: IUIAutomationValuePattern = field.GetCurrentPatternAs(UIA_ValuePatternId)?;
        value.SetValue(&"typed by assistive technology".into())?;
        let mut text = String::new();
        while text.is_empty() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
            text = value.CurrentValue()?.to_string();
        }
        Ok((before, after, text))
    }
}

#[test]
fn assistive_technology_can_read_and_operate_the_window() {
    let window = window();
    let hwnd = window.hwnd();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        leave_the_screen();
        let _ = tx.send(read_like_a_screen_reader(hwnd));
    });
    let mut result = None;
    assert!(
        pump(|| {
            result = rx.try_recv().ok();
            result.is_some()
        }),
        "UI Automation did not answer"
    );
    reader.join().unwrap();
    let (before, after, text) = result.unwrap().unwrap();
    assert_eq!(
        (before.as_str(), after.as_str()),
        ("Clicked 0", "Clicked 1")
    );
    assert_eq!(text, "typed by assistive technology");
    assert_eq!(window.read(|app| app.editor.text().to_owned()), text);
}
