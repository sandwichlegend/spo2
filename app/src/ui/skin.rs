//! The two themes: each one's colours, type and measures. The shapes they give to surfaces and
//! controls are in `parts` and `charts`, and Classic's window frame is in `platinum`.

use rune::tok::Family;
use rune::{Color, TextStyle};

use super::plastic::Plastic;
use crate::config::Theme;

/// San Francisco, by the name inside its font file. It falls back to Rune's own sans.
const SYSTEM: Family = Family::Named(".SF NS, System Font");
const GENEVA: Family = Family::Named("Geneva");
/// The font of Mac OS 8's own titles and buttons.
const CHICAGO: Family = Family::Named("ChicagoFLF");

#[derive(Clone, Copy)]
pub struct Skin {
    pub theme: Theme,
    /// Whether the text is light.
    pub dark: bool,
    /// What the window is made of, when that isn't a plain colour.
    pub plastic: Option<Plastic>,
    /// Whether the window is the one in use. Both themes go quiet when it isn't.
    pub active: bool,
    /// Behind everything.
    pub window: Color,
    /// A section's surface.
    pub card: Color,
    pub hairline: Color,
    pub text: Color,
    pub dim: Color,
    /// The empty part of a bar, and the fill of a quiet button.
    pub track: Color,
    pub hover: Color,
    /// The chosen one of a group of buttons.
    pub raised: Color,
    /// Data. A second and third series follow the first in fixed order.
    pub series: [Color; 3],
    pub accent: Color,
    pub on_accent: Color,
    pub good: Color,
    pub warn: Color,
    pub bad: Color,
}

pub fn hex(rgb: u32) -> Color { Color::srgb(rgb) }

impl Skin {
    /// `accent` is the colour chosen in System Settings, which the macOS theme follows.
    pub fn new(theme: Theme, dark: bool, accent: Color) -> Self {
        match theme {
            Theme::Native if dark => Self::native_dark(accent),
            Theme::Native => Self::native_light(accent),
            Theme::Bondi => Self::bondi(if dark { Plastic::Lit } else { Plastic::Solid }),
            Theme::Classic => Self::classic(),
        }
    }

    /// The popover's version. In the macOS theme it lies on a system material, not on a window.
    pub fn floating(self) -> Self {
        if self.classic_look() { self } else { Self { window: Color::TRANSPARENT, active: true, ..self } }
    }

    fn native_light(accent: Color) -> Self {
        Self {
            theme: Theme::Native,
            dark: false,
            plastic: None,
            active: true,
            window: hex(0xf5f5f7),
            card: Color::WHITE,
            hairline: Color::BLACK.alpha(0.1),
            text: Color::BLACK.alpha(0.88),
            dim: Color::BLACK.alpha(0.6),
            track: Color::BLACK.alpha(0.07),
            hover: Color::BLACK.alpha(0.04),
            raised: Color::WHITE,
            series: [hex(0x257de0), hex(0xf47230), hex(0x00b894)],
            accent,
            on_accent: Color::WHITE,
            good: hex(0x008a17),
            warn: hex(0xb86e00),
            bad: hex(0xd92d2e),
        }
    }

    fn native_dark(accent: Color) -> Self {
        Self {
            theme: Theme::Native,
            dark: true,
            plastic: None,
            active: true,
            window: hex(0x1e1e1e),
            card: Color::WHITE.alpha(0.055),
            hairline: Color::WHITE.alpha(0.1),
            text: Color::WHITE.alpha(0.92),
            dim: Color::WHITE.alpha(0.6),
            track: Color::WHITE.alpha(0.1),
            hover: Color::WHITE.alpha(0.06),
            raised: Color::WHITE.alpha(0.22),
            series: [hex(0x338ced), hex(0xe76624), hex(0x00a888)],
            accent,
            on_accent: Color::WHITE,
            good: hex(0x0aac23),
            warn: hex(0xd28e05),
            bad: hex(0xeb6263),
        }
    }

    fn bondi(plastic: Plastic) -> Self {
        Self {
            theme: Theme::Bondi,
            dark: true,
            plastic: Some(plastic),
            active: true,
            window: Color::TRANSPARENT,
            card: Color::TRANSPARENT,
            hairline: Color::WHITE.alpha(0.2),
            text: Color::WHITE,
            dim: Color::WHITE.alpha(0.88),
            track: Color::WHITE.alpha(0.16),
            hover: Color::WHITE.alpha(0.1),
            raised: Color::WHITE.alpha(0.26),
            series: [Color::WHITE, hex(0xffc78f), hex(0xa8f0c0)],
            accent: Color::WHITE,
            on_accent: plastic.tint()[1],
            good: hex(0x7ff0a2),
            warn: hex(0xffd479),
            bad: hex(0xffb199),
        }
    }

    /// Platinum, the look of Mac OS 8 and 9: grey, bevelled, with lavender for what is selected.
    fn classic() -> Self {
        Self {
            theme: Theme::Classic,
            dark: false,
            plastic: None,
            active: true,
            window: hex(0xdddddd),
            card: Color::TRANSPARENT,
            hairline: hex(0x888888),
            text: Color::BLACK,
            dim: hex(0x444444),
            track: hex(0xbbbbbb),
            hover: Color::TRANSPARENT,
            raised: hex(0xaaaaaa),
            series: [hex(0x6666cc), hex(0xcc6600), hex(0x118888)],
            accent: hex(0x333399),
            on_accent: Color::WHITE,
            good: hex(0x006400),
            warn: hex(0x8a5a00),
            bad: hex(0xb00000),
        }
    }

    pub fn classic_look(&self) -> bool { self.theme == Theme::Classic }

    pub fn font(&self, size: f32, weight: f32) -> TextStyle {
        match self.theme {
            // Geneva has one weight, and a made-up bold would smear it.
            Theme::Classic => TextStyle::new(size, 400.0).family(GENEVA),
            Theme::Native | Theme::Bondi => TextStyle::new(size, weight).family(SYSTEM).features("'tnum' 1"),
        }
    }

    /// Titles, buttons and large readings.
    pub fn display(&self, size: f32, weight: f32) -> TextStyle {
        match self.theme {
            Theme::Classic => TextStyle::new(size, 400.0).family(CHICAGO),
            Theme::Native | Theme::Bondi => self.font(size, weight).tracking(if size > 20.0 { -0.3 } else { 0.0 }),
        }
    }

    pub fn body(&self) -> TextStyle { self.font(if self.classic_look() { 11.0 } else { 12.0 }, 400.0) }
    pub fn strong(&self) -> TextStyle {
        if self.classic_look() { self.display(12.0, 400.0) } else { self.font(12.0, 600.0) }
    }
    pub fn small(&self) -> TextStyle { self.font(if self.classic_look() { 10.0 } else { 11.0 }, 400.0) }

    /// The corner of a surface. Classic is square.
    pub fn corner(&self) -> f32 { if self.classic_look() { 0.0 } else { 12.0 } }

    /// The space between sections.
    pub fn gap(&self) -> f32 { 12.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::plastic;

    /// One colour over another in encoded sRGB, which is how the screen blends them.
    fn over(top: Color, under: [f32; 3]) -> [f32; 3] {
        let [r, g, b, a] = top.premul_srgb(1.0);
        [r + under[0] * (1.0 - a), g + under[1] * (1.0 - a), b + under[2] * (1.0 - a)]
    }

    fn luminance(rgb: [f32; 3]) -> f32 {
        let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2])
    }

    fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_keeps_its_contrast_on_every_surface() {
        for (theme, dark) in [(Theme::Native, false), (Theme::Native, true), (Theme::Classic, false)] {
            let skin = Skin::new(theme, dark, hex(0x257de0));
            for floating in [false, true] {
                let skin = if floating { skin.floating() } else { skin };
                // The popover's material is close to the window's own colour.
                let window = over(skin.window, if dark { [0.16; 3] } else { [0.96; 3] });
                for surface in [window, over(skin.card, window)] {
                    for (name, ink) in [("text", skin.text), ("dim", skin.dim)] {
                        let ratio = contrast(over(ink, surface), surface);
                        assert!(ratio >= 4.5, "{theme:?} dark={dark} floating={floating} {name}: {ratio:.2}");
                    }
                }
            }
        }
    }

    /// Bondi has the desktop behind it, which may be a white page or a black one.
    #[test]
    fn plastic_keeps_text_readable_over_anything() {
        for dark in [false, true] {
            let skin = Skin::new(Theme::Bondi, dark, Color::WHITE);
            for tint in skin.plastic.expect("Bondi is made of plastic").tint() {
                for behind in [0.0, plastic::DIMMING] {
                    let surface = over(tint.alpha(plastic::DENSITY), [behind; 3]);
                    for (name, ink) in [("text", skin.text), ("dim", skin.dim)] {
                        let ratio = contrast(over(ink, surface), surface);
                        assert!(ratio >= 4.5, "dark={dark} behind={behind} {name}: {ratio:.2}");
                    }
                }
            }
        }
    }
}
