//! sRGB colours with straight alpha. Mixing happens in OKLab so hover and accent
//! shades keep an even perceived lightness, and contrast can be enforced.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

fn to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

impl Color {
    pub const CLEAR: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    /// `0xRRGGBB`, opaque.
    pub const fn hex(rgb: u32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xff) as f32 / 255.0,
            g: ((rgb >> 8) & 0xff) as f32 / 255.0,
            b: (rgb & 0xff) as f32 / 255.0,
            a: 1.0,
        }
    }

    pub fn to_hex(self) -> u32 {
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        channel(self.r) << 16 | channel(self.g) << 8 | channel(self.b)
    }

    pub const fn alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    /// Multiplies the existing alpha, for fading something that is already translucent.
    pub fn fade(self, by: f32) -> Self {
        self.alpha(self.a * by)
    }

    fn lab(self) -> [f32; 3] {
        let (r, g, b) = (to_linear(self.r), to_linear(self.g), to_linear(self.b));
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    }

    fn from_lab([l, a, b]: [f32; 3], alpha: f32) -> Self {
        let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        let channel = |v: f32| from_linear(v.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        Self {
            r: channel(4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_),
            g: channel(-1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_4 * s_),
            b: channel(-0.004_196_086 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_),
            a: alpha,
        }
    }

    /// A colour by perceived lightness, colourfulness and hue in degrees.
    pub fn oklch(l: f32, chroma: f32, hue: f32) -> Self {
        let (sin, cos) = hue.to_radians().sin_cos();
        Self::from_lab([l, chroma * cos, chroma * sin], 1.0)
    }

    /// Hue in degrees, from 0 to 360.
    pub fn hue(self) -> f32 {
        let [_, a, b] = self.lab();
        b.atan2(a).to_degrees().rem_euclid(360.0)
    }

    /// Perceived lightness, 0 (black) to 1 (white).
    pub fn lightness(self) -> f32 {
        self.lab()[0]
    }

    pub fn with_lightness(self, l: f32) -> Self {
        let [_, a, b] = self.lab();
        Self::from_lab([l.clamp(0.0, 1.0), a, b], self.a)
    }

    /// A transparent end point contributes only its alpha, so fills fade in
    /// without passing through black.
    pub fn mix(self, to: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        if t == 0.0 || self == to {
            return self;
        }
        if t == 1.0 {
            return to;
        }
        let a = self.a + (to.a - self.a) * t;
        if self.a == 0.0 {
            return to.alpha(a);
        }
        if to.a == 0.0 {
            return self.alpha(a);
        }
        let (from, into) = (self.lab(), to.lab());
        Self::from_lab(
            std::array::from_fn(|i| from[i] + (into[i] - from[i]) * t),
            a,
        )
    }

    /// The opaque result of painting this colour on `below`.
    pub fn over(self, below: Self) -> Self {
        let channel = |top: f32, bottom: f32| top * self.a + bottom * (1.0 - self.a);
        Self {
            r: channel(self.r, below.r),
            g: channel(self.g, below.g),
            b: channel(self.b, below.b),
            a: 1.0,
        }
    }

    fn luminance(self) -> f32 {
        0.2126 * to_linear(self.r) + 0.7152 * to_linear(self.g) + 0.0722 * to_linear(self.b)
    }

    /// WCAG 2 contrast ratio, 1 to 21. Translucent colours are composited first.
    pub fn contrast(self, background: Self) -> f32 {
        let (a, b) = (self.over(background).luminance(), background.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Shifts lightness away from `background` until the ratio is reached. Keeps the
    /// hue, so any accent the user picks stays recognisable and still readable.
    pub fn readable_on(self, background: Self, ratio: f32) -> Self {
        let step = if background.lightness() < 0.6 {
            0.01
        } else {
            -0.01
        };
        let mut color = self;
        let mut l = self.lightness();
        while color.contrast(background) < ratio && (0.0..=1.0).contains(&l) {
            l += step;
            color = self.with_lightness(l);
        }
        color
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hues_can_be_chosen_and_read_back() {
        for hue in [0.0, 75.0, 180.0, 359.0] {
            let c = Color::oklch(0.72, 0.09, hue);
            assert!((c.hue() - hue).abs() < 0.5, "{hue} {}", c.hue());
        }
    }

    #[test]
    fn round_trips_through_oklab() {
        for hex in [0x000000, 0xffffff, 0x4f6d9a, 0xd8b36a, 0x17181a, 0xff0000] {
            let c = Color::hex(hex);
            assert_eq!(c.with_lightness(c.lightness()).to_hex(), hex, "{hex:06x}");
        }
    }

    #[test]
    fn known_contrast_ratios() {
        let (black, white) = (Color::hex(0), Color::hex(0xffffff));
        assert!((black.contrast(white) - 21.0).abs() < 0.01);
        assert!((Color::hex(0x767676).contrast(white) - 4.54).abs() < 0.01);
    }

    #[test]
    fn contrast_is_reached_for_every_hue_on_both_themes() {
        for hue in 0..36u32 {
            let rgb = (hue * 7 * 65536) ^ (hue * 23 * 256) ^ (hue * 41);
            for background in [Color::hex(0x1d1e21), Color::hex(0xf6f6f4)] {
                let c = Color::hex(rgb & 0xffffff).readable_on(background, 4.5);
                assert!(c.contrast(background) >= 4.5, "{rgb:06x}");
            }
        }
    }

    #[test]
    fn fading_in_never_darkens() {
        let hover = Color::hex(0xffffff).alpha(0.08);
        let half = Color::CLEAR.mix(hover, 0.5);
        assert_eq!((half.r, half.a), (1.0, 0.04));
    }
}
