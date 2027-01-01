//! Turns input into messages and messages into frames. It has no window: the platform
//! layer feeds it events and carries out the effects it returns, and tests do the same.
use crate::Id;
use crate::editor::{Editor, Outcome, Preedit, Unit};
use crate::element::{Content, Drag, Phase, Region, SCROLL, Stop, Ui};
use crate::geom::{Point, Rect, Size, point};
use crate::layout::{NONE, X, Y, children};
use crate::text::{TextLayout, TextStyle, TextSystem};
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Windows virtual key codes the toolkit itself understands.
pub mod vk {
    pub const BACK: u32 = 0x08;
    pub const TAB: u32 = 0x09;
    pub const RETURN: u32 = 0x0d;
    pub const ESCAPE: u32 = 0x1b;
    pub const SPACE: u32 = 0x20;
    pub const PRIOR: u32 = 0x21;
    pub const NEXT: u32 = 0x22;
    pub const END: u32 = 0x23;
    pub const HOME: u32 = 0x24;
    pub const LEFT: u32 = 0x25;
    pub const UP: u32 = 0x26;
    pub const RIGHT: u32 = 0x27;
    pub const DOWN: u32 = 0x28;
    pub const INSERT: u32 = 0x2d;
    pub const DELETE: u32 = 0x2e;
    pub const APPS: u32 = 0x5d;
    pub const F6: u32 = 0x75;
    pub const F10: u32 = 0x79;
}

const HINT_DELAY: Duration = Duration::from_millis(550);
/// Moving on to a neighbour shows its hint at once.
const HINT_GRACE: Duration = Duration::from_millis(300);
/// Another program holds the clipboard.
const FORGET_RETRY: Duration = Duration::from_secs(1);
const CARET_REST: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Key {
    pub code: u32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Key {
    pub const fn plain(code: u32) -> Self {
        Self {
            code,
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    pub const fn ctrl(self) -> Self {
        Self { ctrl: true, ..self }
    }

    pub const fn shift(self) -> Self {
        Self {
            shift: true,
            ..self
        }
    }

    pub const fn alt(self) -> Self {
        Self { alt: true, ..self }
    }

    fn bare(self) -> bool {
        !self.ctrl && !self.alt && !self.shift
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    Back,
    Forward,
}

/// Things only the platform window can do, carried out after the update.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Give the window the keyboard.
    TakeKeyboard,
    Minimize,
    ToggleMaximize,
    CloseWindow,
    SystemMenu(Point),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    CloseRequested,
    /// The keyboard came to the window while no element had the focus.
    KeyboardArrived,
    /// The keyboard went to a page or another window.
    KeyboardLeft,
    /// Tab went past the last element, or backwards past the first.
    FocusEnd {
        forward: bool,
    },
    /// Theme, colours, fonts or motion preferences changed.
    SystemChanged,
    Resized,
    Mouse(Button),
}

pub trait Clipboard {
    fn read(&mut self) -> Option<String>;
    fn write(&mut self, text: &str);
    /// Keeps the text out of the clipboard history and the cloud. Without that promise
    /// nothing is copied and the answer is false.
    fn write_secret(&mut self, _text: &str) -> bool {
        false
    }
    /// Takes a secret away if it is still there. False asks to try again.
    fn forget_secret(&mut self) -> bool {
        true
    }
    /// The window that will own copied text.
    fn attach(&mut self, _hwnd: isize) {}
}

pub trait App: 'static {
    type Msg: Clone + 'static;

    fn view(&mut self, ui: &mut Ui<Self::Msg>);
    fn update(&mut self, message: Self::Msg, cx: &mut Cx<Self::Msg>);

    /// Sees a key before the focused element. Returns true to keep it.
    fn key(&mut self, _key: Key, _cx: &mut Cx<Self::Msg>) -> bool {
        false
    }

    /// Sees a key that text editing did not use.
    fn shortcut(&mut self, _key: Key, _cx: &mut Cx<Self::Msg>) -> bool {
        false
    }

    fn editor(&mut self, _id: Id) -> Option<&mut Editor> {
        None
    }

    fn edited(&mut self, _id: Id, _cx: &mut Cx<Self::Msg>) {}

    fn focus_changed(&mut self, _from: Id, _to: Id, _cx: &mut Cx<Self::Msg>) {}

    /// A popup lost its reason to be open.
    fn dismiss(&mut self, _layer: Id, _cx: &mut Cx<Self::Msg>) {}

    fn event(&mut self, _event: Event, _cx: &mut Cx<Self::Msg>) {}
}

/// What an update may do besides changing its own state.
pub struct Cx<'a, M> {
    ui: &'a Ui<M>,
    queue: &'a mut VecDeque<M>,
    effects: &'a mut Vec<Effect>,
    timers: &'a mut Vec<(Instant, M)>,
    asks: &'a mut Asks,
    now: Instant,
}

#[derive(Default)]
struct Asks {
    focus: Option<(Id, bool)>,
    reveal: Option<Id>,
    scroll: Option<(Id, f32)>,
}

impl<M: Clone + 'static> Cx<'_, M> {
    pub fn send(&mut self, message: M) {
        self.queue.push_back(message);
    }

    pub fn send_after(&mut self, delay: Duration, message: M) {
        self.timers.push((self.now + delay, message));
    }

    pub fn effect(&mut self, effect: Effect) {
        self.effects.push(effect);
    }

    /// Lays out a secret for `Ui::secret`.
    pub fn secret(&self, text: &str, style: TextStyle, width: f32) -> Rc<TextLayout> {
        self.ui.text.secret(text, style, width)
    }

    /// Where an element was in the last frame, in window coordinates.
    pub fn rect(&self, id: Id) -> Option<Rect> {
        self.ui.rect(id)
    }

    pub fn pointer(&self) -> Option<Point> {
        self.ui.input.pointer
    }

    pub fn focused(&self) -> Id {
        self.ui.input.focus
    }

    /// The focus has an outline, because it came from the keyboard.
    pub fn focus_visible(&self) -> bool {
        self.ui.focus_visible(self.ui.input.focus)
    }

    /// The window owns the keyboard.
    pub fn active(&self) -> bool {
        self.ui.input.active
    }

    pub fn window(&self) -> Size {
        self.ui.window
    }

    pub fn maximized(&self) -> bool {
        self.ui.maximized
    }

    pub fn scale(&self) -> f32 {
        self.ui.scale
    }

    /// Gives the keyboard to an element, which may first appear in the next frame.
    pub fn focus(&mut self, id: Id) {
        self.asks.focus = Some((id, false));
    }

    /// The same with a visible outline, after keyboard input.
    pub fn focus_visibly(&mut self, id: Id) {
        self.asks.focus = Some((id, true));
    }

    pub fn blur(&mut self) {
        self.asks.focus = Some((Id::NONE, false));
    }

    /// Scrolls the element into view in the next frame.
    pub fn reveal(&mut self, id: Id) {
        self.asks.reveal = Some(id);
    }

    pub fn scroll_to(&mut self, id: Id, position: f32) {
        self.asks.scroll = Some((id, position));
    }

    pub fn scroll_view(&self, id: Id) -> (f32, f32) {
        let s = self.ui.scrolls.get(&id).copied().unwrap_or_default();
        (s.target, s.view)
    }
}

enum Grip {
    Element {
        dragging: bool,
    },
    Text {
        origin: Range<usize>,
        unit: Unit,
        whole: bool,
    },
    Thumb {
        scroll: Id,
        offset: f32,
    },
}

struct Press {
    id: Id,
    from: Point,
    grip: Grip,
}

pub struct Runtime<A: App> {
    pub app: A,
    pub ui: Ui<A::Msg>,
    clipboard: Box<dyn Clipboard>,
    queue: VecDeque<A::Msg>,
    effects: Vec<Effect>,
    timers: Vec<(Instant, A::Msg)>,
    /// When a copied secret leaves the clipboard.
    forget_due: Option<Instant>,
    asks: Asks,
    press: Option<Press>,
    aux: Option<(Button, Id)>,
    dirty: bool,
    moving: bool,
    now: Instant,
    last_frame: Instant,
    blink: Duration,
    caret_due: Option<Instant>,
    caret_until: Instant,
    hint_due: Option<Instant>,
    hint_target: Id,
    hint_left: Option<Instant>,
}

impl<A: App> Runtime<A> {
    pub fn new(app: A, text: Rc<TextSystem>, clipboard: Box<dyn Clipboard>) -> Self {
        let now = Instant::now();
        Self {
            app,
            ui: Ui::new(text),
            clipboard,
            queue: VecDeque::new(),
            effects: Vec::new(),
            timers: Vec::new(),
            forget_due: None,
            asks: Asks::default(),
            press: None,
            aux: None,
            dirty: true,
            moving: false,
            now,
            last_frame: now,
            blink: Duration::from_millis(530),
            caret_due: None,
            caret_until: now,
            hint_due: None,
            hint_target: Id::NONE,
            hint_left: None,
        }
    }

    /// Zero turns blinking off.
    pub fn set_blink(&mut self, blink: Duration) {
        self.blink = blink;
    }

    /// Client size in device-independent pixels, scale factor and the usable part of
    /// the monitor in window coordinates.
    pub fn set_window(&mut self, size: Size, scale: f32, screen: Rect) {
        let changed = size != self.ui.window || scale != self.ui.scale;
        self.ui.window = size;
        self.ui.scale = scale;
        self.ui.screen = screen;
        if changed {
            self.dirty = true;
            self.event(Event::Resized);
        }
    }

    pub fn set_maximized(&mut self, on: bool) {
        self.dirty |= on != self.ui.maximized;
        self.ui.maximized = on;
    }

    /// Puts text on the clipboard that did not come from a field.
    pub fn copy(&mut self, text: &str) {
        self.clipboard.write(text);
    }

    /// Copies a secret for a while. False means that nothing was copied.
    pub fn copy_secret(&mut self, text: &str, keep: Duration) -> bool {
        let copied = self.clipboard.write_secret(text);
        if copied {
            self.forget_due = Some(Instant::now().max(self.now) + keep);
        }
        copied
    }

    pub fn forget_secret(&mut self) {
        if self.forget_due.take().is_some() && !self.clipboard.forget_secret() {
            self.forget_due = Some(self.now + FORGET_RETRY);
        }
    }

    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    pub fn needs_frame(&self) -> bool {
        self.dirty || self.moving
    }

    /// True while springs move. The platform layer then keeps its frame clock running.
    pub fn is_moving(&self) -> bool {
        self.moving
    }

    /// What assistive technology is told about the last frame.
    pub fn access_tree(&self, title: &str) -> accesskit::TreeUpdate {
        crate::access::tree(&self.ui, title)
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// A popup that holds the pointer is open.
    pub fn is_modal(&self) -> bool {
        self.modal().is_some()
    }

    fn modal(&self) -> Option<&crate::element::Layer> {
        self.ui
            .layers
            .iter()
            .rev()
            .find(|l| matches!(l.place, crate::element::Place::Popup { modal: true, .. }))
    }

    pub fn send(&mut self, message: A::Msg) {
        self.queue.push_back(message);
        self.pump();
    }

    pub(crate) fn set_clipboard_window(&mut self, hwnd: isize) {
        self.clipboard.attach(hwnd);
    }

    /// The window is the one people work with, even if a page has the keyboard.
    pub fn foreground(&mut self, foreground: bool) {
        self.dirty |= self.ui.foreground != foreground;
        self.ui.foreground = foreground;
    }

    pub(crate) fn has_effects(&self) -> bool {
        !self.effects.is_empty()
    }

    /// Runs application code and everything it asks for.
    pub fn with<R>(&mut self, f: impl FnOnce(&mut A, &mut Cx<A::Msg>) -> R) -> R {
        let mut cx = Cx {
            ui: &self.ui,
            queue: &mut self.queue,
            effects: &mut self.effects,
            timers: &mut self.timers,
            asks: &mut self.asks,
            now: self.now,
        };
        let result = f(&mut self.app, &mut cx);
        self.dirty = true;
        self.pump();
        result
    }

    fn pump(&mut self) {
        loop {
            if let Some((id, visible)) = self.asks.focus.take() {
                if id != Id::NONE && !self.ui.input.active {
                    self.effects.push(Effect::TakeKeyboard);
                }
                self.set_focus(id, visible);
                continue;
            }
            let Some(message) = self.queue.pop_front() else {
                return;
            };
            self.with(|app, cx| app.update(message, cx));
        }
    }

    pub fn event(&mut self, event: Event) {
        self.with(|app, cx| app.event(event, cx));
    }

    // Frames

    pub fn frame(&mut self, now: Instant) {
        self.now = now;
        // Content that moves under a resting pointer changes what is hovered, focus can
        // vanish with its element and a list can change its height. Each needs one more
        // pass, never an endless loop.
        for pass in 0..3 {
            let dt = if self.moving && pass == 0 {
                now.duration_since(self.last_frame).as_secs_f32()
            } else {
                0.0
            };
            self.dirty = false;
            self.ui.begin(dt);
            self.app.view(&mut self.ui);
            self.moving = self.ui.finish();
            self.settle();
            if !self.dirty {
                break;
            }
        }
        self.last_frame = now;
        self.dirty = false;
    }

    fn settle(&mut self) {
        self.dirty |= std::mem::take(&mut self.ui.stale);
        let focus = self.ui.input.focus;
        if focus != Id::NONE
            && !self
                .stops(None)
                .iter()
                .any(|s| self.ui.items[s.0].id == focus)
        {
            self.set_focus(Id::NONE, false);
            self.pump();
        }
        if let Some((id, position)) = self.asks.scroll.take()
            && let Some(scroll) = self.ui.scrolls.get_mut(&id)
        {
            scroll.target = position.clamp(0.0, scroll.limit);
            self.dirty |= scroll.target != scroll.now;
        }
        if let Some(id) = self.asks.reveal.take() {
            self.reveal(id);
        }
        if self.press.is_none() {
            self.track_hover();
        }
    }

    fn reveal(&mut self, id: Id) {
        let Some(mut i) = self.ui.find(id) else {
            return;
        };
        let target = self.ui.nodes[i].rect();
        while self.ui.nodes[i].parent != NONE {
            i = self.ui.nodes[i].parent as usize;
            let node = &self.ui.nodes[i];
            let Some(axis) = node.scroll else { continue };
            let (view, area) = (node.rect(), target);
            let (start, end, lo, hi) = if axis == X {
                (area.x, area.right(), view.x, view.right())
            } else {
                (area.y, area.bottom(), view.y, view.bottom())
            };
            let margin = 12.0_f32.min((hi - lo - (end - start)).max(0.0) / 2.0);
            let by = if start < lo + margin {
                start - lo - margin
            } else if end > hi - margin {
                end - hi + margin
            } else {
                0.0
            };
            if by != 0.0
                && let Some(s) = self.ui.scrolls.get_mut(&self.ui.items[i].id)
            {
                s.target = (s.now + by).clamp(0.0, s.limit);
                self.dirty |= s.target != s.now;
            }
        }
    }

    /// The next moment something changes without input.
    pub fn next_wake(&self) -> Option<Instant> {
        self.timers
            .iter()
            .map(|t| t.0)
            .chain(self.caret_due)
            .chain(self.hint_due)
            .chain(self.forget_due)
            .min()
    }

    pub fn tick(&mut self, now: Instant) {
        self.now = now;
        if self.caret_due.is_some_and(|due| due <= now) {
            if now < self.caret_until {
                self.ui.input.caret_on ^= true;
                self.caret_due = Some(now + self.blink);
            } else {
                // A forgotten caret stays visible and lets the process sleep.
                self.ui.input.caret_on = true;
                self.caret_due = None;
            }
            self.dirty = true;
        }
        if self.hint_due.is_some_and(|due| due <= now) {
            self.hint_due = None;
            self.show_hint();
        }
        if self.forget_due.is_some_and(|due| due <= now) {
            self.forget_secret();
        }
        let due: Vec<_> = self.timers.extract_if(.., |t| t.0 <= now).collect();
        for (_, message) in due {
            self.send(message);
        }
    }

    // Focus

    fn is_field(&self, id: Id) -> bool {
        self.ui
            .find(id)
            .is_some_and(|i| matches!(self.ui.items[i].content, Content::Field(_)))
    }

    /// The focused element edits text, so input methods and typing apply.
    pub fn is_editing(&mut self) -> bool {
        let id = self.ui.input.focus;
        id != Id::NONE && self.app.editor(id).is_some()
    }

    /// An input method would show and remember what is typed into a hidden field.
    pub(crate) fn composes(&mut self) -> bool {
        let id = self.ui.input.focus;
        id != Id::NONE && self.app.editor(id).is_some_and(|e| !e.is_hidden())
    }

    fn set_focus(&mut self, id: Id, visible: bool) {
        let old = std::mem::replace(&mut self.ui.input.focus, id);
        self.ui.input.visible = visible;
        self.dirty = true;
        self.wake_caret();
        if old != id {
            if let Some(editor) = self.app.editor(old) {
                editor.compose(None);
            }
            self.with(|app, cx| app.focus_changed(old, id, cx));
        }
    }

    fn wake_caret(&mut self) {
        let editing = self.is_editing() && self.ui.input.active;
        self.ui.input.caret_on = true;
        self.caret_until = self.now + CARET_REST;
        self.caret_due = (editing && !self.blink.is_zero()).then(|| self.now + self.blink);
    }

    /// The window received or lost the keyboard. `inside` tells that a page of this
    /// window has it now.
    pub fn keyboard(&mut self, active: bool, inside: bool) {
        self.ui.input.active = active;
        self.dirty = true;
        if active {
            self.wake_caret();
            if self.ui.input.focus == Id::NONE {
                self.event(Event::KeyboardArrived);
            }
            return;
        }
        if inside {
            self.set_focus(Id::NONE, false);
        }
        self.wake_caret();
        self.dismiss_all();
        self.event(Event::KeyboardLeft);
    }

    pub fn dismiss_all(&mut self) {
        self.hide_hint();
        let open: Vec<Id> = self
            .ui
            .layers
            .iter()
            .filter(|l| !l.passive && matches!(l.place, crate::element::Place::Popup { .. }))
            .map(|l| l.id)
            .collect();
        for layer in open {
            self.with(|app, cx| app.dismiss(layer, cx));
        }
    }

    /// Focusable elements in order: arena index and whether Tab stops there.
    fn stops(&self, within: Option<Range<usize>>) -> Vec<(usize, bool)> {
        let range = within.unwrap_or(0..self.ui.items.len());
        range
            .filter_map(|i| {
                let item = &self.ui.items[i];
                let act = item.act.as_deref().filter(|a| !a.disabled)?;
                (act.stop != Stop::No && item.id != Id::NONE).then_some((i, act.stop == Stop::Tab))
            })
            .collect()
    }

    fn focus_step(&mut self, forward: bool) {
        let modal = self.modal().map(|l| l.nodes.clone());
        let inside = modal.is_some();
        let stops: Vec<usize> = self
            .stops(modal)
            .into_iter()
            .filter(|&(i, tab)| tab || self.ui.items[i].id == self.ui.input.focus)
            .map(|s| s.0)
            .collect();
        let at = stops
            .iter()
            .position(|&i| self.ui.items[i].id == self.ui.input.focus);
        let next = match (at, forward) {
            (Some(at), true) => stops.get(at + 1),
            (Some(at), false) => at.checked_sub(1).and_then(|i| stops.get(i)),
            (None, true) => stops.first(),
            (None, false) => stops.last(),
        };
        let next = match next {
            None if inside => {
                if forward {
                    stops.first()
                } else {
                    stops.last()
                }
            }
            next => next,
        };
        if let Some(&i) = next {
            self.enter(self.ui.items[i].id);
        } else {
            let before = self.ui.input.focus;
            self.event(Event::FocusEnd { forward });
            if self.ui.input.focus == before
                && let Some(&i) = if forward { stops.first() } else { stops.last() }
            {
                self.enter(self.ui.items[i].id);
            }
        }
    }

    /// Focus by keyboard: outlined, scrolled into view, text selected.
    fn enter(&mut self, id: Id) {
        if let Some(editor) = self.app.editor(id) {
            editor.select_all();
        }
        self.set_focus(id, true);
        self.asks.reveal = Some(id);
        self.pump();
    }

    fn group_step(&mut self, key: Key) -> bool {
        let Some(mut i) = self.ui.find(self.ui.input.focus) else {
            return false;
        };
        let axis = loop {
            if let Some(axis) = self.ui.items[i].act.as_deref().and_then(|a| a.group) {
                break axis;
            }
            if self.ui.nodes[i].parent == NONE {
                return false;
            }
            i = self.ui.nodes[i].parent as usize;
        };
        let end = i + self.span(i);
        let stops = self.stops(Some(i..end));
        let Some(at) = stops
            .iter()
            .position(|s| self.ui.items[s.0].id == self.ui.input.focus)
        else {
            return false;
        };
        let to = match key.code {
            vk::LEFT if axis == X => at.checked_sub(1),
            vk::RIGHT if axis == X => Some(at + 1),
            vk::UP if axis == Y => at.checked_sub(1),
            vk::DOWN if axis == Y => Some(at + 1),
            vk::HOME => Some(0),
            vk::END => Some(stops.len() - 1),
            _ => return false,
        };
        if let Some(&(i, _)) = to.and_then(|t| stops.get(t)) {
            self.enter(self.ui.items[i].id);
        }
        true
    }

    /// Number of nodes in the subtree including its root.
    fn span(&self, i: usize) -> usize {
        let mut last = i;
        while self.ui.nodes[last].last != NONE {
            last = self.ui.nodes[last].last as usize;
        }
        last + 1 - i
    }

    // Keyboard

    pub fn key(&mut self, key: Key) -> bool {
        self.hide_hint();
        if key.code == vk::ESCAPE && self.press.is_some() {
            self.pointer_cancelled();
            return true;
        }
        if self.with(|app, cx| app.key(key, cx)) {
            return true;
        }
        if self.edit(key) || self.with(|app, cx| app.shortcut(key, cx)) {
            return true;
        }
        self.navigate(key)
    }

    fn edit(&mut self, key: Key) -> bool {
        let id = self.ui.input.focus;
        if id == Id::NONE {
            return false;
        }
        let Some(editor) = self.app.editor(id) else {
            return false;
        };
        let unit = if key.ctrl {
            Unit::Word
        } else {
            Unit::Character
        };
        const A: u32 = b'A' as u32;
        const C: u32 = b'C' as u32;
        const V: u32 = b'V' as u32;
        const XX: u32 = b'X' as u32;
        const YY: u32 = b'Y' as u32;
        const Z: u32 = b'Z' as u32;
        let command = key.ctrl && !key.alt;
        let outcome = match key.code {
            _ if key.alt && key.code != vk::BACK => return false,
            vk::LEFT | vk::RIGHT => editor.travel(key.code == vk::LEFT, unit, key.shift),
            vk::HOME | vk::END => editor.travel(key.code == vk::HOME, Unit::Line, key.shift),
            vk::BACK if key.alt => editor.undo(),
            vk::BACK => editor.delete(true, unit),
            // The browser uses it with both keys.
            vk::DELETE if key.shift && key.ctrl => return false,
            vk::DELETE if key.shift => {
                if !editor.selected().is_empty() {
                    self.clipboard.write(editor.selected());
                }
                editor.cut()
            }
            vk::DELETE => editor.delete(false, unit),
            A if command && !key.shift => {
                editor.select_all();
                Outcome::Moved
            }
            C | vk::INSERT if command => {
                if !editor.selected().is_empty() {
                    self.clipboard.write(editor.selected());
                }
                Outcome::Moved
            }
            XX if command => {
                if !editor.selected().is_empty() {
                    self.clipboard.write(editor.selected());
                }
                editor.cut()
            }
            V if command => match self.clipboard.read() {
                Some(text) => editor.insert(&Zeroizing::new(text)),
                None => Outcome::Ignored,
            },
            vk::INSERT if key.shift => match self.clipboard.read() {
                Some(text) => editor.insert(&Zeroizing::new(text)),
                None => Outcome::Ignored,
            },
            Z if command && key.shift => editor.redo(),
            Z if command => editor.undo(),
            YY if command => editor.redo(),
            _ => return false,
        };
        self.after_edit(id, outcome);
        true
    }

    fn after_edit(&mut self, id: Id, outcome: Outcome) {
        self.dirty = true;
        self.wake_caret();
        if outcome == Outcome::Changed {
            self.with(|app, cx| app.edited(id, cx));
        }
    }

    /// Typed characters after keyboard layout and input method.
    pub fn text(&mut self, text: &str) {
        let id = self.ui.input.focus;
        if text.chars().all(char::is_control) {
            return;
        }
        let Some(editor) = self.app.editor(id).filter(|_| id != Id::NONE) else {
            return;
        };
        let outcome = editor.insert(text);
        self.after_edit(id, outcome);
    }

    pub fn compose(&mut self, preedit: Option<Preedit>) {
        let id = self.ui.input.focus;
        if let Some(editor) = self.app.editor(id).filter(|_| id != Id::NONE) {
            editor.compose(preedit);
            self.dirty = true;
            self.wake_caret();
        }
    }

    fn navigate(&mut self, key: Key) -> bool {
        match key.code {
            vk::TAB if !key.ctrl && !key.alt => {
                self.focus_step(!key.shift);
                true
            }
            vk::APPS => self.menu_key(),
            vk::F10 if key.shift && !key.ctrl && !key.alt => self.menu_key(),
            vk::RETURN | vk::SPACE if key.bare() => {
                let id = self.ui.input.focus;
                !(key.code == vk::SPACE && self.is_field(id)) && self.activate(id)
            }
            _ if key.bare() && self.group_step(key) => true,
            vk::LEFT | vk::RIGHT | vk::UP | vk::DOWN if key.bare() => {
                let up = matches!(key.code, vk::RIGHT | vk::UP);
                self.adjust(self.ui.input.focus, up) || self.scroll_key(key)
            }
            _ => self.scroll_key(key),
        }
    }

    /// Clicks an element without a pointer.
    pub fn activate(&mut self, id: Id) -> bool {
        let Some(act) = self
            .ui
            .find(id)
            .and_then(|i| self.ui.items[i].act.as_deref())
            .filter(|a| !a.disabled)
        else {
            return false;
        };
        let Some(message) = act.click.clone().or_else(|| act.press.clone()) else {
            return false;
        };
        self.send(message);
        true
    }

    pub fn open_menu(&mut self, id: Id) -> bool {
        let mut at = self.ui.find(id);
        while let Some(i) = at {
            let message = self.ui.items[i].act.as_deref().and_then(|a| a.menu.clone());
            if let Some(message) = message {
                self.send(message);
                return true;
            }
            let parent = self.ui.nodes[i].parent;
            at = (parent != NONE).then_some(parent as usize);
        }
        false
    }

    fn menu_key(&mut self) -> bool {
        // The menu opens at the element, not where the pointer happens to rest.
        let pointer = self.ui.input.pointer.take();
        let opened = self.open_menu(self.ui.input.focus);
        self.ui.input.pointer = pointer;
        opened
    }

    fn adjust(&mut self, id: Id, up: bool) -> bool {
        let Some(i) = self.ui.find(id) else {
            return false;
        };
        let number = self.ui.items[i].access.as_deref().and_then(|a| a.number);
        let Some(n) = number else { return false };
        self.set_number(
            id,
            if up {
                n.value + n.step
            } else {
                n.value - n.step
            },
        )
    }

    pub(crate) fn step_number(&mut self, id: Id, up: bool) {
        self.adjust(id, up);
    }

    /// Focus requested by assistive technology.
    pub(crate) fn focus(&mut self, id: Id) {
        if self.stops(None).iter().any(|s| self.ui.items[s.0].id == id) {
            if !self.ui.input.active {
                self.effects.push(Effect::TakeKeyboard);
            }
            self.enter(id);
        }
    }

    pub(crate) fn show_element(&mut self, id: Id) {
        self.asks.reveal = Some(id);
        self.dirty = true;
    }

    pub fn set_number(&mut self, id: Id, value: f64) -> bool {
        let Some(i) = self.ui.find(id) else {
            return false;
        };
        let item = &self.ui.items[i];
        let (Some(act), Some(n)) = (
            item.act.as_deref().filter(|a| !a.disabled),
            item.access.as_deref().and_then(|a| a.number),
        ) else {
            return false;
        };
        let Some(adjust) = act.adjust.clone() else {
            return false;
        };
        self.send(adjust(value.clamp(n.min, n.max)));
        true
    }

    /// Replaces the text of a field for assistive technology.
    pub fn set_text(&mut self, id: Id, text: &str) -> bool {
        let Some(editor) = self.app.editor(id) else {
            return false;
        };
        editor.select_all();
        let mut outcome = editor.insert(text);
        if text.is_empty() {
            outcome = editor.cut();
        }
        self.after_edit(id, outcome);
        true
    }

    /// Selects characters of a field by grapheme index for assistive technology.
    pub fn select_text(&mut self, id: Id, anchor: usize, caret: usize) {
        use unicode_segmentation::UnicodeSegmentation;
        if let Some(editor) = self.app.editor(id) {
            let at = |n: usize| {
                let text = editor.text();
                text.grapheme_indices(true)
                    .nth(n)
                    .map_or(text.len(), |(i, _)| i)
            };
            let (anchor, caret) = (at(anchor), at(caret));
            editor.select(anchor, caret);
            self.dirty = true;
        }
    }

    fn scroll_key(&mut self, key: Key) -> bool {
        // The scroll area around the focus, else the largest one.
        let mut target = None;
        let mut at = self.ui.find(self.ui.input.focus);
        while let Some(i) = at {
            if self.ui.nodes[i].scroll == Some(Y) {
                target = Some(self.ui.items[i].id);
                break;
            }
            let parent = self.ui.nodes[i].parent;
            at = (parent != NONE).then_some(parent as usize);
        }
        let target = target.or_else(|| {
            (0..self.ui.nodes.len())
                .filter(|&i| self.ui.nodes[i].scroll == Some(Y))
                .max_by(|&a, &b| {
                    let area = |i: usize| self.ui.nodes[i].dim[X] * self.ui.nodes[i].dim[Y];
                    area(a).total_cmp(&area(b))
                })
                .map(|i| self.ui.items[i].id)
        });
        let Some(scroll) = target.and_then(|id| self.ui.scrolls.get_mut(&id)) else {
            return false;
        };
        let page = scroll.view * 0.875;
        let to = match key.code {
            vk::UP if key.bare() => scroll.target - 40.0,
            vk::DOWN if key.bare() => scroll.target + 40.0,
            vk::PRIOR if key.bare() => scroll.target - page,
            vk::NEXT if key.bare() => scroll.target + page,
            vk::SPACE if !key.ctrl && !key.alt => {
                scroll.target + if key.shift { -page } else { page }
            }
            vk::HOME if key.bare() => 0.0,
            vk::END if key.bare() => scroll.limit,
            _ => return false,
        };
        scroll.target = to.clamp(0.0, scroll.limit);
        self.dirty = true;
        true
    }

    // Pointer

    /// Elements under a point, innermost first.
    fn hit(&self, at: Point) -> Vec<usize> {
        let mut chain = Vec::new();
        for layer in self.ui.layers.iter().rev() {
            if !layer.passive && self.hit_node(layer.nodes.start, at, &mut chain) {
                break;
            }
        }
        chain
    }

    fn hit_node(&self, i: usize, at: Point, chain: &mut Vec<usize>) -> bool {
        let (node, item) = (&self.ui.nodes[i], &self.ui.items[i]);
        let inside = node.rect().contains(at);
        if item.look.through || item.look.opacity <= 0.0 || (item.look.clip && !inside) {
            return false;
        }
        if node.first != NONE {
            let kids: Vec<usize> = children(&self.ui.nodes, i).collect();
            let raised = |i: &usize| self.ui.items[*i].look.raised;
            let (above, below): (Vec<usize>, Vec<usize>) = kids.into_iter().rev().partition(raised);
            for child in above.into_iter().chain(below) {
                if self.hit_node(child, at, chain) {
                    chain.push(i);
                    return true;
                }
            }
        }
        let solid = item.id != Id::NONE
            || item.act.is_some()
            || item.look.fill.a > 0.0
            || !matches!(item.content, Content::None);
        if inside && solid {
            chain.push(i);
        }
        inside && solid
    }

    /// What a point means to the window manager.
    pub fn region(&self, at: Point) -> Region {
        if self.modal().is_some() {
            return Region::Client;
        }
        for i in self.hit(at) {
            let item = &self.ui.items[i];
            if let Some(act) = &item.act {
                if let Some(region) = act.region {
                    return region;
                }
                if act.click.is_some()
                    || act.press.is_some()
                    || act.drag.is_some()
                    || act.cursor.is_some()
                {
                    return Region::Client;
                }
            }
        }
        Region::Client
    }

    /// Where a part of the window frame is drawn.
    pub(crate) fn region_rect(&self, region: Region) -> Option<Rect> {
        let is = |item: &crate::element::Item<A::Msg>| {
            item.act.as_deref().and_then(|a| a.region) == Some(region)
        };
        let i = self.ui.items.iter().position(is)?;
        Some(self.ui.nodes[i].rect())
    }

    pub fn cursor(&self) -> crate::element::Cursor {
        if let Some(press) = &self.press
            && let Some(i) = self.ui.find(press.id)
            && let Some(cursor) = self.ui.items[i].act.as_deref().and_then(|a| a.cursor)
        {
            return cursor;
        }
        let Some(at) = self.ui.input.pointer else {
            return Default::default();
        };
        self.hit(at)
            .into_iter()
            .find_map(|i| {
                let act = self.ui.items[i].act.as_deref()?;
                act.cursor
                    .or((act.click.is_some() || act.press.is_some()).then_some(Default::default()))
            })
            .unwrap_or_default()
    }

    fn track_hover(&mut self) {
        let chain = self.ui.input.pointer.map_or(Vec::new(), |at| self.hit(at));
        let mut hover: Vec<Id> = chain
            .iter()
            .map(|&i| self.ui.items[i].id)
            .filter(|&id| id != Id::NONE)
            .collect();
        if let (Some(at), Some(bar)) = (self.ui.input.pointer, self.thumb_under(&chain)) {
            // The thumb is not an element, so it is added by hand.
            if bar.2.grow(2.0).contains(at) {
                hover.push(bar.0.with(SCROLL.into()));
            }
        }
        if hover != self.ui.input.hover {
            self.ui.input.hover = hover;
            self.dirty = true;
        }
        let hinted = chain.iter().find_map(|&i| {
            let item = &self.ui.items[i];
            let act = item.act.as_deref()?;
            act.hint.as_ref().map(|_| item.id)
        });
        self.aim_hint(hinted.unwrap_or(Id::NONE));
    }

    fn thumb_under(&self, chain: &[usize]) -> Option<(Id, usize, Rect)> {
        chain.iter().find_map(|&i| {
            let rect = self.ui.thumb_rect(i)?;
            Some((self.ui.items[i].id, i, rect))
        })
    }

    fn aim_hint(&mut self, target: Id) {
        if target == self.hint_target {
            return;
        }
        let shown = self.ui.input.hint.take().is_some();
        if shown {
            self.hint_left = Some(self.now);
            self.dirty = true;
        }
        self.hint_target = target;
        self.hint_due = None;
        if target == Id::NONE || self.press.is_some() {
            return;
        }
        if self
            .hint_left
            .is_some_and(|t| self.now.duration_since(t) < HINT_GRACE)
        {
            self.show_hint();
        } else {
            self.hint_due = Some(self.now + HINT_DELAY);
        }
    }

    fn show_hint(&mut self) {
        let id = self.hint_target;
        if let Some(i) = self.ui.find(id)
            && let Some(text) = self.ui.items[i].act.as_deref().and_then(|a| a.hint.clone())
        {
            self.ui.input.hint = Some((id, self.ui.nodes[i].rect(), text));
            self.dirty = true;
        }
    }

    /// Gone until the pointer reaches another element.
    fn hide_hint(&mut self) {
        self.hint_due = None;
        self.hint_left = None;
        self.dirty |= self.ui.input.hint.take().is_some();
    }

    pub fn pointer_moved(&mut self, at: Point) {
        let before = self.ui.input.pointer.replace(at);
        if before == Some(at) {
            return;
        }
        let Some(press) = &mut self.press else {
            self.track_hover();
            return;
        };
        let (id, from) = (press.id, press.from);
        match &mut press.grip {
            Grip::Element { dragging } => {
                let drag = self
                    .ui
                    .find(id)
                    .and_then(|i| self.ui.items[i].act.as_deref())
                    .and_then(|a| a.drag.clone());
                let far = (at.x - from.x).abs().max((at.y - from.y).abs());
                if let Some((message, threshold)) = drag {
                    let phase = if *dragging {
                        Phase::Move
                    } else if far >= threshold {
                        *dragging = true;
                        Phase::Start
                    } else {
                        return;
                    };
                    self.send(message(Drag { phase, from, at }));
                } else {
                    self.track_hover();
                }
            }
            Grip::Text {
                origin,
                unit,
                whole,
            } => {
                if *whole && (at.x - from.x).abs() < 3.0 {
                    return;
                }
                let (mut origin, unit) = (origin.clone(), *unit);
                if std::mem::take(whole) {
                    let start = self.text_offset(id, from).unwrap_or(0);
                    origin = start..start;
                    if let Some(press) = &mut self.press {
                        press.grip = Grip::Text {
                            origin: origin.clone(),
                            unit,
                            whole: false,
                        };
                    }
                }
                if let Some(to) = self.text_offset(id, at)
                    && let Some(editor) = self.app.editor(id)
                {
                    editor.extend(origin, to, unit);
                    self.dirty = true;
                    self.wake_caret();
                }
            }
            Grip::Thumb { scroll, offset } => {
                let (id, offset) = (*scroll, *offset);
                let Some(i) = self.ui.find(id) else { return };
                let (view, Some(thumb)) = (self.ui.nodes[i].rect(), self.ui.thumb_rect(i)) else {
                    return;
                };
                let track = view.h - thumb.h;
                if track > 0.0
                    && let Some(s) = self.ui.scrolls.get_mut(&id)
                {
                    s.target = ((at.y - offset - view.y) / track * s.limit).clamp(0.0, s.limit);
                    self.ui.anim.set(id, SCROLL, s.target);
                    self.dirty = true;
                }
            }
        }
    }

    pub fn pointer_left(&mut self) {
        if self.press.is_none() && self.ui.input.pointer.take().is_some() {
            self.track_hover();
        }
    }

    fn text_offset(&self, id: Id, at: Point) -> Option<usize> {
        let i = self.ui.find(id)?;
        let Content::Field(field) = &self.ui.items[i].content else {
            return None;
        };
        let scroll = self.ui.fields.get(&id).copied().unwrap_or(0.0);
        Some(
            field
                .layout
                .byte_at(at.x - self.ui.nodes[i].rect().x + scroll),
        )
    }

    /// `clicks` counts quick presses at the same place, starting with one.
    pub fn pointer_down(&mut self, at: Point, button: Button, clicks: u32, shift: bool) {
        self.pointer_moved(at);
        self.hide_hint();
        if let Some(modal) = self.modal().map(|l| l.id) {
            let inside = self
                .ui
                .layers
                .iter()
                .filter(|l| matches!(l.place, crate::element::Place::Popup { .. }) && !l.passive)
                .any(|l| self.ui.nodes[l.nodes.start].rect().contains(at));
            if !inside {
                self.with(|app, cx| app.dismiss(modal, cx));
                return;
            }
        }
        let chain = self.hit(at);
        if button != Button::Left {
            let target = chain.iter().find_map(|&i| {
                let item = &self.ui.items[i];
                let act = item.act.as_deref()?;
                let wanted = match button {
                    Button::Middle => act.middle.is_some(),
                    Button::Right => act.menu.is_some(),
                    _ => false,
                };
                wanted.then_some(item.id)
            });
            self.aux = Some((button, target.unwrap_or(Id::NONE)));
            return;
        }
        if let Some((scroll, i, thumb)) = self.thumb_under(&chain)
            && at.x >= thumb.x
        {
            let view = self.ui.nodes[i].rect();
            let mut offset = at.y - thumb.y;
            if !(0.0..=thumb.h).contains(&offset) {
                // A press on the track jumps there and keeps dragging.
                offset = thumb.h / 2.0;
            }
            self.press = Some(Press {
                id: scroll.with(SCROLL.into()),
                from: at,
                grip: Grip::Thumb { scroll, offset },
            });
            self.ui.input.held = Some(scroll.with(SCROLL.into()));
            self.dirty = true;
            if !thumb.contains(at) {
                self.ui.input.pointer = Some(point(at.x, view.y - 1.0));
                self.pointer_moved(at);
            }
            return;
        }
        let target = chain.iter().copied().find(|&i| {
            let item = &self.ui.items[i];
            matches!(item.content, Content::Field(_))
                || item.act.as_deref().is_some_and(|a| {
                    a.click.is_some() || a.press.is_some() || a.drag.is_some() || a.double.is_some()
                })
        });
        let Some(i) = target else {
            let popup = chain.last().is_some_and(|root| {
                self.ui.layers.iter().any(|l| {
                    l.nodes.start == *root && matches!(l.place, crate::element::Place::Popup { .. })
                })
            });
            if !popup && self.ui.input.active {
                self.set_focus(Id::NONE, false);
                self.pump();
            }
            return;
        };
        let item = &self.ui.items[i];
        let id = item.id;
        if matches!(item.content, Content::Field(_)) {
            self.press_field(id, at, clicks, shift);
            return;
        }
        let Some(act) = item.act.as_deref().filter(|a| !a.disabled) else {
            return;
        };
        let press = act.press.clone();
        let double = act.double.clone().filter(|_| clicks == 2);
        let stop = act.stop != Stop::No;
        self.press = Some(Press {
            id,
            from: at,
            grip: Grip::Element { dragging: false },
        });
        self.ui.input.held = Some(id);
        self.dirty = true;
        // Buttons take the focus only while the window has the keyboard anyway, so
        // using the toolbar does not take it from a page.
        if stop && self.ui.input.active && self.ui.input.focus != id {
            self.set_focus(id, false);
            self.pump();
        }
        if let Some(message) = double.or(press) {
            self.send(message);
        }
    }

    fn press_field(&mut self, id: Id, at: Point, clicks: u32, shift: bool) {
        let fresh = self.ui.input.focus != id || !self.ui.input.active;
        let to = self.text_offset(id, at).unwrap_or(0);
        if !self.ui.input.active {
            self.effects.push(Effect::TakeKeyboard);
        }
        let unit = match clicks {
            2 => Unit::Word,
            3.. => Unit::Line,
            _ => Unit::Character,
        };
        let whole = fresh && clicks == 1 && !shift;
        if let Some(editor) = self.app.editor(id) {
            let origin = if shift && !fresh {
                let anchor = editor.anchor();
                editor.select(anchor, to);
                anchor..anchor
            } else {
                let origin = editor.unit(to, unit);
                if whole {
                    editor.select_all();
                } else {
                    editor.select(origin.start, origin.end);
                }
                origin
            };
            self.press = Some(Press {
                id,
                from: at,
                grip: Grip::Text {
                    origin,
                    unit,
                    whole,
                },
            });
        }
        self.ui.input.held = Some(id);
        self.set_focus(id, false);
        self.pump();
    }

    /// Returns whether an element used the release.
    pub fn pointer_up(&mut self, at: Point, button: Button) -> bool {
        self.pointer_moved(at);
        match button {
            Button::Left => {}
            Button::Back | Button::Forward => {
                self.event(Event::Mouse(button));
                return true;
            }
            Button::Middle | Button::Right => {
                let Some((_, id)) = self.aux.take().filter(|a| a.0 == button) else {
                    return false;
                };
                let same = self.hit(at).iter().any(|&i| self.ui.items[i].id == id);
                let act = self
                    .ui
                    .find(id)
                    .filter(|_| same)
                    .and_then(|i| self.ui.items[i].act.as_deref());
                let message = act.and_then(|a| {
                    if button == Button::Middle {
                        a.middle.clone()
                    } else {
                        a.menu.clone()
                    }
                });
                let used = message.is_some();
                if let Some(message) = message {
                    self.send(message);
                }
                return used;
            }
        }
        let Some(press) = self.press.take() else {
            return false;
        };
        self.ui.input.held = None;
        self.dirty = true;
        if let Grip::Element { dragging } = press.grip {
            let act = self
                .ui
                .find(press.id)
                .and_then(|i| self.ui.items[i].act.as_deref());
            let over = self
                .hit(at)
                .iter()
                .any(|&i| self.ui.items[i].id == press.id);
            let message = match act {
                Some(act) if dragging => act.drag.as_ref().map(|(message, _)| {
                    message(Drag {
                        phase: Phase::End,
                        from: press.from,
                        at,
                    })
                }),
                Some(act) if over => act.click.clone(),
                _ => None,
            };
            if let Some(message) = message {
                self.send(message);
            }
        }
        self.track_hover();
        true
    }

    /// Escape, or Windows took the pointer away.
    pub fn pointer_cancelled(&mut self) {
        self.aux = None;
        let Some(press) = self.press.take() else {
            return;
        };
        self.ui.input.held = None;
        self.dirty = true;
        if let Grip::Element { dragging: true } = press.grip
            && let Some((message, _)) = self
                .ui
                .find(press.id)
                .and_then(|i| self.ui.items[i].act.as_deref())
                .and_then(|a| a.drag.clone())
        {
            self.send(message(Drag {
                phase: Phase::Cancel,
                from: press.from,
                at: press.from,
            }));
        }
        self.track_hover();
    }

    pub fn is_pressed(&self) -> bool {
        self.press.is_some()
    }

    /// Distances in device-independent pixels. Touchpads report many small steps that
    /// are followed directly, a mouse wheel glides.
    pub fn wheel(&mut self, at: Point, delta: Point, fine: bool) -> bool {
        self.pointer_moved(at);
        self.hide_hint();
        for i in self.hit(at) {
            let Some(axis) = self.ui.nodes[i].scroll else {
                continue;
            };
            let id = self.ui.items[i].id;
            let Some(s) = self.ui.scrolls.get_mut(&id).filter(|s| s.limit > 0.0) else {
                continue;
            };
            // A strip scrolls sideways with an ordinary wheel.
            let by = if axis == X && delta.x == 0.0 {
                delta.y
            } else if axis == X {
                delta.x
            } else {
                delta.y
            };
            if by == 0.0 {
                continue;
            }
            s.target = (s.target + by).clamp(0.0, s.limit);
            if fine {
                self.ui.anim.set(id, SCROLL, s.target);
            }
            self.dirty = true;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::{Role, tree};
    use crate::color::Color;
    use crate::element::{FieldStyle, Place};
    use crate::geom::{Edges, rect, size};
    use crate::layout::FILL;
    use crate::scene::Side;
    use crate::text::{Family, TextStyle};
    use std::cell::RefCell;

    const BODY: TextStyle = TextStyle::new(Family::Text, 13.0, 400, 18.0);
    const INK: Color = Color::hex(0xffffff);
    const FIELD: Id = Id::new("field");
    const SAVE: Id = Id::new("save");
    const LIST: Id = Id::new("list");
    const ROW: Id = Id::new("row");
    const MENU: Id = Id::new("menu");

    #[derive(Clone, Debug, PartialEq)]
    enum Msg {
        Save,
        Menu,
        Drag(Phase),
        Row(usize),
        Later,
    }

    #[derive(Default)]
    struct Demo {
        editor: Editor,
        log: Vec<Msg>,
        menu: bool,
        edits: usize,
        events: Vec<Event>,
        built: usize,
    }

    impl App for Demo {
        type Msg = Msg;

        fn view(&mut self, ui: &mut Ui<Msg>) {
            let editor = &self.editor;
            let mut built = 0;
            ui.layer(
                Id::new("main"),
                Place::Base(rect(0.0, 0.0, 400.0, 300.0)),
                |ui| {
                    ui.column().children(|ui| {
                        ui.row().h(40.0).pad(Edges::xy(10.0, 0.0)).children(|ui| {
                            let style = FieldStyle {
                                text: BODY,
                                color: INK,
                                placeholder: INK,
                                selection: INK,
                                selected: INK,
                                caret: INK,
                            };
                            ui.field(FIELD, editor, style, "Type").w(200.0).done();
                            ui.spacer().region(Region::Caption).h(FILL).done();
                            ui.row()
                                .id(SAVE)
                                .size(60.0, 30.0)
                                .stop(true)
                                .on_click(Msg::Save)
                                .on_menu(Msg::Menu)
                                .on_drag(4.0, |d| Msg::Drag(d.phase))
                                .hint("Saves")
                                .a11y(|a| a.role = Role::Button)
                                .children(|ui| ui.text("Save", BODY, INK).done());
                        });
                        ui.column()
                            .id(LIST)
                            .h(FILL)
                            .scroll_y()
                            .arrows(Y)
                            .children(|ui| {
                                let rows = ui.visible_rows(LIST, 0.0, 20.0, 1000);
                                built = rows.len();
                                ui.row().h(rows.start as f32 * 20.0).done();
                                for i in rows.clone() {
                                    ui.row()
                                        .id(ROW.with(i as u64))
                                        .h(20.0)
                                        .stop(i == 0)
                                        .on_press(Msg::Row(i))
                                        .done();
                                }
                                ui.row().h((1000 - rows.end) as f32 * 20.0).done();
                            });
                    });
                },
            );
            self.built = built;
            if self.menu {
                let place = Place::Popup {
                    anchor: rect(330.0, 5.0, 60.0, 30.0),
                    side: Side::Bottom,
                    modal: true,
                };
                ui.layer(MENU, place, |ui| {
                    ui.row()
                        .id(MENU.with(1))
                        .size(80.0, 24.0)
                        .stop(true)
                        .on_click(Msg::Later)
                        .done();
                });
                ui.ease_layer(point(0.0, -8.0));
            }
        }

        fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) {
            if message == Msg::Menu {
                self.menu = true;
                cx.focus(MENU.with(1));
            }
            if message == Msg::Save {
                cx.send_after(Duration::from_millis(100), Msg::Later);
            }
            self.log.push(message);
        }

        fn editor(&mut self, id: Id) -> Option<&mut Editor> {
            (id == FIELD).then_some(&mut self.editor)
        }

        fn edited(&mut self, _: Id, _: &mut Cx<Msg>) {
            self.edits += 1;
        }

        fn dismiss(&mut self, layer: Id, _: &mut Cx<Msg>) {
            assert_eq!(layer, MENU);
            self.menu = false;
        }

        fn event(&mut self, event: Event, _: &mut Cx<Msg>) {
            self.events.push(event);
        }
    }

    #[derive(Clone, Default)]
    struct Board(Rc<RefCell<String>>);

    impl Clipboard for Board {
        fn read(&mut self) -> Option<String> {
            Some(self.0.borrow().clone())
        }
        fn write(&mut self, text: &str) {
            text.clone_into(&mut self.0.borrow_mut());
        }
        fn write_secret(&mut self, text: &str) -> bool {
            self.write(text);
            true
        }
        fn forget_secret(&mut self) -> bool {
            // Busy at the first attempt.
            let mut board = self.0.borrow_mut();
            let busy = board.starts_with("secret");
            *board = if busy { "again" } else { "" }.into();
            !busy
        }
    }

    struct Rig {
        rt: Runtime<Demo>,
        now: Instant,
        board: Board,
    }

    impl Rig {
        fn new() -> Self {
            let board = Board::default();
            let text = Rc::new(TextSystem::new().unwrap());
            let mut rt = Runtime::new(Demo::default(), text, Box::new(board.clone()));
            rt.set_window(size(400.0, 300.0), 1.0, rect(-100.0, -100.0, 1000.0, 800.0));
            rt.keyboard(true, false);
            let mut rig = Self {
                rt,
                now: Instant::now(),
                board,
            };
            rig.settle();
            rig.rt.app.events.clear();
            rig
        }

        fn settle(&mut self) {
            for _ in 0..200 {
                self.now += Duration::from_millis(8);
                self.rt.frame(self.now);
                if !self.rt.needs_frame() {
                    return;
                }
            }
            panic!("the interface never comes to rest");
        }

        fn click(&mut self, id: Id) {
            let at = self.rt.ui.rect(id).expect("element").center();
            self.rt.pointer_down(at, Button::Left, 1, false);
            self.rt.pointer_up(at, Button::Left);
            self.settle();
        }

        fn key(&mut self, key: Key) -> bool {
            let used = self.rt.key(key);
            self.settle();
            used
        }
    }

    #[test]
    fn a_click_needs_press_and_release_on_the_same_element() {
        let mut r = Rig::new();
        r.click(SAVE);
        assert_eq!(r.rt.app.log, [Msg::Save]);
        let at = r.rt.ui.rect(SAVE).unwrap().center();
        r.rt.pointer_down(at, Button::Left, 1, false);
        r.rt.pointer_up(point(1.0, 250.0), Button::Left);
        assert_eq!(r.rt.app.log.last(), Some(&Msg::Drag(Phase::End)));
        assert!(!r.rt.app.log[1..].contains(&Msg::Save));
    }

    #[test]
    fn eased_layers_come_go_and_turn_around_without_a_repaint() {
        let mut r = Rig::new();
        let step = |r: &mut Rig| {
            r.now += Duration::from_millis(8);
            r.rt.frame(r.now);
            let layers = r.rt.ui.take_layers();
            let menu = layers.into_iter().find(|l| l.id == MENU);
            menu.map(|l| (l.opacity, l.offset.y, l.prims.is_some()))
        };
        r.rt.app.menu = true;
        r.rt.invalidate();
        assert_eq!(step(&mut r), Some((0.0, -8.0, true)));
        let (shown, y, _) = (0..4).filter_map(|_| step(&mut r)).last().unwrap();
        assert!(shown > 0.2 && shown < 1.0 && y > -8.0 && y < 0.0);
        // It goes from where it is, with the picture that is already on the screen.
        r.rt.app.menu = false;
        r.rt.invalidate();
        assert!(r.rt.ui.rect(MENU.with(1)).is_some());
        let (mut fading, _, painted) = step(&mut r).unwrap();
        assert!(!painted && !r.rt.is_modal());
        for _ in 0..2 {
            let next = step(&mut r).unwrap().0;
            assert!(next < fading);
            fading = next;
        }
        r.rt.app.menu = true;
        r.rt.invalidate();
        step(&mut r);
        let (back, _, painted) = step(&mut r).unwrap();
        assert!(painted && back > 0.0);
        r.settle();
        assert_eq!(step(&mut r).unwrap().0, 1.0);
        r.rt.ui.anim.reduced = true;
        r.rt.app.menu = false;
        r.rt.invalidate();
        assert_eq!(step(&mut r), None);
        assert!(!r.rt.is_moving());
    }

    #[test]
    fn drags_start_after_the_threshold_and_escape_cancels() {
        let mut r = Rig::new();
        let at = r.rt.ui.rect(SAVE).unwrap().center();
        r.rt.pointer_down(at, Button::Left, 1, false);
        r.rt.pointer_moved(point(at.x + 3.0, at.y));
        assert!(r.rt.app.log.is_empty());
        r.rt.pointer_moved(point(at.x + 9.0, at.y));
        r.rt.pointer_moved(point(at.x + 12.0, at.y));
        assert!(r.key(Key::plain(vk::ESCAPE)));
        r.rt.pointer_up(at, Button::Left);
        assert_eq!(
            r.rt.app.log,
            [Phase::Start, Phase::Move, Phase::Cancel].map(Msg::Drag)
        );
    }

    #[test]
    fn typing_editing_and_clipboard_reach_the_focused_field() {
        let mut r = Rig::new();
        r.rt.text("lost");
        r.click(FIELD);
        r.rt.text("steel");
        r.key(Key::plain(b'A'.into()).ctrl());
        r.key(Key::plain(b'C'.into()).ctrl());
        assert_eq!(*r.board.0.borrow(), "steel");
        r.key(Key::plain(vk::END));
        r.key(Key::plain(b'V'.into()).ctrl());
        assert_eq!(r.rt.app.editor.text(), "steelsteel");
        r.key(Key::plain(b'Z'.into()).ctrl());
        assert_eq!(r.rt.app.editor.text(), "steel");
        assert_eq!(r.rt.app.edits, 3);
        assert!(!r.key(Key::plain(b'L'.into()).ctrl()), "not an editing key");
    }

    #[test]
    fn a_copied_secret_goes_away_by_itself() {
        let mut r = Rig::new();
        let start = Instant::now().max(r.now);
        assert!(r.rt.copy_secret("secret", Duration::from_secs(30)));
        r.rt.tick(start + Duration::from_secs(29));
        assert_eq!(*r.board.0.borrow(), "secret");
        // The clipboard is busy once, so there is another attempt.
        r.rt.tick(start + Duration::from_secs(40));
        assert_eq!(*r.board.0.borrow(), "again");
        assert!(r.rt.next_wake().is_some());
        r.rt.tick(start + Duration::from_secs(42));
        assert_eq!(*r.board.0.borrow(), "");
        assert!(r.rt.forget_due.is_none());
    }

    #[test]
    fn hidden_fields_take_no_input_method_and_give_nothing_away() {
        let mut r = Rig::new();
        r.click(FIELD);
        assert!(r.rt.is_editing() && r.rt.composes());
        r.rt.app.editor.hide();
        r.rt.text("synthetic");
        r.key(Key::plain(b'A'.into()).ctrl());
        r.key(Key::plain(b'C'.into()).ctrl());
        assert_eq!(*r.board.0.borrow(), "");
        assert!(r.rt.is_editing() && !r.rt.composes());
        r.settle();
        assert!(!format!("{:?}", r.rt.access_tree("")).contains("synthetic"));
    }

    #[test]
    fn first_click_selects_everything_and_dragging_selects_a_part() {
        let mut r = Rig::new();
        r.rt.app.editor.set("wrought iron");
        r.settle();
        r.click(FIELD);
        assert_eq!(r.rt.app.editor.selected(), "wrought iron");
        r.click(FIELD);
        assert_eq!(r.rt.app.editor.selected(), "");
        let field = r.rt.ui.rect(FIELD).unwrap();
        r.rt.pointer_down(
            point(field.x + 1.0, field.center().y),
            Button::Left,
            1,
            false,
        );
        r.rt.pointer_moved(point(field.right(), field.center().y));
        assert_eq!(r.rt.app.editor.selected(), "wrought iron");
        r.rt.pointer_up(point(field.right(), field.center().y), Button::Left);
        r.rt.pointer_down(
            point(field.x + 4.0, field.center().y),
            Button::Left,
            2,
            false,
        );
        assert_eq!(r.rt.app.editor.selected(), "wrought");
    }

    #[test]
    fn tab_walks_the_stops_and_leaves_at_the_end() {
        let mut r = Rig::new();
        r.key(Key::plain(vk::TAB));
        assert!(r.rt.ui.focus_visible(FIELD));
        r.key(Key::plain(vk::TAB));
        r.key(Key::plain(vk::RETURN));
        assert_eq!(r.rt.app.log, [Msg::Save]);
        r.key(Key::plain(vk::TAB));
        assert!(r.rt.ui.focused(ROW.with(0)));
        r.key(Key::plain(vk::DOWN));
        assert!(r.rt.ui.focused(ROW.with(1)), "arrows move inside a group");
        r.key(Key::plain(vk::TAB));
        assert_eq!(r.rt.app.events, [Event::FocusEnd { forward: true }]);
        assert!(r.rt.ui.focused(FIELD), "wraps if nobody takes the focus");
        r.key(Key::plain(vk::TAB).shift());
        assert_eq!(r.rt.app.events.len(), 2);
    }

    #[test]
    fn long_lists_build_only_visible_rows_and_follow_the_focus() {
        let mut r = Rig::new();
        assert!(r.rt.app.built < 40, "{} rows", r.rt.app.built);
        r.key(Key::plain(vk::TAB).shift());
        assert!(r.rt.ui.focused(ROW.with(0)));
        for _ in 0..60 {
            r.key(Key::plain(vk::DOWN));
        }
        let row = r.rt.ui.rect(ROW.with(60)).expect("row is built");
        assert!(row.y >= 40.0 && row.bottom() <= 300.0, "{row:?}");
        r.rt.wheel(point(100.0, 200.0), point(0.0, 100_000.0), false);
        r.settle();
        assert_eq!(r.rt.ui.rect(ROW.with(999)).unwrap().bottom(), 300.0);
    }

    #[test]
    fn the_scroll_thumb_can_be_dragged() {
        let mut r = Rig::new();
        r.rt.pointer_moved(point(200.0, 200.0));
        r.settle();
        r.rt.pointer_down(point(396.0, 45.0), Button::Left, 1, false);
        r.rt.pointer_moved(point(396.0, 299.0));
        r.settle();
        assert_eq!(r.rt.ui.rect(ROW.with(999)).unwrap().bottom(), 300.0);
        r.rt.pointer_up(point(396.0, 299.0), Button::Left);
        assert!(
            r.rt.app.log.is_empty(),
            "rows behind the bar were not pressed"
        );
    }

    #[test]
    fn a_modal_popup_holds_focus_and_closes_outside() {
        let mut r = Rig::new();
        let at = r.rt.ui.rect(SAVE).unwrap().center();
        r.rt.pointer_down(at, Button::Right, 1, false);
        r.rt.pointer_up(at, Button::Right);
        r.settle();
        assert!(r.rt.ui.focused(MENU.with(1)) && r.rt.is_modal());
        assert_eq!(r.rt.region(point(250.0, 20.0)), Region::Client);
        r.key(Key::plain(vk::TAB));
        assert!(r.rt.ui.focused(MENU.with(1)));
        r.rt.pointer_down(point(50.0, 200.0), Button::Left, 1, false);
        r.settle();
        assert!(!r.rt.app.menu && !r.rt.is_modal());
        assert!(!r.rt.app.log.iter().any(|m| matches!(m, Msg::Row(_))));
        assert_eq!(r.rt.region(point(250.0, 20.0)), Region::Caption);
        assert_eq!(r.rt.region(at), Region::Client);
    }

    #[test]
    fn hints_wait_then_show_and_hide_on_press() {
        let mut r = Rig::new();
        let at = r.rt.ui.rect(SAVE).unwrap().center();
        r.rt.pointer_moved(at);
        r.settle();
        assert!(r.rt.ui.hint().is_none());
        let due = r.rt.next_wake().expect("a wake-up for the hint");
        r.rt.tick(due);
        assert_eq!(&*r.rt.ui.hint().unwrap().1, "Saves");
        r.rt.pointer_down(at, Button::Left, 1, false);
        assert!(r.rt.ui.hint().is_none());
    }

    #[test]
    fn timers_fire_and_the_idle_interface_sleeps() {
        let mut r = Rig::new();
        r.click(SAVE);
        r.rt.pointer_left();
        r.settle();
        let due = r.rt.next_wake().unwrap();
        r.rt.tick(due);
        assert_eq!(r.rt.app.log, [Msg::Save, Msg::Later]);
        r.settle();
        assert_eq!(r.rt.next_wake(), None);
        assert!(!r.rt.needs_frame());
    }

    #[test]
    fn the_caret_stops_blinking_after_a_while() {
        let mut r = Rig::new();
        r.click(FIELD);
        r.rt.pointer_left();
        r.settle();
        let mut wakes = 0;
        while let Some(due) = r.rt.next_wake() {
            r.rt.tick(due);
            wakes += 1;
            assert!(wakes < 40);
        }
        assert!(wakes > 5 && r.rt.ui.input.caret_on);
    }

    #[test]
    fn losing_the_keyboard_to_a_page_clears_the_focus_but_another_window_does_not() {
        let mut r = Rig::new();
        r.click(FIELD);
        r.rt.keyboard(false, false);
        assert!(r.rt.ui.focused(FIELD) && !r.rt.ui.focus_visible(FIELD));
        r.rt.keyboard(true, false);
        r.rt.text("a");
        assert_eq!(r.rt.app.editor.text(), "a");
        r.rt.keyboard(false, true);
        assert!(!r.rt.ui.focused(FIELD));
        r.rt.app.events.clear();
        r.rt.keyboard(true, false);
        assert_eq!(r.rt.app.events, [Event::KeyboardArrived]);
    }

    #[test]
    fn toolbar_clicks_do_not_take_the_keyboard_from_a_page() {
        let mut r = Rig::new();
        r.rt.keyboard(false, true);
        r.click(SAVE);
        assert_eq!(r.rt.app.log, [Msg::Save]);
        assert!(!r.rt.ui.focused(SAVE) && r.rt.take_effects().is_empty());
        r.click(FIELD);
        assert_eq!(r.rt.take_effects(), [Effect::TakeKeyboard]);
    }

    #[test]
    fn assistive_technology_sees_names_values_and_actions() {
        let mut r = Rig::new();
        r.rt.app.editor.set("https://example.com");
        r.click(FIELD);
        let update = tree(&r.rt.ui, "Ferrum");
        let find = |id: Id| {
            let (_, node) = update.nodes.iter().find(|n| n.0.0 == id.0).unwrap();
            node
        };
        assert_eq!(update.focus.0, FIELD.0);
        assert_eq!(find(SAVE).label(), Some("Save"));
        assert!(find(SAVE).supports_action(accesskit::Action::Click));
        let field = find(FIELD);
        assert_eq!(field.value(), Some("https://example.com"));
        let selection = field.text_selection().unwrap();
        assert_eq!(selection.focus.character_index, 19);
        let (_, run) = update
            .nodes
            .iter()
            .find(|n| n.0 == selection.focus.node)
            .unwrap();
        assert_eq!(run.character_lengths().len(), 19);
        assert!(r.rt.set_text(FIELD, "about"));
        assert_eq!(r.rt.app.editor.text(), "about");
        assert!(r.rt.activate(SAVE) && !r.rt.activate(FIELD));
    }
}
