//! Controls shared by the toolbar, lists and pages. Every one is a real control with a
//! name, a role and keyboard operation.
use crate::app::Msg;
use crate::theme::{BODY, Palette, SMALL, STRONG, radius};
use ferrum_ui::Id;
use ferrum_ui::access::Role;
use ferrum_ui::color::Color;
use ferrum_ui::editor::Editor;
use ferrum_ui::element::{Cursor, FieldStyle, Ui};
use ferrum_ui::geom::{Edges, point};
use ferrum_ui::layout::{Align, FILL, X};
use ferrum_ui::motion::SMOOTH;
use ferrum_ui::shape::Icon;
use ferrum_ui::text::TextStyle;

pub type View = Ui<Msg>;

#[derive(Clone, Copy)]
pub struct IconButton<'a> {
    pub icon: Icon,
    pub label: &'a str,
    pub keys: &'static str,
    pub automation: &'static str,
    pub enabled: bool,
    /// Reached with Tab. Buttons inside rows have a key instead.
    pub stop: bool,
    pub width: f32,
    pub height: f32,
    pub glyph: f32,
    /// Shows that this is where the user is.
    pub on: bool,
    /// Ends in half circles, for buttons inside a pill.
    pub round: bool,
}

impl<'a> IconButton<'a> {
    pub const fn new(icon: Icon, label: &'a str, automation: &'static str) -> Self {
        Self {
            icon,
            label,
            keys: "",
            automation,
            enabled: true,
            stop: true,
            width: 32.0,
            height: 30.0,
            glyph: 16.0,
            on: false,
            round: false,
        }
    }

    pub fn show(self, ui: &mut View, c: &Palette, id: Id, message: Msg) {
        let rest = if self.on { c.chosen } else { Color::CLEAR };
        let fill = if self.enabled {
            ui.tint(id, rest, if self.on { c.chosen } else { c.hover }, c.press)
        } else {
            Color::CLEAR
        };
        let ink = if !self.enabled {
            c.faint.fade(0.55)
        } else if self.on || ui.hot(id) {
            c.text
        } else {
            c.soft
        };
        let hint = if self.keys.is_empty() {
            self.label.to_owned()
        } else {
            format!("{}  ({})", self.label, self.keys)
        };
        let mut button = ui
            .stack()
            .id(id)
            .size(self.width, self.height)
            .radius(if self.round {
                self.height / 2.0
            } else {
                radius::CONTROL
            })
            .fill(fill)
            .on_click(message)
            .hint(&hint);
        if self.stop {
            button = button.stop(true);
        }
        button
            .disabled(!self.enabled)
            .a11y(|a| {
                a.role = Role::Button;
                a.label = Some(self.label.into());
                a.automation = Some(self.automation);
                a.shortcut = (!self.keys.is_empty()).then_some(self.keys);
            })
            .children(|ui| ui.icon(self.icon, self.glyph, ink).done());
    }
}

/// A push button with a text.
pub fn button(ui: &mut View, c: &Palette, id: Id, label: &str, primary: bool, message: Msg) {
    let (rest, hover, press, ink) = if primary {
        (
            c.accent,
            c.accent.mix(c.text, 0.12),
            c.accent.mix(c.page, 0.15),
            c.on_accent,
        )
    } else {
        (Color::CLEAR, c.hover, c.press, c.text)
    };
    let fill = ui.tint(id, rest, hover, press);
    let border = if primary { Color::CLEAR } else { c.outline };
    ui.stack()
        .id(id)
        .h(30.0)
        .pad(Edges::xy(14.0, 0.0))
        .min_w(72.0)
        .radius(radius::ROW)
        .fill(fill)
        .border(1.0, border)
        .on_click(message)
        .stop(true)
        .ring(2.0)
        .a11y(|a| a.role = Role::Button)
        .children(|ui| ui.text(label, BODY, ink).done());
}

/// A choice between a few values, all visible. The mark slides to the chosen one.
pub fn segments(ui: &mut View, c: &Palette, id: Id, label: &str, options: &[(&str, bool, Msg)]) {
    // The wider of both weights, so nothing moves when the choice changes.
    let widths: Vec<f32> = options
        .iter()
        .map(|o| {
            ui.measure(o.0, STRONG)
                .w
                .max(ui.measure(o.0, BODY).w)
                .ceil()
                + 24.0
        })
        .collect();
    let mut mark = None;
    let mut x = 2.0;
    for (width, option) in widths.iter().zip(options) {
        if option.1 {
            mark = Some((x, *width));
        }
        x += width + 2.0;
    }
    ui.row()
        .id(id)
        .arrows(X)
        .h(30.0)
        .radius(radius::ROW)
        .border(1.0, c.line)
        .fill(c.field)
        .pad(Edges::all(2.0))
        .gap(2.0)
        .a11y(|a| {
            a.role = Role::RadioGroup;
            a.label = Some(label.into());
            a.count = Some(options.len());
        })
        .children(|ui| {
            if let Some((x, width)) = mark {
                let x = ui.animate(id, 0, x, SMOOTH);
                let width = ui.animate(id, 1, width, SMOOTH);
                ui.row()
                    .pin(point(0.0, 0.0), point(x, 2.0))
                    .size(width, 26.0)
                    .radius(radius::CONTROL)
                    .fill(c.tab)
                    .border(1.0, c.outline)
                    .done();
            }
            for (i, (text, on, message)) in options.iter().enumerate() {
                let id = id.with(i as u64 + 1);
                let hover = if *on { Color::CLEAR } else { c.hover };
                let fill = ui.tint(id, Color::CLEAR, hover, c.press);
                ui.stack()
                    .id(id)
                    .size(widths[i], 26.0)
                    .radius(radius::CONTROL)
                    .fill(fill)
                    .on_click(message.clone())
                    .stop(*on)
                    .ring(1.0)
                    .a11y(|a| {
                        a.role = Role::RadioButton;
                        a.toggled = Some(*on);
                        a.index = Some(i);
                    })
                    .children(|ui| {
                        let ink = if *on { c.text } else { c.soft };
                        ui.text(text, if *on { STRONG } else { BODY }, ink).done();
                    });
            }
        });
}

pub fn switch(ui: &mut View, c: &Palette, id: Id, label: &str, on: bool, message: Msg) {
    let at = ui.animate(id, 0, f32::from(u8::from(on)), SMOOTH);
    let rest = c.field.mix(c.accent, at);
    let fill = ui.tint(id, rest, rest.mix(c.text, 0.08), rest.mix(c.text, 0.16));
    let knob = c.soft.mix(c.on_accent, at);
    ui.row()
        .id(id)
        .size(38.0, 20.0)
        .radius(10.0)
        .fill(fill)
        .border(1.0, c.outline.mix(c.accent, at))
        .on_click(message)
        .stop(true)
        .ring(2.0)
        .a11y(|a| {
            a.role = Role::Switch;
            a.label = Some(label.into());
            a.toggled = Some(on);
        })
        .children(|ui| {
            ui.row()
                .pin(point(0.0, 0.5), point(4.0 + 18.0 * at, 0.0))
                .size(12.0, 12.0)
                .radius(6.0)
                .fill(knob)
                .done();
        });
}

pub fn field_style(c: &Palette, text: TextStyle) -> FieldStyle {
    FieldStyle {
        text,
        color: c.text,
        placeholder: c.faint,
        selection: c.select,
        selected: c.text,
        caret: c.text,
    }
}

/// A search field for a list on a page.
pub fn search(ui: &mut View, c: &Palette, id: Id, editor: &Editor, label: &'static str) {
    let focused = ui.focused(id) && ui.active();
    let border = if focused { c.accent } else { c.line };
    let width = if focused { 1.5 } else { 1.0 };
    ui.row()
        .id(id.with(1))
        .h(34.0)
        .w(FILL)
        .radius(radius::ROW)
        .fill(c.field)
        .border(width, border)
        .pad(Edges::xy(10.0, 0.0))
        .gap(8.0)
        .cursor(Cursor::Text)
        .children(|ui| {
            ui.icon(Icon::Search, 16.0, c.faint).done();
            ui.field(id, editor, field_style(c, BODY), label)
                .a11y(|a| {
                    a.label = Some(label.into());
                    a.automation = Some("search");
                })
                .done();
            if !editor.text().is_empty() {
                let clear = IconButton {
                    width: 22.0,
                    height: 22.0,
                    glyph: 12.0,
                    ..IconButton::new(Icon::Close, "Clear", "search.clear")
                };
                clear.show(ui, c, id.with(2), Msg::ClearField(id));
            }
        });
}

/// A small label with a border, for states such as "Not secure" or a zoom level.
pub fn chip(ui: &mut View, c: &Palette, text: &str, ink: Color) {
    ui.row()
        .h(20.0)
        .radius(radius::MARK)
        .border(1.0, c.line)
        .pad(Edges::xy(6.0, 0.0))
        .align(Align::Center)
        .children(|ui| ui.text(text, SMALL, ink).done());
}
