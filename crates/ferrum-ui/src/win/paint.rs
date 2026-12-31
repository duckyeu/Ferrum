//! Draws a display list with Direct2D.
use super::gfx::Gfx;
use crate::color::Color;
use crate::geom::{Point, Rect};
use crate::scene::{Prim, Shadow, Side};
use crate::shape::Paint;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

/// Icon lines in device-independent pixels.
const ICON_LINE: f32 = 1.2;
const FADE: f32 = 20.0;

pub(crate) fn color(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

fn area(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    D2D1_ROUNDED_RECT {
        rect: area(r),
        radiusX: radius,
        radiusY: radius,
    }
}

struct Painter<'a> {
    gfx: &'a Gfx,
    dc: &'a ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    base: Matrix3x2,
    scale: f32,
}

/// Replaces `damage` (in window coordinates) with what the list shows there. `shift` maps
/// window coordinates to the target, both in device-independent pixels.
pub(crate) fn paint(
    gfx: &Gfx,
    dc: &ID2D1DeviceContext,
    prims: &[Prim],
    damage: Rect,
    shift: Point,
    scale: f32,
) -> Result<()> {
    // SAFETY: The device context is in a drawing state on its own thread. Layers and clips
    // are pushed and popped in pairs, which the scope stack below guarantees.
    unsafe {
        dc.SetDpi(96.0 * scale, 96.0 * scale);
        let base = Matrix3x2::translation(shift.x, shift.y);
        dc.SetTransform(&base);
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let p = Painter {
            gfx,
            dc,
            brush: dc.CreateSolidColorBrush(&color(Color::hex(0)), None)?,
            base,
            scale,
        };
        dc.PushAxisAlignedClip(&area(damage), D2D1_ANTIALIAS_MODE_ALIASED);
        dc.Clear(None);
        let mut scopes = Vec::new();
        let mut result = Ok(());
        for prim in prims {
            match prim {
                Prim::Push {
                    rect,
                    radius,
                    opacity,
                } => {
                    let layer = *radius > 0.0 || *opacity < 1.0;
                    scopes.push(layer);
                    if !layer {
                        dc.PushAxisAlignedClip(&area(*rect), D2D1_ANTIALIAS_MODE_ALIASED);
                        continue;
                    }
                    let mask = (*radius > 0.0)
                        .then(|| gfx.rounded(&rounded(*rect, *radius)))
                        .and_then(|g| g.and_then(|g| g.cast()).ok());
                    let mut parameters = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: area(rect.intersect(damage)),
                        geometricMask: std::mem::ManuallyDrop::new(mask),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: *opacity,
                        ..Default::default()
                    };
                    dc.PushLayer(&parameters, None);
                    std::mem::ManuallyDrop::drop(&mut parameters.geometricMask);
                }
                Prim::Pop => {
                    if scopes.pop() == Some(true) {
                        dc.PopLayer();
                    } else {
                        dc.PopAxisAlignedClip();
                    }
                }
                _ if prim.bounds().intersect(damage).is_empty() => {}
                _ => result = result.and(p.draw(prim)),
            }
        }
        dc.PopAxisAlignedClip();
        result
    }
}

impl Painter<'_> {
    fn set(&self, c: Color) -> &ID2D1SolidColorBrush {
        // SAFETY: The brush belongs to this device context.
        unsafe { self.brush.SetColor(&color(c)) };
        &self.brush
    }

    fn fill(&self, rect: Rect, radius: f32, c: Color) {
        let brush = self.set(c);
        // SAFETY: Plain drawing calls between BeginDraw and EndDraw.
        unsafe {
            if radius <= 0.0 {
                self.dc.FillRectangle(&area(rect), brush);
            } else {
                self.dc.FillRoundedRectangle(&rounded(rect, radius), brush);
            }
        }
    }

    /// Draws a shape whose flat side continues outside of the visible rectangle.
    fn open(&self, rect: Rect, radius: f32, flat: Option<Side>, draw: impl FnOnce(Rect)) {
        let Some(side) = flat else {
            draw(rect);
            return;
        };
        // SAFETY: The clip is popped right after the shape.
        unsafe {
            self.dc
                .PushAxisAlignedClip(&area(rect), D2D1_ANTIALIAS_MODE_ALIASED);
            draw(side.extend(rect, radius + 2.0));
            self.dc.PopAxisAlignedClip();
        }
    }

    fn shadow(&self, rect: Rect, radius: f32, s: &Shadow) {
        // Its lower edge starts level with the surface, so no solid band shows below.
        let rect = rect.grow(-s.drop).offset(0.0, s.drop);
        let radius = (radius - s.drop).max(0.0);
        let step = 1.0 / self.scale;
        self.fill(rect, radius, s.color);
        // One ring per device pixel with a quadratic falloff.
        let mut d = 0.0;
        while d < s.blur {
            let part = 1.0 - (d + step / 2.0) / s.blur;
            let brush = self.set(s.color.fade(part * part));
            let ring = rounded(rect.grow(d + step / 2.0), radius + d + step / 2.0);
            // SAFETY: Plain drawing call between BeginDraw and EndDraw.
            unsafe { self.dc.DrawRoundedRectangle(&ring, brush, step, None) };
            d += step;
        }
    }

    fn draw(&self, prim: &Prim) -> Result<()> {
        let dc = self.dc;
        match prim {
            Prim::Fill {
                rect,
                radius,
                flat,
                color,
            } => self.open(*rect, *radius, *flat, |r| self.fill(r, *radius, *color)),
            Prim::Stroke {
                rect,
                radius,
                flat,
                width,
                color,
            } => {
                let brush = self.set(*color);
                self.open(*rect, *radius, *flat, |r| {
                    let inner = r.grow(-width / 2.0);
                    let shape = rounded(inner, (radius - width / 2.0).max(0.0));
                    // SAFETY: Plain drawing call between BeginDraw and EndDraw.
                    unsafe { dc.DrawRoundedRectangle(&shape, brush, *width, None) };
                });
            }
            Prim::Shadow {
                rect,
                radius,
                shadow,
            } => self.shadow(*rect, *radius, shadow),
            Prim::Text {
                layout,
                at,
                color,
                fade,
            } => self.text(layout, *at, *color, *fade)?,
            Prim::Icon {
                icon,
                rect,
                color,
                turn,
            } => {
                let (geometry, paint) = self.gfx.icon(*icon)?;
                let unit = rect.w / 16.0;
                let center = rect.center();
                let mut local =
                    Matrix3x2::scale(unit, unit) * Matrix3x2::translation(rect.x, rect.y);
                if *turn != 0.0 {
                    local = local
                        * Matrix3x2::rotation_around(
                            turn * 360.0,
                            Vector2 {
                                X: center.x,
                                Y: center.y,
                            },
                        );
                }
                let brush = self.set(*color);
                let line = (ICON_LINE * self.scale).max(1.0) / self.scale / unit;
                // SAFETY: Resources belong to this device. The transform is restored.
                unsafe {
                    dc.SetTransform(&(local * self.base));
                    match paint {
                        Paint::Fill => dc.FillGeometry(&geometry, brush, None),
                        Paint::Stroke => {
                            dc.DrawGeometry(&geometry, brush, line, &self.gfx.mitre);
                        }
                    }
                    dc.SetTransform(&self.base);
                }
            }
            Prim::Shape {
                shape,
                color,
                stroke,
                ..
            } => {
                let geometry = self.gfx.geometry(shape, stroke.is_none())?;
                let brush = self.set(*color);
                // SAFETY: Resources belong to this device.
                unsafe {
                    match stroke {
                        Some(w) => dc.DrawGeometry(&geometry, brush, *w, &self.gfx.round),
                        None => dc.FillGeometry(&geometry, brush, None),
                    }
                }
            }
            Prim::Image {
                image,
                rect,
                opacity,
                gray,
            } => {
                let bitmap = self.gfx.image(dc, image, *gray)?;
                let exact = (rect.w * self.scale - image.width as f32).abs() < 0.5;
                // SAFETY: The bitmap belongs to this device.
                unsafe {
                    dc.DrawBitmap(
                        &bitmap,
                        Some(&area(*rect)),
                        *opacity,
                        if exact {
                            D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
                        } else {
                            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
                        },
                        None,
                        None,
                    );
                }
            }
            Prim::Push { .. } | Prim::Pop => {}
        }
        Ok(())
    }

    fn text(
        &self,
        layout: &crate::text::TextLayout,
        at: Point,
        c: Color,
        fade: Option<f32>,
    ) -> Result<()> {
        let origin = Vector2 { X: at.x, Y: at.y };
        let options = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
        // SAFETY: Layout and brushes are alive for the calls. Gradient stops are copied.
        unsafe {
            let Some(right) = fade else {
                self.dc
                    .DrawTextLayout(origin, &layout.raw, self.set(c), options);
                return Ok(());
            };
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color(c),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color(c.alpha(0.0)),
                },
            ];
            let stops = self.dc.CreateGradientStopCollection(
                &stops,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_BUFFER_PRECISION_8BPC_UNORM,
                D2D1_EXTEND_MODE_CLAMP,
                D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
            )?;
            let start = (right - FADE).max(at.x);
            let brush = self.dc.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: start, Y: at.y },
                    endPoint: Vector2 { X: right, Y: at.y },
                },
                None,
                &stops,
            )?;
            // Glyphs look heavier with a gradient, so only the end of the line gets it.
            // Colour glyphs ignore the brush, therefore the edge is also a clip.
            let solid = self.set(c);
            let parts: [(f32, f32, &ID2D1Brush); 2] = [
                (at.x - 4.0, start, &solid.cast()?),
                (start, right, &brush.cast()?),
            ];
            for (from, to, brush) in parts {
                let clip = crate::geom::rect(from, at.y - 4.0, to - from, 1e4);
                self.dc
                    .PushAxisAlignedClip(&area(clip), D2D1_ANTIALIAS_MODE_ALIASED);
                self.dc.DrawTextLayout(origin, &layout.raw, brush, options);
                self.dc.PopAxisAlignedClip();
            }
        }
        Ok(())
    }
}
