//! Direct2D and DirectWrite over the paint DC. This keeps native EDITs and
//! Chromium's composited child HWNDs out of the shell's draw surface.
use crate::scene::{Font, Rect, Scene, Shape};
use std::collections::HashMap;
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::*,
            Gdi::HDC,
        },
    },
    core::{Result, w},
};

fn color(rgb: u32) -> D2D1_COLOR_F {
    let channel = |shift| ((rgb >> shift) & 255u32) as f32 / 255.0;
    D2D1_COLOR_F {
        r: channel(16),
        g: channel(8),
        b: channel(0),
        a: 1.0,
    }
}

fn bounds(r: Rect, inset: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x as f32 + inset,
        top: r.y as f32 + inset,
        right: (r.x + r.w) as f32 - inset,
        bottom: (r.y + r.h) as f32 - inset,
    }
}

pub(crate) struct Painter {
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    formats: HashMap<(Font, bool), IDWriteTextFormat>,
    write: IDWriteFactory,
}

impl Painter {
    pub fn new() -> Result<Self> {
        // SAFETY: Create and use the single-threaded factories only on the owning
        // Win32 thread. The bindings release all COM interfaces on drop.
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let write = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                ..Default::default()
            })?;
            let brush = target.CreateSolidColorBrush(&color(0), None)?;
            Ok(Self {
                target,
                brush,
                write,
                formats: HashMap::new(),
            })
        }
    }

    fn format(&mut self, font: Font, center: bool) -> Result<IDWriteTextFormat> {
        use Font::*;
        if let Some(format) = self.formats.get(&(font, center)) {
            return Ok(format.clone());
        }
        let family = if matches!(font, Icon | MiniIcon) {
            w!("Segoe MDL2 Assets")
        } else {
            w!("Segoe UI")
        };
        let weight = if matches!(font, Strong | Label | Title | Brand | Value) {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        let size = match font {
            Small | Label => 12.0,
            Body | Strong => 13.0,
            Icon => 15.0,
            MiniIcon => 11.0,
            Title => 25.0,
            Brand => 39.0,
            Value => 22.0,
        };
        // SAFETY: Font names and locale are static NUL-terminated UTF-16. Format
        // and inline ellipsis are kept alive by their owning COM references.
        let format = unsafe {
            let fmt = self.write.CreateTextFormat(
                family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            if center {
                fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
            if !matches!(font, Icon | MiniIcon) {
                let ellipsis = self.write.CreateEllipsisTrimmingSign(&fmt)?;
                fmt.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    },
                    &ellipsis,
                )?;
            }
            fmt
        };
        self.formats.insert((font, center), format.clone());
        Ok(format)
    }

    /// The caller holds the paint DC from BeginPaint through EndPaint.
    pub fn draw(
        &mut self,
        dc: *mut std::ffi::c_void,
        width: i32,
        height: i32,
        dpi: u32,
        scene: &Scene,
    ) -> Result<()> {
        if width <= 0 || height <= 0 {
            return Ok(());
        }
        // SAFETY: The DC is valid for this paint. All geometry is in DIPs and
        // points into stack variables valid for the duration of synchronous calls.
        unsafe {
            self.target.BindDC(
                HDC(dc),
                &RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                },
            )?;
            self.target.SetDpi(dpi as f32, dpi as f32);
            self.target
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
            self.target.BeginDraw();
            for shape in &scene.shapes {
                match shape {
                    Shape::Fill(r, c, radius) | Shape::Outline(r, c, radius) => {
                        if r.w == 0 || r.h == 0 {
                            continue;
                        }
                        let stroke = matches!(shape, Shape::Outline(..));
                        self.brush.SetColor(&color(*c));
                        let rounded = D2D1_ROUNDED_RECT {
                            rect: bounds(*r, if stroke { 0.5 } else { 0.0 }),
                            radiusX: *radius,
                            radiusY: *radius,
                        };
                        if stroke {
                            self.target
                                .DrawRoundedRectangle(&rounded, &self.brush, 1.0, None);
                        } else if *radius > 0.0 {
                            self.target.FillRoundedRectangle(&rounded, &self.brush);
                        } else {
                            self.target.FillRectangle(&rounded.rect, &self.brush);
                        }
                    }
                    Shape::Text(r, text, c, font, center) => {
                        if r.w == 0 || r.h == 0 || text.is_empty() {
                            continue;
                        }
                        let Ok(format) = self.format(*font, *center) else {
                            continue;
                        };
                        self.brush.SetColor(&color(*c));
                        self.target.DrawText(
                            &text.encode_utf16().collect::<Vec<_>>(),
                            &format,
                            &bounds(*r, 0.0),
                            &self.brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                    Shape::Line((x0, y0), (x1, y1), c, width) => {
                        self.brush.SetColor(&color(*c));
                        self.target.DrawLine(
                            windows_numerics::Vector2 {
                                X: *x0 as f32,
                                Y: *y0 as f32,
                            },
                            windows_numerics::Vector2 {
                                X: *x1 as f32,
                                Y: *y1 as f32,
                            },
                            &self.brush,
                            *width,
                            None,
                        );
                    }
                }
            }
            self.target.EndDraw(None, None)
        }
    }
}
