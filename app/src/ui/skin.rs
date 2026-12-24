//! The four themes: each one's colours, type and measures. The shapes they give to surfaces and
//! controls are in `parts` and `charts`.

use rune::tok::Family;
use rune::{Color, TextStyle};

use crate::config::Theme;

/// San Francisco, by the name inside its font file. It falls back to Rune's own sans.
const SYSTEM: Family = Family::Named(".SF NS, System Font");

#[derive(Clone, Copy)]
pub struct Skin {
    pub theme: Theme,
    pub dark: bool,
    /// Behind everything.
    pub window: Color,
    /// A section's surface.
    pub card: Color,
    /// Behind a graph.
    pub well: Color,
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

fn hex(rgb: u32) -> Color { Color::srgb(rgb) }

impl Skin {
    /// `accent` is the colour chosen in System Settings, which the two macOS themes follow.
    pub fn new(theme: Theme, dark: bool, accent: Color) -> Self {
        match theme {
            Theme::Native if dark => Self::native_dark(accent),
            Theme::Native => Self::native_light(accent),
            Theme::Glass if dark => Self::glass_dark(accent),
            Theme::Glass => Self::glass_light(accent),
            Theme::Classic => Self::classic(),
            Theme::Mono => Self::mono(),
        }
    }

    /// The popover's version. In the macOS themes it lies on a system material, not on a window.
    pub fn floating(self) -> Self {
        let clear = Color::TRANSPARENT;
        match (self.theme, self.dark) {
            (Theme::Native, true) => Self { window: clear, card: Color::WHITE.alpha(0.06), ..self },
            (Theme::Native, false) => Self { window: clear, card: Color::WHITE.alpha(0.5), ..self },
            // Plates opaque enough to keep 4.5:1 over a pure white or pure black desktop.
            (Theme::Glass, true) => Self { window: clear, card: hex(0x1c1c1e).alpha(0.84), ..self },
            (Theme::Glass, false) => Self { window: clear, card: Color::WHITE.alpha(0.8), ..self },
            _ => self,
        }
    }

    fn native_light(accent: Color) -> Self {
        Self {
            theme: Theme::Native,
            dark: false,
            window: hex(0xf0f0f0),
            card: Color::WHITE,
            well: Color::TRANSPARENT,
            hairline: Color::BLACK.alpha(0.09),
            text: Color::BLACK.alpha(0.88),
            dim: Color::BLACK.alpha(0.6),
            track: Color::BLACK.alpha(0.07),
            hover: Color::BLACK.alpha(0.05),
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
            window: hex(0x1e1e1e),
            card: Color::WHITE.alpha(0.055),
            well: Color::TRANSPARENT,
            hairline: Color::WHITE.alpha(0.1),
            text: Color::WHITE.alpha(0.92),
            dim: Color::WHITE.alpha(0.6),
            track: Color::WHITE.alpha(0.1),
            hover: Color::WHITE.alpha(0.07),
            raised: Color::WHITE.alpha(0.22),
            series: [hex(0x338ced), hex(0xe76624), hex(0x00a888)],
            accent,
            on_accent: Color::WHITE,
            good: hex(0x0aac23),
            warn: hex(0xd28e05),
            bad: hex(0xeb6263),
        }
    }

    /// Text is opaque here, so its contrast on a see-through plate can be worked out.
    fn glass_light(accent: Color) -> Self {
        Self {
            theme: Theme::Glass,
            window: hex(0xf5f5f7),
            text: hex(0x1d1d1f),
            dim: hex(0x55555a),
            hairline: Color::BLACK.alpha(0.08),
            track: Color::BLACK.alpha(0.08),
            ..Self::native_light(accent)
        }
    }

    fn glass_dark(accent: Color) -> Self {
        Self {
            theme: Theme::Glass,
            window: hex(0x1c1c1e),
            card: hex(0x2c2c2e),
            text: hex(0xf5f5f7),
            dim: hex(0xc4c4ca),
            track: Color::WHITE.alpha(0.12),
            ..Self::native_dark(accent)
        }
    }

    /// Platinum, the look of Mac OS 8 and 9: grey, bevelled, with lavender for what is selected.
    fn classic() -> Self {
        Self {
            theme: Theme::Classic,
            dark: false,
            window: hex(0xdddddd),
            card: Color::TRANSPARENT,
            well: Color::WHITE,
            hairline: hex(0x888888),
            text: Color::BLACK,
            dim: hex(0x4d4d4d),
            track: hex(0xbbbbbb),
            hover: Color::TRANSPARENT,
            raised: hex(0xaaaaaa),
            series: [hex(0x5546c8), hex(0xb4530a), hex(0x1f7f7f)],
            accent: hex(0x333399),
            on_accent: Color::WHITE,
            good: hex(0x006400),
            warn: hex(0x8a5a00),
            bad: hex(0xb00000),
        }
    }

    /// Near-black with one accent. The other series are greys, told apart by lightness and label.
    fn mono() -> Self {
        let (text, accent) = (hex(0xd6d9d4), hex(0x8fd694));
        Self {
            theme: Theme::Mono,
            dark: true,
            window: hex(0x0b0c0b),
            card: Color::TRANSPARENT,
            well: Color::TRANSPARENT,
            hairline: hex(0x232623),
            text,
            dim: hex(0x868c86),
            track: hex(0x262a26),
            hover: hex(0x171a17),
            raised: Color::TRANSPARENT,
            series: [accent, text, hex(0x6b726b)],
            accent,
            on_accent: hex(0x0b0c0b),
            good: accent,
            warn: text,
            bad: text,
        }
    }

    pub fn is(&self, theme: Theme) -> bool { self.theme == theme }

    pub fn font(&self, size: f32, weight: f32) -> TextStyle {
        match self.theme {
            Theme::Mono => {
                TextStyle::new(size - 0.5, if weight > 500.0 { 600.0 } else { 400.0 }).family(Family::Named("OpenMono"))
            }
            Theme::Classic => TextStyle::new(size, weight).family(Family::Named("Geneva")),
            Theme::Native | Theme::Glass => TextStyle::new(size, weight).family(SYSTEM).features("'tnum' 1"),
        }
    }

    pub fn body(&self) -> TextStyle { self.font(12.0, 400.0) }
    pub fn strong(&self) -> TextStyle { self.font(12.0, 600.0) }
    pub fn small(&self) -> TextStyle { self.font(11.0, 400.0) }

    /// The one reading a section is about.
    pub fn figure(&self) -> TextStyle {
        match self.theme {
            Theme::Native => self.font(26.0, 600.0),
            Theme::Glass => self.font(30.0, 700.0),
            Theme::Classic => self.font(22.0, 400.0),
            Theme::Mono => self.font(22.0, 400.0),
        }
    }

    /// The terminal theme writes its own words in lower case. Process names stay as they are.
    pub fn say(&self, words: &str) -> String {
        if self.is(Theme::Mono) { words.to_lowercase() } else { words.to_owned() }
    }

    /// The corner of a surface. Classic and Terminal are square.
    pub fn corner(&self) -> f32 {
        match self.theme {
            Theme::Native => 10.0,
            Theme::Glass => 20.0,
            Theme::Classic | Theme::Mono => 0.0,
        }
    }

    /// The space between sections, and from them to the edge.
    pub fn gap(&self) -> f32 {
        match self.theme {
            Theme::Native | Theme::Classic => 10.0,
            Theme::Glass => 12.0,
            Theme::Mono => 16.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// What can lie behind a skin's surfaces. The glass popover has the desktop behind it, which
    /// may be anything; the other popover materials are close to the window's own colour.
    fn backdrops(skin: &Skin, floating: bool) -> Vec<[f32; 3]> {
        match (floating, skin.theme, skin.dark) {
            (true, Theme::Glass, _) => vec![[0.0; 3], [1.0; 3]],
            (true, Theme::Native, true) => vec![[0.16; 3]],
            (true, Theme::Native, false) => vec![[0.96; 3]],
            _ => vec![over(skin.window, [0.5; 3])],
        }
    }

    #[test]
    fn text_keeps_its_contrast_on_every_surface() {
        let accent = hex(0x257de0);
        for theme in Theme::ALL {
            for dark in [false, true] {
                for floating in [false, true] {
                    let skin = Skin::new(theme, dark, accent);
                    let skin = if floating { skin.floating() } else { skin };
                    for backdrop in backdrops(&skin, floating) {
                        let window = over(skin.window, backdrop);
                        let card = over(skin.card, window);
                        // Glass puts nothing but plates on the material, so only they count there.
                        let surfaces = if floating && theme == Theme::Glass { vec![card] } else { vec![window, card] };
                        for surface in surfaces {
                            for (name, ink) in [("text", skin.text), ("dim", skin.dim)] {
                                let ratio = contrast(over(ink, surface), surface);
                                assert!(ratio >= 4.5, "{theme:?} dark={dark} floating={floating} {name}: {ratio:.2}");
                            }
                        }
                    }
                }
            }
        }
    }
}
