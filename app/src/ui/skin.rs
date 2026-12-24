//! The themes: each one's colours, type and measures. The shapes they give to surfaces and
//! controls are in `parts` and `charts`, and the two old window frames are in `aqua` and
//! `platinum`.

use rune::tok::Family;
use rune::{Color, TextStyle};

use super::plastic::{DIM, Plastic};
use crate::config::{Config, Theme};

/// San Francisco, by the name inside its font file. It falls back to Rune's own sans.
const SYSTEM: Family = Family::Named(".SF NS, System Font");
const GENEVA: Family = Family::Named("Geneva");
const LUCIDA_GRANDE: Family = Family::Named("Lucida Grande");
/// The font of Mac OS 8's own titles and buttons.
const CHICAGO: Family = Family::Named("ChicagoFLF");

#[derive(Clone, Copy)]
pub struct Skin {
    pub theme: Theme,
    /// Whether the text is light.
    pub dark: bool,
    /// What the window is made of, when that isn't a plain colour.
    pub plastic: Option<Plastic>,
    /// Whether the window is the one in use. The themes go quiet when it isn't.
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
    /// `config` has the options of the theme, whether or not it is the chosen one. `accent` is the
    /// colour chosen in System Settings, which the macOS theme follows.
    pub fn new(theme: Theme, config: &Config, dark: bool, accent: Color) -> Self {
        match theme {
            Theme::Native if dark => Self::native_dark(accent),
            Theme::Native => Self::native_light(accent),
            Theme::Bondi => Self::bondi(Plastic::new(config.flavor, dark, config.translucency)),
            Theme::Aqua => Self::aqua(),
            Theme::Classic => Self::classic(),
        }
    }

    /// The popover's version. In the macOS theme it lies on a system material, not on a window.
    pub fn floating(self) -> Self {
        if self.framed() { self } else { Self { window: Color::TRANSPARENT, active: true, ..self } }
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
            dim: Color::WHITE.alpha(DIM),
            // On the light plastic it is darker, as lighter would take contrast from the text on it.
            track: if plastic.lit { Color::WHITE.alpha(0.12) } else { Color::BLACK.alpha(0.16) },
            hover: if plastic.lit { Color::WHITE.alpha(0.08) } else { Color::BLACK.alpha(0.1) },
            raised: Color::WHITE,
            series: [Color::WHITE, hex(0xffc78f), hex(0xa8f0c0)],
            accent: Color::WHITE,
            on_accent: plastic.solid(),
            good: hex(0xb0ffc6),
            warn: hex(0xffd479),
            bad: hex(0xffc7b5),
        }
    }

    /// Mac OS X 10.4: brushed metal and blue gel.
    fn aqua() -> Self {
        Self {
            theme: Theme::Aqua,
            dark: false,
            plastic: None,
            active: true,
            window: hex(0xeeeeee),
            card: hex(0xe6e6e6),
            hairline: hex(0xb2b2b2),
            text: Color::BLACK,
            dim: hex(0x4c4c4c),
            track: hex(0xd4e2f6),
            hover: Color::BLACK.alpha(0.04),
            raised: Color::WHITE,
            series: [hex(0x4a92e8), hex(0xf08a24), hex(0x58ad32)],
            accent: hex(0x3875d7),
            on_accent: Color::WHITE,
            good: hex(0x006e14),
            warn: hex(0x8a5a00),
            bad: hex(0xb81400),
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
    pub fn aqua_look(&self) -> bool { self.theme == Theme::Aqua }
    pub fn framed(&self) -> bool { self.theme.framed() }

    /// What a graph draws its series in, for the legends beside one.
    pub fn plotted(&self) -> [Color; 3] { if self.aqua_look() { super::aqua::INKS.map(hex) } else { self.series } }

    pub fn font(&self, size: f32, weight: f32) -> TextStyle {
        match self.theme {
            // Geneva has one weight, and a made-up bold would smear it.
            Theme::Classic => TextStyle::new(size, 400.0).family(GENEVA),
            Theme::Aqua => TextStyle::new(size, if weight < 600.0 { 400.0 } else { 700.0 }).family(LUCIDA_GRANDE),
            Theme::Native | Theme::Bondi => TextStyle::new(size, weight).family(SYSTEM).features("'tnum' 1"),
        }
    }

    /// Titles, buttons and large readings.
    pub fn display(&self, size: f32, weight: f32) -> TextStyle {
        match self.theme {
            Theme::Classic => TextStyle::new(size, 400.0).family(CHICAGO),
            // Tiger set its headings and buttons in the plain weight.
            Theme::Aqua => self.font(size, 400.0),
            Theme::Native | Theme::Bondi => self.font(size, weight).tracking(if size > 20.0 { -0.3 } else { 0.0 }),
        }
    }

    pub fn body(&self) -> TextStyle { self.font(if self.framed() { 11.0 } else { 12.0 }, 400.0) }
    pub fn strong(&self) -> TextStyle {
        if self.classic_look() { self.display(12.0, 400.0) } else { self.font(if self.aqua_look() { 11.0 } else { 12.0 }, 600.0) }
    }
    pub fn small(&self) -> TextStyle { self.font(if self.framed() { 10.0 } else { 11.0 }, 400.0) }

    /// The corner of a surface. Classic is square.
    pub fn corner(&self) -> f32 {
        match self.theme {
            Theme::Native | Theme::Bondi => 12.0,
            Theme::Aqua => 5.0,
            Theme::Classic => 0.0,
        }
    }

    /// The space between sections.
    pub fn gap(&self) -> f32 { 12.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Flavor;
    use crate::ui::plastic::{WHITE_PAGE, luminance};

    /// One colour over another in encoded sRGB, which is how the screen blends them.
    fn over(top: Color, under: [f32; 3]) -> [f32; 3] {
        let [r, g, b, a] = top.premul_srgb(1.0);
        [r + under[0] * (1.0 - a), g + under[1] * (1.0 - a), b + under[2] * (1.0 - a)]
    }

    fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_keeps_its_contrast_on_every_surface() {
        for (theme, dark) in [(Theme::Native, false), (Theme::Native, true), (Theme::Aqua, false), (Theme::Classic, false)] {
            let skin = Skin::new(theme, &Config::default(), dark, hex(0x257de0));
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
        for flavor in Flavor::ALL {
            for (dark, translucency) in [(false, 0), (false, 45), (false, 100), (true, 0), (true, 45), (true, 100)] {
                let skin = Skin::new(Theme::Bondi, &Config { flavor, translucency, ..Config::default() }, dark, Color::WHITE);
                let plastic = skin.plastic.expect("Bondi is made of plastic");
                for behind in [0.0, WHITE_PAGE] {
                    let tints = plastic.tint().map(|tint| over(tint, [behind; 3]));
                    for surface in tints.into_iter().chain([over(plastic.light(), [0.0; 3])]) {
                        for (name, ink, least) in [("text", skin.text, 4.5), ("dim", skin.dim, 4.4), ("good", skin.good, 4.0), ("bad", skin.bad, 3.0)] {
                            let ratio = contrast(over(ink, surface), surface);
                            assert!(ratio >= least, "{flavor:?} dark={dark} at {translucency}% over {behind}, {name}: {ratio:.2}");
                        }
                    }
                }
            }
        }
    }
}
