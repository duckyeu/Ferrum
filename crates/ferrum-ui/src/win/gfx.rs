//! The drawing devices of the interface.
//!
//! The chrome is rasterized by WARP, the CPU rasterizer of Direct3D, and composed by DWM.
//! Compared with a hardware device this starts about 160 ms sooner and keeps about 46 MB
//! of driver state out of the browser process, and small updates are not slower. Pages
//! still render on the GPU in Chromium's own process.
use crate::scene::Image;
use crate::shape::{Cmd, Icon, Paint, Shape};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::{Interface, Result};
use windows_numerics::Vector2;

pub(crate) struct Gfx {
    pub device: ID2D1Device,
    pub comp: IDCompositionDesktopDevice,
    factory: ID2D1Factory1,
    pub mitre: ID2D1StrokeStyle1,
    pub round: ID2D1StrokeStyle1,
    icons: RefCell<HashMap<Icon, (ID2D1PathGeometry1, Paint)>>,
    images: RefCell<HashMap<(u64, bool), ID2D1Bitmap1>>,
}

impl Gfx {
    pub fn new() -> Result<Rc<Self>> {
        let mut d3d: Option<ID3D11Device> = None;
        // SAFETY: Outputs are live locals. No software module is passed with WARP.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )?;
        }
        let dxgi: IDXGIDevice = d3d.ok_or(windows::core::Error::empty())?.cast()?;
        // SAFETY: Factories and devices are reference counted. All calls stay on the
        // creating thread, as the single-threaded options require.
        unsafe {
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let device = factory.CreateDevice(&dxgi)?;
            let comp: IDCompositionDesktopDevice = DCompositionCreateDevice3(&device)?;
            let style = |cap, join| {
                factory.CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES1 {
                        startCap: cap,
                        endCap: cap,
                        dashCap: cap,
                        lineJoin: join,
                        miterLimit: 8.0,
                        ..Default::default()
                    },
                    None,
                )
            };
            Ok(Rc::new(Self {
                mitre: style(D2D1_CAP_STYLE_FLAT, D2D1_LINE_JOIN_MITER)?,
                round: style(D2D1_CAP_STYLE_ROUND, D2D1_LINE_JOIN_ROUND)?,
                device,
                comp,
                factory,
                icons: RefCell::default(),
                images: RefCell::default(),
            }))
        }
    }

    pub fn geometry(&self, shape: &Shape, filled: bool) -> Result<ID2D1PathGeometry1> {
        let begin = if filled {
            D2D1_FIGURE_BEGIN_FILLED
        } else {
            D2D1_FIGURE_BEGIN_HOLLOW
        };
        let v = |p: crate::geom::Point| Vector2 { X: p.x, Y: p.y };
        // SAFETY: Every figure is ended before the next begins and before the sink closes.
        unsafe {
            let geometry = self.factory.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            let mut open = false;
            let end = |open: &mut bool, how| {
                if std::mem::take(open) {
                    sink.EndFigure(how);
                }
            };
            let arc = |to, r: f32, large, clockwise| D2D1_ARC_SEGMENT {
                point: v(to),
                size: D2D_SIZE_F {
                    width: r,
                    height: r,
                },
                rotationAngle: 0.0,
                sweepDirection: if clockwise {
                    D2D1_SWEEP_DIRECTION_CLOCKWISE
                } else {
                    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                },
                arcSize: if large {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                },
            };
            for cmd in &shape.0 {
                match *cmd {
                    Cmd::Move(p) => {
                        end(&mut open, D2D1_FIGURE_END_OPEN);
                        sink.BeginFigure(v(p), begin);
                        open = true;
                    }
                    Cmd::Line(p) if open => sink.AddLine(v(p)),
                    Cmd::Cubic(a, b, c) if open => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: v(a),
                        point2: v(b),
                        point3: v(c),
                    }),
                    Cmd::Arc(r, large, clockwise, to) if open => {
                        sink.AddArc(&arc(to, r, large, clockwise));
                    }
                    Cmd::Circle(c, r) => {
                        end(&mut open, D2D1_FIGURE_END_OPEN);
                        let (left, right) = (
                            crate::geom::point(c.x - r, c.y),
                            crate::geom::point(c.x + r, c.y),
                        );
                        sink.BeginFigure(v(left), begin);
                        sink.AddArc(&arc(right, r, false, true));
                        sink.AddArc(&arc(left, r, false, true));
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    }
                    Cmd::Close => end(&mut open, D2D1_FIGURE_END_CLOSED),
                    _ => {}
                }
            }
            end(&mut open, D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            Ok(geometry)
        }
    }

    pub fn icon(&self, icon: Icon) -> Result<(ID2D1PathGeometry1, Paint)> {
        if let Some(found) = self.icons.borrow().get(&icon) {
            return Ok(found.clone());
        }
        let (data, paint) = icon.data();
        let geometry = self.geometry(&Shape::parse(data), paint == Paint::Fill)?;
        self.icons
            .borrow_mut()
            .insert(icon, (geometry.clone(), paint));
        Ok((geometry, paint))
    }

    pub fn rounded(&self, rect: &D2D1_ROUNDED_RECT) -> Result<ID2D1RoundedRectangleGeometry> {
        // SAFETY: The rectangle is read during the call only.
        unsafe { self.factory.CreateRoundedRectangleGeometry(rect) }
    }

    pub fn image(
        &self,
        dc: &ID2D1DeviceContext,
        image: &Image,
        gray: bool,
    ) -> Result<ID2D1Bitmap1> {
        let mut cache = self.images.borrow_mut();
        if let Some(bitmap) = cache.get(&(image.id(), gray)) {
            return Ok(bitmap.clone());
        }
        // Site icons are at most 64 by 64 pixels, so the bound is a few megabytes.
        if cache.len() >= 512 {
            cache.clear();
        }
        let pixels = if gray {
            &image
                .bgra
                .as_chunks()
                .0
                .iter()
                .flat_map(|&[b, g, r, a]| {
                    let y = (u32::from(r) * 54 + u32::from(g) * 183 + u32::from(b) * 19) >> 8;
                    [y as u8, y as u8, y as u8, a]
                })
                .collect()
        } else {
            &image.bgra
        };
        // SAFETY: Image guarantees width * height * 4 bytes, so the pitch is exact.
        let bitmap = unsafe {
            dc.CreateBitmap(
                D2D_SIZE_U {
                    width: image.width,
                    height: image.height,
                },
                Some(pixels.as_ptr().cast()),
                image.width * 4,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                },
            )?
        };
        cache.insert((image.id(), gray), bitmap.clone());
        Ok(bitmap)
    }
}
