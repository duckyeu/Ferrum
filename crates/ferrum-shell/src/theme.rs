//! Design tokens. Graphite surfaces, one hairline weight and one accent. DESIGN.md
//! explains the choices.
use ferrum_contract::{Accent, Settings, Theme};
use ferrum_ui::color::Color;
use ferrum_ui::scene::Shadow;
use ferrum_ui::text::{Family, TextStyle};
use ferrum_ui::win::system::{self, Contrast};

pub const BODY: TextStyle = TextStyle::new(Family::Text, 13.0, 400, 18.0);
pub const STRONG: TextStyle = TextStyle::new(Family::Text, 13.0, 600, 18.0);
pub const SMALL: TextStyle = TextStyle::new(Family::Text, 12.0, 400, 16.0);
pub const TINY: TextStyle = TextStyle::new(Family::Text, 11.0, 400, 14.0);
pub const LARGE: TextStyle = TextStyle::new(Family::Text, 15.0, 400, 22.0);
pub const HEADING: TextStyle = TextStyle::new(Family::Text, 15.0, 600, 22.0);
pub const TITLE: TextStyle = TextStyle::new(Family::Title, 26.0, 400, 34.0);
pub const FIGURE: TextStyle = TextStyle::new(Family::Title, 24.0, 400, 30.0);
pub const GLYPH: TextStyle = TextStyle::new(Family::Symbol, 10.0, 400, 14.0);

/// What Windows says about colours and motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct System {
    pub dark: bool,
    pub contrast: Option<Contrast>,
    pub animations: bool,
}

impl System {
    pub fn read() -> Self {
        Self {
            dark: system::dark_mode(),
            contrast: system::contrast(),
            animations: system::animations(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Tab strip and window frame.
    pub window: Color,
    /// Toolbar, active tab and sidebar.
    pub chrome: Color,
    /// Background of local pages.
    pub page: Color,
    /// Menus, lists and bars above a page.
    pub raised: Color,
    pub field: Color,
    pub line: Color,
    pub outline: Color,
    pub text: Color,
    pub soft: Color,
    pub faint: Color,
    pub hover: Color,
    pub press: Color,
    pub chosen: Color,
    pub accent: Color,
    /// Text on a surface filled with the accent.
    pub on_accent: Color,
    pub select: Color,
    pub danger: Color,
    pub warn: Color,
    pub shadow: Color,
}

pub fn accent_seed(accent: Accent) -> Color {
    Color::hex(match accent {
        Accent::Blue => 0x7f_a3_d8,
        Accent::Straw => 0xd8_b3_6a,
        Accent::Bronze => 0xb8_86_66,
        Accent::Plum => 0xa9_86_bd,
        Accent::Graphite => 0x9a_9c_a0,
        Accent::Custom(rgb) => rgb,
    })
}

impl Palette {
    pub fn new(settings: &Settings, private: bool, system: &System) -> Self {
        if let Some(contrast) = system.contrast {
            return Self::contrast(contrast);
        }
        let dark = private
            || match settings.theme {
                Theme::System => system.dark,
                Theme::Dark => true,
                Theme::Light => false,
            };
        let mut p = if dark { Self::dark() } else { Self::light() };
        if private {
            // A different metal, so a private window is never mistaken for a normal one.
            p.window = Color::hex(0x1b1822);
            p.chrome = Color::hex(0x24202c);
            p.page = Color::hex(0x1e1b26);
            p.raised = Color::hex(0x2c2836);
            p.field = Color::hex(0x18151f);
            p.faint = Color::hex(0x9795a0);
        }
        let seed = accent_seed(settings.accent);
        p.accent = seed.readable_on(p.chrome, 4.5).readable_on(p.page, 4.5);
        let (black, white) = (Color::hex(0x101114), Color::hex(0xffffff));
        p.on_accent = if black.contrast(p.accent) > white.contrast(p.accent) {
            black
        } else {
            white
        };
        p.select = p.accent.alpha(if dark { 0.34 } else { 0.24 });
        p
    }

    fn dark() -> Self {
        let white = Color::hex(0xffffff);
        Self {
            dark: true,
            window: Color::hex(0x141517),
            chrome: Color::hex(0x1e1f22),
            page: Color::hex(0x191a1c),
            raised: Color::hex(0x26272b),
            field: Color::hex(0x151618),
            line: white.alpha(0.08),
            outline: white.alpha(0.16),
            text: Color::hex(0xecebe8),
            soft: Color::hex(0xaeafb1),
            faint: Color::hex(0x8d8f92),
            hover: white.alpha(0.06),
            press: white.alpha(0.1),
            chosen: white.alpha(0.09),
            accent: white,
            on_accent: white,
            select: white,
            danger: Color::hex(0xe8867c),
            warn: Color::hex(0xdcb468),
            shadow: Color::hex(0).alpha(0.5),
        }
    }

    fn light() -> Self {
        let black = Color::hex(0);
        Self {
            dark: false,
            window: Color::hex(0xe3e3e0),
            chrome: Color::hex(0xf6f6f4),
            page: Color::hex(0xfbfbfa),
            raised: Color::hex(0xffffff),
            field: Color::hex(0xffffff),
            line: black.alpha(0.1),
            outline: black.alpha(0.2),
            text: Color::hex(0x1b1c1e),
            soft: Color::hex(0x505256),
            faint: Color::hex(0x5f6165),
            hover: black.alpha(0.05),
            press: black.alpha(0.09),
            chosen: black.alpha(0.07),
            accent: black,
            on_accent: black,
            select: black,
            danger: Color::hex(0xa83a30),
            warn: Color::hex(0x7d5a12),
            shadow: Color::hex(0x202124).alpha(0.22),
        }
    }

    /// Only the colours of the contrast theme, without translucent mixtures.
    fn contrast(c: Contrast) -> Self {
        Self {
            dark: c.window.lightness() < 0.5,
            window: c.window,
            chrome: c.window,
            page: c.window,
            raised: c.window,
            field: c.window,
            line: c.text,
            outline: c.text,
            text: c.text,
            soft: c.text,
            faint: c.text,
            hover: c.highlight.alpha(0.35),
            press: c.highlight.alpha(0.55),
            chosen: c.highlight.alpha(0.5),
            accent: c.highlight,
            on_accent: c.highlight_text,
            select: c.highlight.alpha(0.6),
            danger: c.text,
            warn: c.text,
            shadow: Color::CLEAR,
        }
    }

    pub fn popup_shadow(&self) -> Shadow {
        Shadow {
            blur: 18.0,
            drop: 6.0,
            color: self.shadow,
        }
    }
}

/// Sizes that follow the density setting, in device-independent pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub tab: f32,
    /// Free space above the tabs of a window that is not maximized.
    pub above: f32,
    pub toolbar: f32,
    pub control: f32,
    pub row: f32,
    pub menu: f32,
}

impl Metrics {
    pub const fn new(compact: bool) -> Self {
        if compact {
            Self {
                tab: 28.0,
                above: 6.0,
                toolbar: 36.0,
                control: 28.0,
                row: 28.0,
                menu: 26.0,
            }
        } else {
            Self {
                tab: 32.0,
                above: 8.0,
                toolbar: 40.0,
                control: 30.0,
                row: 34.0,
                menu: 30.0,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_readable_with_every_accent_in_every_theme() {
        let system = System {
            dark: true,
            contrast: None,
            animations: true,
        };
        let accents = [
            Accent::Blue,
            Accent::Straw,
            Accent::Bronze,
            Accent::Plum,
            Accent::Graphite,
            Accent::Custom(0x00_00_00),
            Accent::Custom(0xff_ff_ff),
            Accent::Custom(0xff_ff_00),
        ];
        for theme in [Theme::Light, Theme::Dark] {
            for private in [false, true] {
                for accent in accents {
                    let settings = Settings {
                        theme,
                        accent,
                        ..Settings::default()
                    };
                    let p = Palette::new(&settings, private, &system);
                    for surface in [p.window, p.chrome, p.page, p.raised, p.field] {
                        for text in [p.text, p.soft, p.faint] {
                            let ratio = text.contrast(surface);
                            assert!(ratio >= 4.5, "{theme:?} {private} {ratio}");
                        }
                    }
                    for surface in [p.chrome, p.page] {
                        assert!(p.accent.contrast(surface) >= 4.4, "{theme:?} {accent:?}");
                    }
                    assert!(p.on_accent.contrast(p.accent) >= 4.5, "{accent:?}");
                }
            }
        }
    }
}
