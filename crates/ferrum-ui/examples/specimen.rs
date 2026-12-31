//! Renders every icon and the text styles to a PNG for design review.
//! `cargo run -p ferrum-ui --example specimen -- out.png 1.5 dark`
use ferrum_ui::Id;
use ferrum_ui::color::Color;
use ferrum_ui::editor::Editor;
use ferrum_ui::element::{FieldStyle, Ui};
use ferrum_ui::geom::{Edges, rect, size};
use ferrum_ui::runtime::{App, Clipboard, Cx, Runtime};
use ferrum_ui::shape::Icon;
use ferrum_ui::text::{Family, TextStyle, TextSystem};
use ferrum_ui::win::shot::Camera;
use std::rc::Rc;
use std::time::Instant;

struct Specimen {
    dark: bool,
    editor: Editor,
}

struct NoClipboard;

impl Clipboard for NoClipboard {
    fn read(&mut self) -> Option<String> {
        None
    }
    fn write(&mut self, _: &str) {}
}

const FIELD: Id = Id::new("field");

impl App for Specimen {
    type Msg = ();

    fn view(&mut self, ui: &mut Ui<()>) {
        let (back, fore, line) = if self.dark {
            (
                Color::hex(0x1d1e21),
                Color::hex(0xecebe8),
                Color::hex(0xffffff).alpha(0.08),
            )
        } else {
            (
                Color::hex(0xf7f7f5),
                Color::hex(0x1b1c1e),
                Color::hex(0x000000).alpha(0.1),
            )
        };
        let window = ui.window();
        ui.ring = Color::hex(0x8fb0e0);
        let small = TextStyle::new(Family::Text, 11.0, 400, 14.0);
        let place = ferrum_ui::element::Place::Base(rect(0.0, 0.0, window.w, window.h));
        ui.layer(Id::new("base"), place, |ui| {
            ui.column()
                .fill(back)
                .pad(Edges::xy(20.0, 16.0))
                .gap(10.0)
                .children(|ui| {
                    for chunk in Icon::ALL.chunks(11) {
                        ui.row().gap(4.0).children(|ui| {
                            for &icon in chunk {
                                ui.column()
                                    .w(66.0)
                                    .gap(4.0)
                                    .align(ferrum_ui::layout::Align::Center)
                                    .children(|ui| {
                                        ui.stack()
                                            .size(30.0, 30.0)
                                            .radius(5.0)
                                            .border(1.0, line)
                                            .children(|ui| ui.icon(icon, 16.0, fore).done());
                                        let name = format!("{icon:?}");
                                        ui.text(&name, small, fore.alpha(0.6)).done();
                                    });
                            }
                        });
                    }
                    for (label, style) in [
                        (
                            "Ferrum 0123 Settings",
                            TextStyle::new(Family::Title, 28.0, 400, 34.0),
                        ),
                        (
                            "Tab title 13 — Straße, Ελλάδα, 日本",
                            TextStyle::new(Family::Text, 13.0, 400, 18.0),
                        ),
                        (
                            "Emphasised 13",
                            TextStyle::new(Family::Text, 13.0, 600, 18.0),
                        ),
                        (
                            "Secondary 12",
                            TextStyle::new(Family::Text, 12.0, 400, 16.0),
                        ),
                        (
                            "https://mono.example/path?q=1",
                            TextStyle::new(Family::Mono, 12.0, 350, 16.0),
                        ),
                    ] {
                        ui.text(label, style, fore).done();
                    }
                    let style = FieldStyle {
                        text: TextStyle::new(Family::Text, 13.0, 400, 18.0),
                        color: fore,
                        placeholder: fore.alpha(0.5),
                        selection: Color::hex(0x8fb0e0).alpha(0.35),
                        selected: fore,
                        caret: fore,
                    };
                    ui.row()
                        .h(30.0)
                        .w(320.0)
                        .radius(6.0)
                        .border(1.0, line)
                        .pad_xy(10.0, 0.0)
                        .children(|ui| ui.field(FIELD, &self.editor, style, "Search").done());
                });
        });
    }

    fn update(&mut self, (): (), _: &mut Cx<()>) {}

    fn editor(&mut self, id: Id) -> Option<&mut Editor> {
        (id == FIELD).then_some(&mut self.editor)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or("specimen.png".into());
    let scale: f32 = args.next().unwrap_or("1".into()).parse()?;
    let dark = args.next().as_deref() != Some("light");
    let mut editor = Editor::default();
    editor.set("example.com/selected text");
    editor.select(12, 20);
    let app = Specimen { dark, editor };
    let mut rt = Runtime::new(app, Rc::new(TextSystem::new()?), Box::new(NoClipboard));
    let window = size(820.0, 560.0);
    rt.set_window(window, scale, rect(0.0, 0.0, window.w, window.h));
    rt.keyboard(true, false);
    rt.with(|_, cx| cx.focus(FIELD));
    rt.frame(Instant::now());
    let picture = Camera::new()?.shoot(&mut rt, Color::hex(0))?;
    picture.save_png(path.as_ref())?;
    Ok(())
}
