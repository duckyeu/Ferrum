//! The element tree. Views describe it anew for every frame with a builder that writes
//! straight into an arena, so there are no per-element allocations for plain boxes.
use crate::Id;
use crate::access::Access;
use crate::color::Color;
use crate::editor::Editor;
use crate::geom::{Edges, Point, Rect, Size, point};
use crate::layout::{self, Align, Flow, Justify, Len, NONE, Node, Pin, X, Y};
use crate::motion::{Animator, Motion, QUICK, SMOOTH};
use crate::scene::{Canvas, Image, Prim, Shadow, Side};
use crate::shape::Icon;
use crate::text::{TextLayout, TextStyle, TextSystem};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Arrow,
    Text,
    ResizeX,
    Hand,
}

/// What a place in the window means to Windows. Snap Layouts, system animations and
/// assistive tools rely on real caption buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Client,
    Caption,
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Start,
    Move,
    End,
    /// Escape was pressed or the pointer was taken away. Restore the old state.
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub phase: Phase,
    pub from: Point,
    pub at: Point,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stop {
    #[default]
    No,
    /// Reached with Tab.
    Tab,
    /// Takes focus from arrow keys or assistive technology, but Tab passes by.
    Roving,
}

type OnDrag<M> = Rc<dyn Fn(Drag) -> M>;

pub(crate) struct Act<M> {
    pub click: Option<M>,
    pub press: Option<M>,
    pub middle: Option<M>,
    pub double: Option<M>,
    pub menu: Option<M>,
    /// With the distance that starts it.
    pub drag: Option<(OnDrag<M>, f32)>,
    /// Receives the value assistive technology or arrow keys ask for.
    pub adjust: Option<Rc<dyn Fn(f64) -> M>>,
    pub hint: Option<Rc<str>>,
    pub cursor: Option<Cursor>,
    pub stop: Stop,
    pub disabled: bool,
    pub region: Option<Region>,
    pub group: Option<usize>,
}

impl<M> Default for Act<M> {
    fn default() -> Self {
        Self {
            click: None,
            press: None,
            middle: None,
            double: None,
            menu: None,
            drag: None,
            adjust: None,
            hint: None,
            cursor: None,
            stop: Stop::No,
            disabled: false,
            region: None,
            group: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Look {
    pub fill: Color,
    pub stroke: (f32, Color),
    pub radius: f32,
    /// A side without rounding or border, where the element joins its neighbour.
    pub flat: Option<Side>,
    pub edge: Option<(Side, Color)>,
    pub shadow: Option<Shadow>,
    pub opacity: f32,
    pub clip: bool,
    pub raised: bool,
    /// The pointer reaches what lies below.
    pub through: bool,
    pub ring: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            fill: Color::CLEAR,
            stroke: (0.0, Color::CLEAR),
            radius: 0.0,
            flat: None,
            edge: None,
            shadow: None,
            opacity: 1.0,
            clip: false,
            raised: false,
            through: false,
            ring: 0.0,
        }
    }
}

/// Colours of a text field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldStyle {
    pub text: TextStyle,
    pub color: Color,
    pub placeholder: Color,
    pub selection: Color,
    pub selected: Color,
    pub caret: Color,
}

pub(crate) struct Field {
    pub layout: Rc<TextLayout>,
    placeholder: Option<Rc<TextLayout>>,
    style: FieldStyle,
    selection: Range<usize>,
    preedit: Range<usize>,
    caret: usize,
    /// Stands out from the rest while the field is not focused.
    emphasis: Option<Range<usize>>,
}

type Draw = Box<dyn FnOnce(&mut Canvas, Rect)>;

#[derive(Default)]
pub(crate) enum Content {
    #[default]
    None,
    Text {
        layout: Rc<TextLayout>,
        style: TextStyle,
        color: Color,
        align: Align,
        wrap: bool,
    },
    Icon(Icon, Color, f32),
    Image {
        image: Arc<Image>,
        opacity: f32,
        gray: bool,
    },
    Draw(Draw),
    Field(Field),
}

pub(crate) struct Item<M> {
    pub id: Id,
    pub look: Look,
    pub content: Content,
    pub act: Option<Box<Act<M>>>,
    pub access: Option<Box<Access>>,
}

/// Where a tree of elements is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// Part of the window, below any page.
    Base(Rect),
    /// Drawn above the page, invisible to the pointer.
    Overlay(Rect),
    /// A child window above the page that takes pointer input.
    /// The window is cut to corners of this radius, since nothing below shines through it.
    Panel(Rect, f32),
    /// An own window next to `anchor`, sized to its content.
    Popup {
        anchor: Rect,
        side: Side,
        /// Closes on a press anywhere else and holds the pointer until then.
        modal: bool,
    },
}

pub(crate) struct Layer {
    pub id: Id,
    pub place: Place,
    pub nodes: Range<usize>,
    pub opacity: f32,
    pub offset: Point,
    /// Appears and goes with a transition.
    pub eased: bool,
    pub passive: bool,
    pub prims: Vec<Prim>,
}

/// A layer that is gone from the view and still fades.
struct Leaving {
    id: Id,
    place: Place,
    rect: Rect,
    offset: Point,
    opacity: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Scroll {
    pub target: f32,
    pub limit: f32,
    pub view: f32,
    /// Position of the last frame, used to choose the rows of long lists.
    pub now: f32,
    pub live: bool,
}

/// Everything the pointer and keyboard currently act on.
#[derive(Default)]
pub(crate) struct Input {
    pub pointer: Option<Point>,
    pub hover: Vec<Id>,
    pub held: Option<Id>,
    pub focus: Id,
    /// Focus came from the keyboard, so it is shown.
    pub visible: bool,
    /// The window has the keyboard.
    pub active: bool,
    pub caret_on: bool,
    pub hint: Option<(Id, Rect, Rc<str>)>,
}

/// A finished layer on its way to the screen.
pub(crate) struct Frame {
    pub id: Id,
    pub place: Place,
    pub rect: Rect,
    pub opacity: f32,
    pub offset: Point,
    pub passive: bool,
    /// Nothing for a layer that only fades and keeps its last picture.
    pub prims: Option<Vec<Prim>>,
}

pub struct Ui<M> {
    pub(crate) nodes: Vec<Node>,
    pub(crate) items: Vec<Item<M>>,
    stack: Vec<usize>,
    pub(crate) layers: Vec<Layer>,
    /// Eased layers of the last frame, and those that are on their way out.
    eased: Vec<Leaving>,
    leaving: Vec<Leaving>,
    pub(crate) text: Rc<TextSystem>,
    pub(crate) anim: Animator,
    pub(crate) scrolls: HashMap<Id, Scroll>,
    pub(crate) fields: HashMap<Id, f32>,
    pub(crate) input: Input,
    pub(crate) scale: f32,
    pub(crate) window: Size,
    pub(crate) maximized: bool,
    pub(crate) foreground: bool,
    /// The visible part of a list changed its size, so its rows were chosen wrongly.
    pub(crate) stale: bool,
    /// Work area of the monitor in window coordinates. Popups stay inside.
    pub(crate) screen: Rect,
    /// Colour of the keyboard focus outline.
    pub ring: Color,
    /// Colour of scroll bar thumbs.
    pub thumb: Color,
}

impl<M: Clone + 'static> Ui<M> {
    pub(crate) fn new(text: Rc<TextSystem>) -> Self {
        Self {
            nodes: Vec::new(),
            items: Vec::new(),
            stack: Vec::new(),
            layers: Vec::new(),
            eased: Vec::new(),
            leaving: Vec::new(),
            text,
            anim: Animator::default(),
            scrolls: HashMap::new(),
            fields: HashMap::new(),
            input: Input {
                caret_on: true,
                ..Default::default()
            },
            scale: 1.0,
            window: Size::default(),
            maximized: false,
            foreground: true,
            stale: false,
            screen: Rect::default(),
            ring: Color::CLEAR,
            thumb: Color::CLEAR,
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn window(&self) -> Size {
        self.window
    }

    pub fn maximized(&self) -> bool {
        self.maximized
    }

    /// The window is the one the user works with.
    pub fn foreground(&self) -> bool {
        self.foreground
    }

    /// Width of one device pixel, for hairlines.
    pub fn pixel(&self) -> f32 {
        1.0 / self.scale
    }

    pub fn measure(&self, text: &str, style: TextStyle) -> Size {
        self.text.measure(text, style)
    }

    pub fn text_system(&self) -> &Rc<TextSystem> {
        &self.text
    }

    pub fn reduce_motion(&mut self, reduced: bool) {
        self.anim.reduced = reduced;
    }

    pub fn hot(&self, id: Id) -> bool {
        self.input.hover.contains(&id) && self.input.held.is_none_or(|held| held == id)
    }

    pub fn held(&self, id: Id) -> bool {
        self.input.held == Some(id) && self.input.hover.contains(&id)
    }

    pub fn focused(&self, id: Id) -> bool {
        self.input.focus == id && id != Id::NONE
    }

    pub fn focus_visible(&self, id: Id) -> bool {
        self.focused(id) && self.input.visible && self.input.active
    }

    /// The window owns the keyboard. False while a page or another window has it.
    pub fn active(&self) -> bool {
        self.input.active
    }

    pub fn pointer(&self) -> Option<Point> {
        self.input.pointer
    }

    /// The hint to show now, next to the element it belongs to.
    pub fn hint(&self) -> Option<(Rect, Rc<str>)> {
        self.input
            .hint
            .as_ref()
            .map(|(_, rect, text)| (*rect, text.clone()))
    }

    pub fn animate(&mut self, id: Id, channel: u8, target: f32, motion: Motion) -> f32 {
        self.anim.value(id, channel, target, motion)
    }

    pub fn animate_from(
        &mut self,
        id: Id,
        channel: u8,
        start: f32,
        target: f32,
        motion: Motion,
    ) -> f32 {
        self.anim.value_from(id, channel, start, target, motion)
    }

    /// Follows the pointer directly instead of easing.
    pub fn place(&mut self, id: Id, channel: u8, value: f32) -> f32 {
        self.anim.set(id, channel, value)
    }

    /// Fill for something that reacts to the pointer.
    pub fn tint(&mut self, id: Id, rest: Color, hover: Color, press: Color) -> Color {
        let (hot, held) = (self.hot(id), self.held(id));
        let hover_part = self.anim.value(id, 250, f32::from(u8::from(hot)), QUICK);
        let press_part = self.anim.value(id, 251, f32::from(u8::from(held)), QUICK);
        rest.mix(hover, hover_part).mix(press, press_part)
    }

    /// First and last row to build for a scrolling list of equal rows.
    pub fn visible_rows(&self, scroll: Id, before: f32, row: f32, count: usize) -> Range<usize> {
        let s = self.scrolls.get(&scroll).copied().unwrap_or_default();
        let view = if s.view > 0.0 { s.view } else { 2000.0 };
        let first = ((s.now - before - view * 0.25) / row).max(0.0) as usize;
        let last = ((s.now - before + view * 1.25) / row).max(0.0).ceil() as usize;
        first.min(count)..last.min(count)
    }

    pub fn scroll_position(&self, id: Id) -> f32 {
        self.scrolls.get(&id).map_or(0.0, |s| s.now)
    }

    fn push(&mut self, node: Node, content: Content) -> El<'_, M> {
        let i = self.nodes.len();
        let mut node = node;
        node.leaf = !matches!(content, Content::None);
        if let Some(&parent) = self.stack.last() {
            node.parent = parent as u32;
            let last = std::mem::replace(&mut self.nodes[parent].last, i as u32);
            if last == NONE {
                self.nodes[parent].first = i as u32;
            } else {
                self.nodes[last as usize].next = i as u32;
            }
        }
        self.nodes.push(node);
        self.items.push(Item {
            id: Id::NONE,
            look: Look::default(),
            content,
            act: None,
            access: None,
        });
        El { ui: self, i }
    }

    fn container(&mut self, flow: Flow, align: Align) -> El<'_, M> {
        self.push(
            Node {
                flow,
                align,
                ..Default::default()
            },
            Content::None,
        )
    }

    /// Left to right, centred vertically.
    pub fn row(&mut self) -> El<'_, M> {
        self.container(Flow::Row, Align::Center)
    }

    /// Top to bottom, stretched to the full width.
    pub fn column(&mut self) -> El<'_, M> {
        self.container(Flow::Column, Align::Stretch)
    }

    /// On top of each other, centred.
    pub fn stack(&mut self) -> El<'_, M> {
        self.container(Flow::Stack, Align::Center)
    }

    /// Takes up free space.
    pub fn spacer(&mut self) -> El<'_, M> {
        self.row().w(layout::FILL)
    }

    /// A single line that fades out where it does not fit.
    pub fn text(&mut self, text: &str, style: TextStyle, color: Color) -> El<'_, M> {
        let layout = self.text.layout(text, style, None);
        self.push(
            Node::default(),
            Content::Text {
                layout,
                style,
                color,
                align: Align::Start,
                wrap: false,
            },
        )
    }

    /// Text from `TextSystem::secret`. Assistive technology hears `name` instead, because
    /// every program of the person can read what it is told.
    pub fn secret(&mut self, layout: &Rc<TextLayout>, color: Color, name: &str) -> El<'_, M> {
        let content = Content::Text {
            layout: layout.clone(),
            style: layout.style(),
            color,
            align: Align::Start,
            wrap: false,
        };
        self.push(Node::default(), content).a11y(|a| {
            a.role = crate::access::Role::Label;
            a.label = Some(name.into());
        })
    }

    /// A paragraph that wraps to the available width.
    pub fn paragraph(&mut self, text: &str, style: TextStyle, color: Color) -> El<'_, M> {
        let mut el = self.text(text, style, color);
        if let Content::Text { wrap, .. } = &mut el.item().content {
            *wrap = true;
        }
        el
    }

    pub fn icon(&mut self, icon: Icon, size: f32, color: Color) -> El<'_, M> {
        self.push(Node::default(), Content::Icon(icon, color, 0.0))
            .size(size, size)
    }

    pub fn image(&mut self, image: &Arc<Image>, size: f32) -> El<'_, M> {
        self.push(
            Node::default(),
            Content::Image {
                image: image.clone(),
                opacity: 1.0,
                gray: false,
            },
        )
        .size(size, size)
    }

    /// Free drawing inside the element's rectangle.
    pub fn draw(&mut self, draw: impl FnOnce(&mut Canvas, Rect) + 'static) -> El<'_, M> {
        self.push(Node::default(), Content::Draw(Box::new(draw)))
    }

    /// An editable line. The application owns the editor and hands it out again when
    /// keys arrive for this id.
    pub fn field(
        &mut self,
        id: Id,
        editor: &Editor,
        style: FieldStyle,
        placeholder: &str,
    ) -> El<'_, M> {
        let (shown, preedit, caret) = editor.shown();
        let field = Field {
            layout: self.text.layout(&shown, style.text, None),
            placeholder: shown
                .is_empty()
                .then(|| self.text.layout(placeholder, style.text, None)),
            style,
            selection: if preedit.is_empty() {
                editor.selection()
            } else {
                0..0
            },
            preedit,
            caret,
            emphasis: None,
        };
        let line = style.text.line;
        let mut access = Access::field(editor);
        access.placeholder = (!placeholder.is_empty()).then(|| placeholder.into());
        let el = self
            .push(Node::default(), Content::Field(field))
            .id(id)
            .w(layout::FILL)
            .h(line)
            .stop(true)
            .cursor(Cursor::Text);
        el.ui.items[el.i].access = Some(Box::new(access));
        el
    }

    /// Adds a tree at a place of its own. Later layers lie above earlier ones.
    pub fn layer(&mut self, id: Id, place: Place, build: impl FnOnce(&mut Self)) {
        debug_assert!(self.stack.is_empty(), "layers cannot be nested");
        let start = self.nodes.len();
        self.stack().id(id).align(Align::Stretch).children(build);
        self.layers.push(Layer {
            id,
            place,
            nodes: start..self.nodes.len(),
            opacity: 1.0,
            offset: Point::default(),
            eased: false,
            passive: matches!(place, Place::Overlay(_)),
            prims: Vec::new(),
        });
    }

    /// Fades the layer that was added last. This costs no repaint.
    pub fn fade_layer(&mut self, opacity: f32) {
        if let Some(layer) = self.layers.last_mut() {
            layer.opacity = opacity;
        }
    }

    /// The layer that was added last comes in from `from` while it appears, and fades when
    /// the view leaves it out. The compositor moves the finished picture, so no step
    /// costs a repaint, and the pointer already finds everything at its final place.
    pub fn ease_layer(&mut self, from: Point) {
        let Some(id) = self.layers.last().map(|l| l.id) else {
            return;
        };
        let shown = self.anim.value_from(id, EASE, 0.0, 1.0, QUICK);
        let way = 1.0 - self.anim.value_from(id, EASE + 1, 0.0, 1.0, SMOOTH);
        if let Some(layer) = self.layers.last_mut() {
            layer.opacity = shown;
            layer.offset = point(from.x * way, from.y * way);
            layer.eased = true;
        }
    }

    /// The layer that was added last ignores the pointer, like a tooltip.
    pub fn passive_layer(&mut self) {
        if let Some(layer) = self.layers.last_mut() {
            layer.passive = true;
        }
    }

    pub(crate) fn take_layers(&mut self) -> Vec<Frame> {
        let nodes = &self.nodes;
        let shown = self.layers.iter_mut().map(|l| Frame {
            id: l.id,
            place: l.place,
            rect: nodes[l.nodes.start].rect(),
            opacity: l.opacity,
            offset: l.offset,
            passive: l.passive,
            prims: Some(std::mem::take(&mut l.prims)),
        });
        let leaving = self.leaving.iter().map(|l| Frame {
            id: l.id,
            place: l.place,
            rect: l.rect,
            opacity: l.opacity,
            offset: l.offset,
            passive: true,
            prims: None,
        });
        shown.chain(leaving).collect()
    }

    /// Layers that vanished since the last frame fade out, unless they come back.
    fn settle_leaving(&mut self) {
        let layers = &self.layers;
        let here = |id: Id| layers.iter().any(|l| l.id == id);
        self.leaving.append(&mut self.eased);
        self.leaving.retain(|l| !here(l.id));
        let anim = &mut self.anim;
        self.leaving.retain_mut(|l| {
            l.opacity = anim.value(l.id, EASE, 0.0, QUICK);
            l.opacity > 0.0
        });
        self.eased = layers
            .iter()
            .filter(|l| l.eased)
            .map(|l| Leaving {
                id: l.id,
                place: l.place,
                rect: self.nodes[l.nodes.start].rect(),
                offset: l.offset,
                opacity: l.opacity,
            })
            .collect();
    }

    pub(crate) fn begin(&mut self, dt: f32) {
        self.text.begin_frame();
        self.anim.begin(dt);
        self.nodes.clear();
        self.items.clear();
        self.layers.clear();
        for scroll in self.scrolls.values_mut() {
            scroll.live = false;
        }
    }

    /// Solves the layout and records what to draw. Returns true while something moves.
    pub(crate) fn finish(&mut self) -> bool {
        let mut layers = std::mem::take(&mut self.layers);
        for layer in &layers {
            self.solve(layer);
        }
        self.settle_scrolls(&layers);
        for layer in &mut layers {
            let mut prims = Vec::with_capacity(layer.nodes.len());
            self.paint(layer.nodes.start, &mut prims);
            layer.prims = prims;
        }
        self.layers = layers;
        self.settle_leaving();
        self.scrolls.retain(|_, s| s.live);
        self.anim.end()
    }

    fn solve(&mut self, layer: &Layer) {
        let (origin, size) = match layer.place {
            Place::Base(r) | Place::Overlay(r) | Place::Panel(r, _) => {
                (point(r.x, r.y), [Some(r.w), Some(r.h)])
            }
            Place::Popup { .. } => (Point::default(), [None, None]),
        };
        self.solve_at(&layer.nodes, origin, size);
        let Place::Popup { anchor, side, .. } = layer.place else {
            return;
        };
        // The content decides the size, the screen limits it, then it finds its place.
        let natural = self.nodes[layer.nodes.start].rect();
        let (w, h) = (natural.w.min(self.screen.w), natural.h.min(self.screen.h));
        let at = popup_origin(anchor, side, w, h, self.screen);
        let at = point(
            (at.x * self.scale).round() / self.scale,
            (at.y * self.scale).round() / self.scale,
        );
        self.solve_at(&layer.nodes, at, [Some(w), Some(h)]);
    }

    fn solve_at(&mut self, tree: &Range<usize>, origin: Point, size: [Option<f32>; 2]) {
        let (items, text) = (&mut self.items, &self.text);
        layout::solve(
            &mut self.nodes[..tree.end],
            tree.start,
            origin,
            size,
            &mut |i, axis, width| match &mut items[i].content {
                Content::Text {
                    layout,
                    style,
                    wrap,
                    ..
                } => {
                    if *wrap {
                        let width = (axis == Y).then_some(width.max(1.0));
                        *layout = text.layout(layout.text(), *style, width);
                    }
                    if axis == X {
                        (layout.size.w, 0.0)
                    } else {
                        (layout.size.h, layout.size.h)
                    }
                }
                _ => (0.0, 0.0),
            },
        );
    }

    /// Scroll ranges are only known after layout. Positions outside are pulled back.
    fn settle_scrolls(&mut self, layers: &[Layer]) {
        for i in layers.iter().flat_map(|l| l.nodes.clone()) {
            let Some(axis) = self.nodes[i].scroll else {
                continue;
            };
            let limit = self.nodes[i].overflow();
            let view = self.nodes[i].dim[axis];
            let id = self.items[i].id;
            let scroll = self.scrolls.entry(id).or_default();
            self.stale |= scroll.view != view;
            scroll.limit = limit;
            scroll.view = view;
            scroll.live = true;
            scroll.target = scroll.target.clamp(0.0, limit);
            let over = scroll.now - scroll.now.clamp(0.0, limit);
            if over != 0.0 {
                scroll.now -= over;
                let (now, target) = (scroll.now, scroll.target);
                if now == target {
                    self.anim.set(id, SCROLL, now);
                }
                self.nodes[i].offset -= over;
                let end = i + 1 + self.descendants(i);
                for node in &mut self.nodes[i + 1..end] {
                    node.pos[axis] += over;
                }
            }
        }
    }

    fn descendants(&self, i: usize) -> usize {
        let mut last = i;
        while self.nodes[last].last != NONE {
            last = self.nodes[last].last as usize;
        }
        last - i
    }

    fn paint(&mut self, i: usize, out: &mut Vec<Prim>) {
        let look = self.items[i].look;
        if look.opacity <= 0.0 {
            return;
        }
        let rect = self.nodes[i].rect().snap(self.scale);
        if let Some(shadow) = look.shadow {
            out.push(Prim::Shadow {
                rect,
                radius: look.radius,
                shadow: Shadow {
                    color: shadow.color.fade(look.opacity),
                    ..shadow
                },
            });
        }
        let group = look.clip || look.opacity < 1.0;
        if group {
            out.push(Prim::Push {
                // A fading element without clipping may draw outside its rectangle.
                rect: if look.clip { rect } else { rect.grow(24.0) },
                radius: if look.clip { look.radius } else { 0.0 },
                opacity: look.opacity,
            });
        }
        if look.fill.a > 0.0 && !rect.is_empty() {
            out.push(Prim::Fill {
                rect,
                radius: look.radius,
                flat: look.flat,
                color: look.fill,
            });
        }
        self.paint_content(i, rect, out);
        let mut raised = Vec::new();
        let mut child = self.nodes[i].first;
        while child != NONE {
            let c = child as usize;
            child = self.nodes[c].next;
            if self.items[c].look.raised {
                raised.push(c);
            } else {
                self.paint(c, out);
            }
        }
        for c in raised {
            self.paint(c, out);
        }
        let (width, color) = look.stroke;
        if width > 0.0 && color.a > 0.0 {
            out.push(Prim::Stroke {
                rect,
                radius: look.radius,
                flat: look.flat,
                width: self.hairline(width),
                color,
            });
        }
        if let Some((side, color)) = look.edge.filter(|e| e.1.a > 0.0) {
            out.push(Prim::Fill {
                rect: side.edge(rect, self.hairline(1.0)),
                radius: 0.0,
                flat: None,
                color,
            });
        }
        if group {
            out.push(Prim::Pop);
        }
        let id = self.items[i].id;
        if look.ring > 0.0 && self.focus_visible(id) {
            let gap = look.ring;
            out.push(Prim::Stroke {
                rect: rect.grow(gap),
                radius: look.radius + gap,
                flat: None,
                width: 2.0,
                color: self.ring,
            });
        }
        self.paint_thumb(i, out);
    }

    /// Whole device pixels, at least one.
    fn hairline(&self, width: f32) -> f32 {
        (width * self.scale).floor().max(1.0) / self.scale
    }

    fn paint_content(&mut self, i: usize, rect: Rect, out: &mut Vec<Prim>) {
        let snap = |v: f32| (v * self.scale).round() / self.scale;
        let id = self.items[i].id;
        match std::mem::take(&mut self.items[i].content) {
            Content::None => {}
            Content::Text {
                layout,
                style,
                color,
                align,
                wrap,
            } => {
                // Snapping can take most of a pixel from the box, which is no reason to
                // fade a label that fits.
                let rect = self.nodes[i].inner();
                let free = (rect.w - layout.size.w).max(0.0);
                let x = rect.x
                    + match align {
                        Align::Center => free / 2.0,
                        Align::End => free,
                        _ => 0.0,
                    };
                if color.a > 0.0 && rect.w > 0.0 {
                    out.push(Prim::Text {
                        at: point(snap(x), snap(rect.y)),
                        fade: (layout.size.w > rect.w + 0.5).then_some(rect.right()),
                        layout: layout.clone(),
                        color,
                    });
                }
                self.items[i].content = Content::Text {
                    layout,
                    style,
                    color,
                    align,
                    wrap,
                };
            }
            Content::Icon(icon, color, turn) => {
                if color.a > 0.0 {
                    out.push(Prim::Icon {
                        icon,
                        rect,
                        color,
                        turn,
                    });
                }
            }
            Content::Image {
                image,
                opacity,
                gray,
            } => out.push(Prim::Image {
                image,
                rect,
                opacity,
                gray,
            }),
            Content::Draw(draw) => draw(&mut Canvas { prims: out }, rect),
            Content::Field(field) => {
                self.paint_field(id, &field, rect, out);
                self.items[i].content = Content::Field(field);
            }
        }
    }

    fn paint_field(&mut self, id: Id, field: &Field, rect: Rect, out: &mut Vec<Prim>) {
        let focused = self.focused(id);
        let caret_width = self.hairline(1.0);
        let caret = field.layout.x_at(field.caret);
        // Keep the caret in view, and leave no empty space at the end.
        let mut scroll = if focused {
            self.fields.get(&id).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        let room = (rect.w - caret_width).max(0.0);
        scroll = scroll
            .max(caret - room)
            .min(caret)
            .min((field.layout.size.w - room).max(0.0))
            .max(0.0);
        if !focused {
            scroll = 0.0;
        }
        self.fields.insert(id, scroll);
        let x = ((rect.x - scroll) * self.scale).round() / self.scale;
        out.push(Prim::Push {
            rect,
            radius: 0.0,
            opacity: 1.0,
        });
        let style = &field.style;
        let mut selected = Vec::new();
        if focused {
            for (left, width) in field.layout.spans(field.selection.clone()) {
                selected.push(crate::geom::rect(x + left, rect.y, width, rect.h));
            }
        }
        for area in &selected {
            out.push(Prim::Fill {
                rect: area.snap(self.scale),
                radius: 2.0,
                flat: None,
                color: style.selection,
            });
        }
        let at = point(x, (rect.y * self.scale).round() / self.scale);
        let fade = (!focused && field.layout.size.w > rect.w + 0.5).then_some(rect.right());
        let emphasis = field.emphasis.clone().filter(|_| !focused);
        let (layout, color) = match &field.placeholder {
            Some(p) => (p, style.placeholder),
            None => (&field.layout, style.color),
        };
        let text = |color| Prim::Text {
            layout: layout.clone(),
            at,
            color,
            fade,
        };
        match emphasis {
            Some(e) if field.placeholder.is_none() => {
                let end = field.layout.text().len();
                for (part, color) in [
                    (0..e.start, style.placeholder),
                    (e.clone(), style.color),
                    (e.end..end, style.placeholder),
                ] {
                    for (left, width) in field.layout.spans(part) {
                        out.push(Prim::Push {
                            rect: crate::geom::rect(x + left, rect.y, width, rect.h)
                                .snap(self.scale),
                            radius: 0.0,
                            opacity: 1.0,
                        });
                        out.push(text(color));
                        out.push(Prim::Pop);
                    }
                }
            }
            _ => out.push(text(color)),
        }
        if style.selected != style.color {
            for area in selected {
                out.push(Prim::Push {
                    rect: area.snap(self.scale),
                    radius: 0.0,
                    opacity: 1.0,
                });
                out.push(Prim::Text {
                    layout: layout.clone(),
                    at,
                    color: style.selected,
                    fade: None,
                });
                out.push(Prim::Pop);
            }
        }
        if focused {
            for (left, width) in field.layout.spans(field.preedit.clone()) {
                out.push(Prim::Fill {
                    rect: crate::geom::rect(x + left, rect.bottom() - 2.0, width, 1.0)
                        .snap(self.scale),
                    radius: 0.0,
                    flat: None,
                    color: style.color,
                });
            }
            if self.input.active && self.input.caret_on && field.selection.is_empty() {
                out.push(Prim::Fill {
                    rect: crate::geom::rect(x + caret, rect.y, caret_width, rect.h)
                        .snap(self.scale),
                    radius: 0.0,
                    flat: None,
                    color: style.caret,
                });
            }
        }
        out.push(Prim::Pop);
    }

    /// The caret of the focused field in window coordinates, for input methods.
    pub(crate) fn caret_rect(&self) -> Option<Rect> {
        let i = self.find(self.input.focus)?;
        let Content::Field(field) = &self.items[i].content else {
            return None;
        };
        let rect = self.nodes[i].rect();
        let scroll = self.fields.get(&self.items[i].id).copied().unwrap_or(0.0);
        let x = rect.x - scroll + field.layout.x_at(field.preedit.start.min(field.caret));
        Some(crate::geom::rect(x, rect.y, 1.0, rect.h))
    }

    pub(crate) fn thumb_rect(&self, i: usize) -> Option<Rect> {
        let node = &self.nodes[i];
        let axis = node.scroll?;
        let limit = node.overflow();
        if axis != Y || limit < 1.0 {
            return None;
        }
        let rect = node.rect();
        let length = (rect.h * rect.h / (rect.h + limit)).clamp(28.0_f32.min(rect.h), rect.h);
        let at = node.offset / limit * (rect.h - length);
        Some(crate::geom::rect(
            rect.right() - 10.0,
            rect.y + at,
            10.0,
            length,
        ))
    }

    fn paint_thumb(&mut self, i: usize, out: &mut Vec<Prim>) {
        let id = self.items[i].id;
        if self.nodes[i].scroll != Some(Y) || id == Id::NONE {
            return;
        }
        let Some(area) = self.thumb_rect(i) else {
            return;
        };
        let bar = id.with(SCROLL.into());
        let near = self.input.hover.contains(&id) || self.input.held == Some(bar);
        let on_bar = self.input.hover.contains(&bar) || self.input.held == Some(bar);
        let shown = self.anim.value(bar, 0, f32::from(u8::from(near)), QUICK);
        let wide = self
            .anim
            .value(bar, 1, if on_bar { 6.0 } else { 3.0 }, QUICK);
        if shown > 0.0 {
            out.push(Prim::Fill {
                rect: crate::geom::rect(
                    area.right() - wide - 2.0,
                    area.y + 2.0,
                    wide,
                    area.h - 4.0,
                ),
                radius: wide / 2.0,
                flat: None,
                color: self.thumb.fade(shown),
            });
        }
    }

    pub(crate) fn find(&self, id: Id) -> Option<usize> {
        if id == Id::NONE {
            return None;
        }
        self.items.iter().position(|item| item.id == id)
    }

    /// Where an element was in the last frame, in window coordinates.
    pub fn rect(&self, id: Id) -> Option<Rect> {
        self.find(id).map(|i| self.nodes[i].rect())
    }
}

/// Animation channel of scroll positions.
pub(crate) const SCROLL: u8 = 255;
/// First of the two channels of layers that come and go.
const EASE: u8 = 252;

/// Next to the anchor on the wanted side if there is room, else on the other one, and
/// always on the screen.
fn popup_origin(anchor: Rect, side: Side, w: f32, h: f32, screen: Rect) -> Point {
    let fit = |v: f32, size: f32, lo: f32, hi: f32| v.min(hi - size).max(lo);
    let flip = |after: f32, before: f32, size: f32, lo: f32, hi: f32, first: bool| {
        let (a, b) = if first {
            (after, before)
        } else {
            (before, after)
        };
        let ok = |v: f32| v >= lo && v + size <= hi;
        if ok(a) || !ok(b) { a } else { b }
    };
    match side {
        Side::Top | Side::Bottom => {
            let y = flip(
                anchor.bottom(),
                anchor.y - h,
                h,
                screen.y,
                screen.bottom(),
                side == Side::Bottom,
            );
            point(
                fit(anchor.x, w, screen.x, screen.right()),
                fit(y, h, screen.y, screen.bottom()),
            )
        }
        Side::Left | Side::Right => {
            let x = flip(
                anchor.right(),
                anchor.x - w,
                w,
                screen.x,
                screen.right(),
                side == Side::Right,
            );
            point(
                fit(x, w, screen.x, screen.right()),
                fit(anchor.y, h, screen.y, screen.bottom()),
            )
        }
    }
}

/// An element under construction. Every method changes it in place.
#[must_use = "containers need children(), leaves can end with done()"]
pub struct El<'a, M> {
    ui: &'a mut Ui<M>,
    i: usize,
}

impl<'a, M: Clone + 'static> El<'a, M> {
    fn node(&mut self) -> &mut Node {
        &mut self.ui.nodes[self.i]
    }

    fn item(&mut self) -> &mut Item<M> {
        &mut self.ui.items[self.i]
    }

    fn look(&mut self) -> &mut Look {
        &mut self.item().look
    }

    fn act(&mut self) -> &mut Act<M> {
        self.item().act.get_or_insert_default()
    }

    /// Ends an element without children.
    pub fn done(self) {}

    pub fn children<R>(self, build: impl FnOnce(&mut Ui<M>) -> R) -> R {
        self.ui.stack.push(self.i);
        let result = build(self.ui);
        self.ui.stack.pop();
        result
    }

    /// Identity for interaction, focus, animation and assistive technology.
    pub fn id(mut self, id: Id) -> Self {
        self.item().id = id;
        self
    }

    pub fn w(mut self, len: impl Into<Len>) -> Self {
        self.node().len[X] = len.into();
        self
    }

    pub fn h(mut self, len: impl Into<Len>) -> Self {
        self.node().len[Y] = len.into();
        self
    }

    pub fn size(self, w: impl Into<Len>, h: impl Into<Len>) -> Self {
        self.w(w).h(h)
    }

    pub fn min_w(mut self, v: f32) -> Self {
        self.node().min[X] = v;
        self
    }

    pub fn max_w(mut self, v: f32) -> Self {
        self.node().max[X] = v;
        self
    }

    pub fn min_h(mut self, v: f32) -> Self {
        self.node().min[Y] = v;
        self
    }

    pub fn max_h(mut self, v: f32) -> Self {
        self.node().max[Y] = v;
        self
    }

    pub fn pad(mut self, edges: Edges) -> Self {
        self.node().pad = edges;
        self
    }

    pub fn pad_xy(self, x: f32, y: f32) -> Self {
        self.pad(Edges::xy(x, y))
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.node().gap = gap;
        self
    }

    pub fn justify(mut self, justify: Justify) -> Self {
        self.node().justify = justify;
        self
    }

    /// Placement of the children across the flow.
    pub fn align(mut self, align: Align) -> Self {
        self.node().align = align;
        self
    }

    /// Own placement across the parent's flow.
    pub fn align_self(mut self, align: Align) -> Self {
        self.node().align_self = Some(align);
        self
    }

    /// Leaves the flow. See [`Pin`].
    pub fn pin(mut self, anchor: Point, offset: Point) -> Self {
        self.node().pin = Some(Pin { anchor, offset });
        self
    }

    /// Moves the finished element without affecting its neighbours.
    pub fn shift(mut self, x: f32, y: f32) -> Self {
        self.node().shift = [x, y];
        self
    }

    /// Text alignment inside a wider element.
    pub fn text_align(mut self, to: Align) -> Self {
        if let Content::Text { align, .. } = &mut self.item().content {
            *align = to;
        }
        self
    }

    /// Clockwise turns of an icon.
    pub fn turn(mut self, turns: f32) -> Self {
        if let Content::Icon(_, _, turn) = &mut self.item().content {
            *turn = turns;
        }
        self
    }

    /// Draws the rest of a field more quietly while it is not focused.
    pub fn emphasize(mut self, range: Range<usize>) -> Self {
        if let Content::Field(field) = &mut self.item().content
            && range.end <= field.layout.text().len()
        {
            field.emphasis = Some(range);
        }
        self
    }

    /// Weakens an image, optionally without its colours.
    pub fn dim(mut self, by: f32, without_color: bool) -> Self {
        if let Content::Image { opacity, gray, .. } = &mut self.item().content {
            *opacity = by;
            *gray = without_color;
        }
        self
    }

    pub fn fill(mut self, color: Color) -> Self {
        self.look().fill = color;
        self
    }

    /// A line inside the edge.
    pub fn border(mut self, width: f32, color: Color) -> Self {
        self.look().stroke = (width, color);
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.look().radius = radius;
        self
    }

    pub fn flat(mut self, side: Side) -> Self {
        self.look().flat = Some(side);
        self
    }

    /// A one pixel line along one side.
    pub fn edge(mut self, side: Side, color: Color) -> Self {
        self.look().edge = Some((side, color));
        self
    }

    pub fn shadow(mut self, shadow: Shadow) -> Self {
        self.look().shadow = Some(shadow);
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.look().opacity = opacity;
        self
    }

    pub fn clip(mut self) -> Self {
        self.look().clip = true;
        self
    }

    /// Above its siblings.
    pub fn raise(mut self, raised: bool) -> Self {
        self.look().raised = raised;
        self
    }

    /// Only looks: the pointer reaches what lies below.
    pub fn through(mut self) -> Self {
        self.look().through = true;
        self
    }

    /// Children may be taller than the element. Needs an id.
    pub fn scroll_y(self) -> Self {
        self.scroll(Y)
    }

    pub fn scroll_x(self) -> Self {
        self.scroll(X)
    }

    fn scroll(mut self, axis: usize) -> Self {
        let id = self.item().id;
        debug_assert_ne!(id, Id::NONE, "a scrolling element needs an id first");
        let scroll = self.ui.scrolls.entry(id).or_default();
        let target = scroll.target;
        let now = self
            .ui
            .anim
            .value(id, SCROLL, target, crate::motion::SMOOTH);
        self.ui.scrolls.entry(id).or_default().now = now;
        let node = self.node();
        node.scroll = Some(axis);
        node.offset = now;
        self.clip()
    }

    /// Sent on release inside, or by Enter and Space.
    pub fn on_click(mut self, message: M) -> Self {
        self.act().click = Some(message);
        self
    }

    /// Sent as soon as the button goes down.
    pub fn on_press(mut self, message: M) -> Self {
        self.act().press = Some(message);
        self
    }

    pub fn on_middle(mut self, message: M) -> Self {
        self.act().middle = Some(message);
        self
    }

    pub fn on_double(mut self, message: M) -> Self {
        self.act().double = Some(message);
        self
    }

    /// Right click or the menu key.
    pub fn on_menu(mut self, message: M) -> Self {
        self.act().menu = Some(message);
        self
    }

    /// Follows the pointer once it moved `threshold` away.
    pub fn on_drag(mut self, threshold: f32, message: impl Fn(Drag) -> M + 'static) -> Self {
        self.act().drag = Some((Rc::new(message), threshold));
        self
    }

    /// Receives a new value from arrow keys and assistive technology.
    pub fn on_adjust(mut self, message: impl Fn(f64) -> M + 'static) -> Self {
        self.act().adjust = Some(Rc::new(message));
        self
    }

    /// Explains the element after the pointer rests on it.
    pub fn hint(mut self, text: &str) -> Self {
        self.act().hint = Some(text.into());
        self
    }

    pub fn cursor(mut self, cursor: Cursor) -> Self {
        self.act().cursor = Some(cursor);
        self
    }

    /// Takes keyboard focus. Without a tab stop it is reached with arrow keys.
    pub fn stop(mut self, tab: bool) -> Self {
        self.act().stop = if tab { Stop::Tab } else { Stop::Roving };
        self.ring(0.0)
    }

    /// Distance of the focus outline. Zero leaves drawing the focus to the view.
    pub fn ring(mut self, gap: f32) -> Self {
        self.look().ring = gap;
        self
    }

    /// Arrow keys move the focus between the stops inside.
    pub fn arrows(mut self, axis: usize) -> Self {
        self.act().group = Some(axis);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.act().disabled = disabled;
        if disabled {
            self.access().disabled = true;
        }
        self
    }

    pub fn region(mut self, region: Region) -> Self {
        self.act().region = Some(region);
        self
    }

    pub(crate) fn access(&mut self) -> &mut Access {
        self.item().access.get_or_insert_default()
    }

    /// Describes the element to assistive technology.
    pub fn a11y(mut self, describe: impl FnOnce(&mut Access)) -> Self {
        describe(self.access());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::rect;

    #[test]
    fn popups_flip_and_stay_on_screen() {
        let screen = rect(0.0, 0.0, 1000.0, 800.0);
        let anchor = rect(100.0, 40.0, 30.0, 30.0);
        let at = |anchor, side, w, h| popup_origin(anchor, side, w, h, screen);
        assert_eq!(at(anchor, Side::Bottom, 200.0, 300.0), point(100.0, 70.0));
        let low = rect(900.0, 700.0, 30.0, 30.0);
        assert_eq!(at(low, Side::Bottom, 200.0, 300.0), point(800.0, 400.0));
        assert_eq!(at(low, Side::Right, 200.0, 50.0), point(700.0, 700.0));
        assert_eq!(at(anchor, Side::Bottom, 200.0, 790.0).y, 10.0);
    }
}
