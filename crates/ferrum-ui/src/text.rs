//! Text measurement and layout with DirectWrite. Layouts are cached because the same few
//! hundred labels come back every frame.
use crate::geom::{Point, Rect, Size, rect, size};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{BOOL, HSTRING, Result};
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    /// Interface and running text.
    Text,
    /// Page titles and large figures.
    Title,
    Mono,
    /// Windows caption glyphs.
    Symbol,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub family: Family,
    pub size: f32,
    pub weight: u16,
    /// Line height. Capitals are centred in it, so text lines up with icons.
    pub line: f32,
}

impl TextStyle {
    pub const fn new(family: Family, size: f32, weight: u16, line: f32) -> Self {
        Self {
            family,
            size,
            weight,
            line,
        }
    }

    pub const fn weight(self, weight: u16) -> Self {
        Self { weight, ..self }
    }
}

pub struct TextLayout {
    pub(crate) raw: IDWriteTextLayout,
    id: u64,
    text: Box<str>,
    style: TextStyle,
    width: Option<u32>,
    /// Only drawn: never cached, printed or read out.
    secret: bool,
    pub size: Size,
}

impl std::fmt::Debug for TextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} {:?}", self.spoken(), self.size)
    }
}

impl Drop for TextLayout {
    fn drop(&mut self) {
        if self.secret {
            self.text.zeroize();
        }
    }
}

impl PartialEq for TextLayout {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl TextLayout {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn style(&self) -> TextStyle {
        self.style
    }

    /// What may leave the window by other ways than its picture.
    pub(crate) fn spoken(&self) -> &str {
        if self.secret { "" } else { &self.text }
    }

    pub(crate) fn ink(&self, at: Point) -> Rect {
        rect(at.x, at.y, self.size.w, self.size.h).grow(4.0)
    }

    fn utf16(&self, byte: usize) -> u32 {
        self.text[..byte].encode_utf16().count() as u32
    }

    fn byte(&self, utf16: u32) -> usize {
        let mut units = 0;
        self.text
            .char_indices()
            .find(|(_, c)| {
                let here = units >= utf16;
                units += c.len_utf16() as u32;
                here
            })
            .map_or(self.text.len(), |(i, _)| i)
    }

    /// Horizontal caret position in front of a byte offset.
    pub fn x_at(&self, byte: usize) -> f32 {
        let (mut x, mut y) = (0.0, 0.0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: Every output points to a live local.
        let found = unsafe {
            self.raw
                .HitTestTextPosition(self.utf16(byte), false, &mut x, &mut y, &mut metrics)
        };
        if found.is_ok() { x } else { 0.0 }
    }

    /// The caret position closest to a horizontal offset.
    pub fn byte_at(&self, x: f32) -> usize {
        let (mut trailing, mut inside) = (BOOL(0), BOOL(0));
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: Every output points to a live local.
        let found = unsafe {
            self.raw.HitTestPoint(
                x,
                self.style.line / 2.0,
                &mut trailing,
                &mut inside,
                &mut metrics,
            )
        };
        if found.is_err() {
            return 0;
        }
        self.byte(
            metrics.textPosition
                + if trailing.as_bool() {
                    metrics.length
                } else {
                    0
                },
        )
    }

    /// Horizontal spans covered by a byte range. Mixed directions give several.
    pub fn spans(&self, range: Range<usize>) -> Vec<(f32, f32)> {
        if range.is_empty() {
            return Vec::new();
        }
        let (start, end) = (self.utf16(range.start), self.utf16(range.end));
        let mut found = [DWRITE_HIT_TEST_METRICS::default(); 16];
        let mut count = 0;
        // SAFETY: The slice bounds the output and count is a live local.
        let done = unsafe {
            self.raw
                .HitTestTextRange(start, end - start, 0.0, 0.0, Some(&mut found), &mut count)
        };
        if done.is_err() {
            return Vec::new();
        }
        found[..count as usize]
            .iter()
            .map(|m| (m.left, m.width))
            .collect()
    }
}

#[derive(Default)]
struct Cache {
    layouts: HashMap<u64, (Rc<TextLayout>, u32)>,
    formats: HashMap<(Family, u32, u16, u32), IDWriteTextFormat>,
    frame: u32,
    created: u64,
}

pub struct TextSystem {
    factory: IDWriteFactory,
    families: [HSTRING; 5],
    cache: RefCell<Cache>,
}

impl TextSystem {
    pub fn new() -> Result<Self> {
        // SAFETY: Creates a reference counted object, no preconditions.
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let mut fonts = None;
        // SAFETY: The output is a live local.
        unsafe { factory.GetSystemFontCollection(&mut fonts, false)? };
        let pick = |names: &[&str]| {
            names
                .iter()
                .map(|n| HSTRING::from(*n))
                .find(|name| {
                    let (mut index, mut exists) = (0, BOOL(0));
                    fonts.as_ref().is_some_and(|fonts| {
                        // SAFETY: Both outputs are live locals and the name is terminated.
                        unsafe { fonts.FindFamilyName(name, &mut index, &mut exists) }.is_ok()
                            && exists.as_bool()
                    })
                })
                .unwrap_or_else(|| "Segoe UI".into())
        };
        Ok(Self {
            families: [
                pick(&["Segoe UI Variable Text"]),
                pick(&["Bahnschrift"]),
                pick(&["Cascadia Mono", "Consolas"]),
                pick(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]),
                pick(&["Segoe UI Variable Small"]),
            ],
            factory,
            cache: RefCell::default(),
        })
    }

    /// Drops layouts that no recent frame used.
    pub(crate) fn begin_frame(&self) {
        let mut cache = self.cache.borrow_mut();
        cache.frame += 1;
        let frame = cache.frame;
        if cache.layouts.len() > 1024 {
            cache.layouts.retain(|_, (_, used)| *used + 2 >= frame);
        }
    }

    pub fn measure(&self, text: &str, style: TextStyle) -> Size {
        self.layout(text, style, None).size
    }

    /// One line without a width, wrapped lines with one.
    pub fn layout(&self, text: &str, style: TextStyle, width: Option<f32>) -> Rc<TextLayout> {
        let width = width.map(f32::to_bits);
        let key = {
            let mut hasher = DefaultHasher::new();
            text.hash(&mut hasher);
            (
                style.family,
                style.size.to_bits(),
                style.weight,
                style.line.to_bits(),
                width,
            )
                .hash(&mut hasher);
            hasher.finish()
        };
        let cache = &mut *self.cache.borrow_mut();
        if let Some((layout, used)) = cache.layouts.get_mut(&key)
            && *layout.text == *text
            && layout.style == style
            && layout.width == width
        {
            *used = cache.frame;
            return layout.clone();
        }
        cache.created += 1;
        let layout = Rc::new(
            self.create(cache, text, style, width)
                // Only memory exhaustion makes DirectWrite refuse a layout.
                .expect("DirectWrite could not lay out text"),
        );
        cache.layouts.insert(key, (layout.clone(), cache.frame));
        layout
    }

    /// Text that is shown for a moment. This copy is wiped with the last reference, the
    /// one that DirectWrite keeps is only freed.
    pub fn secret(&self, text: &str, style: TextStyle, width: f32) -> Rc<TextLayout> {
        let cache = &mut *self.cache.borrow_mut();
        cache.created += 1;
        let mut layout = self
            .create(cache, text, style, Some(width.to_bits()))
            .expect("DirectWrite could not lay out text");
        layout.secret = true;
        Rc::new(layout)
    }

    fn create(
        &self,
        cache: &mut Cache,
        text: &str,
        style: TextStyle,
        width: Option<u32>,
    ) -> Result<TextLayout> {
        let key = (
            style.family,
            style.size.to_bits(),
            style.weight,
            style.line.to_bits(),
        );
        let format = match cache.formats.get(&key) {
            Some(format) => format,
            None => {
                let family = match style.family {
                    // The optical size for captions has sturdier strokes.
                    Family::Text if style.size < 12.5 => &self.families[4],
                    Family::Text => &self.families[0],
                    Family::Title => &self.families[1],
                    Family::Mono => &self.families[2],
                    Family::Symbol => &self.families[3],
                };
                // SAFETY: Plain value arguments and terminated strings.
                let format = unsafe {
                    let format = self.factory.CreateTextFormat(
                        family,
                        None,
                        DWRITE_FONT_WEIGHT(style.weight.into()),
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        style.size,
                        windows::core::w!(""),
                    )?;
                    format.SetLineSpacing(
                        DWRITE_LINE_SPACING_METHOD_UNIFORM,
                        style.line,
                        // Capitals are about 0.7 em tall.
                        style.line / 2.0 + style.size * 0.355,
                    )?;
                    format
                };
                cache.formats.entry(key).or_insert(format)
            }
        };
        // At most one unit for each byte.
        let mut units = Zeroizing::new(Vec::with_capacity(text.len()));
        units.extend(text.encode_utf16());
        let limit = width.map_or(f32::MAX, f32::from_bits);
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: The slice carries its length and the output is a live local.
        let raw = unsafe {
            let raw = self
                .factory
                .CreateTextLayout(&units, format, limit.min(1e6), 1e6)?;
            raw.SetWordWrapping(if width.is_some() {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            })?;
            raw.GetMetrics(&mut metrics)?;
            raw
        };
        Ok(TextLayout {
            raw,
            id: cache.created,
            text: text.into(),
            style,
            width,
            secret: false,
            size: size(
                // Rounding up keeps a label that exactly fits from fading.
                // The space at the end of a wrapped line may hang over, which is not too wide.
                ((metrics.widthIncludingTrailingWhitespace * 64.0).ceil() / 64.0).min(limit),
                metrics.lineCount.max(1) as f32 * style.line,
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: TextStyle = TextStyle::new(Family::Text, 13.0, 400, 18.0);

    #[test]
    fn layouts_are_shared_until_they_fall_out_of_use() {
        let system = TextSystem::new().unwrap();
        let a = system.layout("Ferrum", BODY, None);
        assert!(Rc::ptr_eq(&a, &system.layout("Ferrum", BODY, None)));
        assert_ne!(a, system.layout("Ferrum", BODY.weight(600), None));
        for frame in 0..3 {
            system.begin_frame();
            for i in 0..600 {
                system.layout(&format!("{frame} {i}"), BODY, None);
            }
        }
        system.begin_frame();
        assert!(system.cache.borrow().layouts.len() <= 1201);
    }

    #[test]
    fn a_secret_is_not_kept_or_printed() {
        let system = TextSystem::new().unwrap();
        let shown = system.secret(&"synthetic".repeat(20), BODY, 120.0);
        assert!(shown.size.w <= 120.0 && shown.size.h > 18.0);
        assert!(system.cache.borrow().layouts.is_empty());
        assert!(!format!("{shown:?}").contains("synth"));
        assert_eq!(Rc::strong_count(&shown), 1);
    }

    #[test]
    fn wrapping_uses_whole_lines() {
        let system = TextSystem::new().unwrap();
        let text = "Iron oxide forms where water meets the surface.";
        let line = system.measure(text, BODY);
        assert_eq!(line.h, 18.0);
        let block = system.layout(text, BODY, Some(100.0));
        assert!(block.size.w <= 100.0);
        for width in 60..200 {
            let width = width as f32;
            assert!(system.layout(text, BODY, Some(width)).size.w <= width);
        }
        assert!(block.size.h >= 54.0 && block.size.h % 18.0 == 0.0);
        assert_eq!(system.measure("", BODY).h, 18.0);
    }

    #[test]
    fn caret_positions_round_trip_through_every_grapheme() {
        use unicode_segmentation::UnicodeSegmentation;
        let system = TextSystem::new().unwrap();
        let text = "aé漢👨‍👩‍👧z";
        let layout = system.layout(text, BODY, None);
        for (i, _) in text.grapheme_indices(true) {
            assert_eq!(layout.byte_at(layout.x_at(i) + 0.1), i);
        }
        assert_eq!(layout.byte_at(10_000.0), text.len());
        assert_eq!(layout.byte_at(-5.0), 0);
        let spans = layout.spans(0..text.len());
        let covered: f32 = spans.iter().map(|s| s.1).sum();
        assert!((covered - layout.size.w).abs() < 0.5);
    }
}
