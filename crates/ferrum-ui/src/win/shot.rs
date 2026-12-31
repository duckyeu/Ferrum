//! Renders an interface into a picture without a window, for tests and design review.
use super::gfx::Gfx;
use super::paint::paint;
use super::px;
use crate::color::Color;
use crate::geom::{point, rect};
use crate::runtime::{App, Runtime};
use crate::scene::Prim;
use std::rc::Rc;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::core::{HSTRING, Result};

pub struct Camera(Rc<Gfx>);

/// Straight BGRA rows without padding.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Camera {
    pub fn new() -> Result<Self> {
        Gfx::new().map(Self)
    }

    /// Draws the layers of the last frame over a plain background.
    pub fn shoot<A: App>(&self, rt: &mut Runtime<A>, backdrop: Color) -> Result<Picture> {
        let (window, scale) = (rt.ui.window(), rt.ui.scale());
        let lists: Vec<(f32, Vec<Prim>)> = rt
            .ui
            .take_layers()
            .into_iter()
            .map(|(_, _, _, opacity, _, prims)| (opacity, prims))
            .collect();
        rt.invalidate();
        let mut all = Vec::new();
        let everything = rect(0.0, 0.0, window.w, window.h);
        for (opacity, prims) in lists {
            all.push(Prim::Push {
                rect: everything,
                radius: 0.0,
                opacity,
            });
            all.extend(prims);
            all.push(Prim::Pop);
        }
        self.render(
            &all,
            px(window.w * scale),
            px(window.h * scale),
            scale,
            backdrop,
        )
    }

    pub fn render(
        &self,
        prims: &[Prim],
        width: i32,
        height: i32,
        scale: f32,
        backdrop: Color,
    ) -> Result<Picture> {
        let size = D2D_SIZE_U {
            width: width as u32,
            height: height as u32,
        };
        let format = D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        };
        let properties = |options| D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: format,
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: options,
            ..Default::default()
        };
        // SAFETY: All resources come from one device and stay on this thread. The mapped
        // memory is only read row by row between Map and Unmap.
        unsafe {
            let dc = self
                .0
                .device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let target = dc.CreateBitmap(size, None, 0, &properties(D2D1_BITMAP_OPTIONS_TARGET))?;
            dc.SetTarget(&target);
            dc.BeginDraw();
            let area = rect(0.0, 0.0, width as f32 / scale, height as f32 / scale);
            let mut list = vec![Prim::Fill {
                rect: area,
                radius: 0.0,
                flat: None,
                color: backdrop,
            }];
            list.extend_from_slice(prims);
            let painted = paint(&self.0, &dc, &list, area, point(0.0, 0.0), scale);
            dc.EndDraw(None, None)?;
            painted?;
            let copy = dc.CreateBitmap(
                size,
                None,
                0,
                &properties(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW),
            )?;
            copy.CopyFromBitmap(None, &target, None)?;
            let mapped = copy.Map(D2D1_MAP_OPTIONS_READ)?;
            let row = width as usize * 4;
            let mut bgra = Vec::with_capacity(row * height as usize);
            for y in 0..height as usize {
                let start = mapped.bits.add(y * mapped.pitch as usize);
                bgra.extend_from_slice(std::slice::from_raw_parts(start, row));
            }
            copy.Unmap()?;
            Ok(Picture {
                width: size.width,
                height: size.height,
                bgra,
            })
        }
    }
}

impl Picture {
    pub fn pixel(&self, x: u32, y: u32) -> Color {
        let at = (y * self.width + x) as usize * 4;
        let p = &self.bgra[at..at + 4];
        Color::hex(u32::from(p[2]) << 16 | u32::from(p[1]) << 8 | u32::from(p[0]))
    }

    pub fn save_png(&self, path: &std::path::Path) -> Result<()> {
        // SAFETY: COM stays initialized for the calls. The encoder reads the pixel buffer
        // with the stride and size it really has.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = factory.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(path), 0x4000_0000)?;
            let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let (mut frame, mut options) = (None, None);
            encoder.CreateNewFrame(&mut frame, &mut options)?;
            let frame = frame.ok_or(windows::core::Error::empty())?;
            frame.Initialize(None)?;
            frame.SetSize(self.width, self.height)?;
            let mut format = GUID_WICPixelFormat32bppBGRA;
            frame.SetPixelFormat(&mut format)?;
            frame.WritePixels(self.height, self.width * 4, &self.bgra)?;
            frame.Commit()?;
            encoder.Commit()
        }
    }
}
