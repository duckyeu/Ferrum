//! Device-independent geometry and native interaction targets.
use ferrum_contract::{Bounds, Command, TabId};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub(crate) fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect {
        x,
        y,
        w: w.max(0),
        h: h.max(0),
    }
}

impl Rect {
    pub fn hit(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn inset(self, x: i32, y: i32) -> Self {
        rect(self.x + x, self.y + y, self.w - x * 2, self.h - y * 2)
    }

    pub fn pixels(self, dpi: u32) -> Bounds {
        let scale = |v: i32| (v * dpi as i32 + 48) / 96;
        Bounds {
            x: scale(self.x),
            y: scale(self.y),
            width: scale(self.x + self.w) - scale(self.x),
            height: scale(self.y + self.h) - scale(self.y),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Font {
    Body,
    Strong,
    Small,
    Label,
    Title,
    Brand,
    Icon,
    MiniIcon,
    Value,
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub dark: bool,
    pub panel: u32,
    pub bar: u32,
    pub page: u32,
    pub field: u32,
    pub ink: u32,
    pub muted: u32,
    pub faint: u32,
    pub line: u32,
    pub hover: u32,
    pub tint: u32,
    pub accent: u32,
    pub danger: u32,
}

impl Palette {
    pub fn theme(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                panel: 0x191b1f,
                bar: 0x24272b,
                page: 0x1d1f23,
                field: 0x303338,
                ink: 0xf2f2ef,
                muted: 0xb3b6bc,
                faint: 0x747981,
                line: 0x393d43,
                hover: 0x34383e,
                tint: 0x48342c,
                accent: 0xffaa7b,
                danger: 0xff8e85,
            }
        } else {
            Self {
                dark,
                panel: 0xe9ebed,
                bar: 0xf9fafb,
                page: 0xf6f7f8,
                field: 0xffffff,
                ink: 0x23262b,
                muted: 0x5d636e,
                faint: 0x8c939b,
                line: 0xd9dce1,
                hover: 0xe1e5e9,
                tint: 0xf6e5dc,
                accent: 0xa5421b,
                danger: 0xb02f31,
            }
        }
    }
}

pub(crate) enum Shape {
    Fill(Rect, u32, f32),
    Outline(Rect, u32, f32),
    Text(Rect, String, u32, Font, bool),
    Line((i32, i32), (i32, i32), u32, f32),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Send(Command),
    Tab(TabId),
    Menu,
    Resize,
    ScrollTabs(i32),
    Address,
    Search,
}

pub(crate) struct Hit {
    pub rect: Rect,
    pub action: Action,
    pub label: String,
}

#[derive(Default)]
pub(crate) struct Scene {
    pub shapes: Vec<Shape>,
    pub hits: Vec<Hit>,
    pub content: Rect,
    pub address: Rect,
    pub search: Option<Rect>,
    pub strip: Rect,
    pub start: usize,
    pub end: usize,
    pub scroll_limit: i32,
}

impl Scene {
    pub fn fill(&mut self, r: Rect, color: u32, radius: f32) {
        self.shapes.push(Shape::Fill(r, color, radius));
    }
    pub fn outline(&mut self, r: Rect, color: u32, radius: f32) {
        self.shapes.push(Shape::Outline(r, color, radius));
    }
    pub fn text(&mut self, r: Rect, text: impl Into<String>, color: u32, font: Font) {
        self.shapes
            .push(Shape::Text(r, text.into(), color, font, false));
    }
    pub fn centered(&mut self, r: Rect, text: impl Into<String>, color: u32, font: Font) {
        self.shapes
            .push(Shape::Text(r, text.into(), color, font, true));
    }
    pub fn line(&mut self, start: (i32, i32), end: (i32, i32), color: u32, width: f32) {
        self.shapes.push(Shape::Line(start, end, color, width));
    }
    pub fn target(&mut self, rect: Rect, action: Action, label: impl Into<String>) {
        self.hits.push(Hit {
            rect,
            action,
            label: label.into(),
        });
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<&Hit> {
        self.hits.iter().rev().find(|h| h.rect.hit(x, y))
    }
}
