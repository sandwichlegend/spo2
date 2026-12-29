//! The themes: each one's colours, type and measures. The shapes they give to surfaces and
//! controls are in `parts` and `charts`, and the two old window frames are in `aqua` and
//! `platinum`.

use rune::tok::Family;
use rune::{Color, TextStyle};

use crate::config::Theme;

/// San Francisco, by the name inside its font file. It falls back to Rune's own sans.
const SYSTEM: Family = Family::Named(".SF NS, System Font");
/// An iPhone has neither of these two, so they fall back to what it has that is closest.
const GENEVA: Family = Family::Named("Geneva, Verdana");
const LUCIDA_GRANDE: Family = Family::Named("Lucida Grande, Helvetica Neue");
/// The font of Mac OS 8's own titles and buttons.
const CHICAGO: Family = Family::Named("ChicagoFLF");

#[derive(Clone, Copy)]
pub struct Skin {
    pub theme: Theme,
    /// Whether the text is light.
    pub dark: bool,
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
    /// How much larger than usual the user wants text. Only the phone sets it.
    pub text_size: f32,
}

pub fn hex(rgb: u32) -> Color { Color::srgb(rgb) }

impl Skin {
    /// `accent` is the colour chosen in System Settings, which the Instrument theme follows.
    pub fn new(theme: Theme, dark: bool, accent: Color) -> Self {
        match theme {
            Theme::Instrument if dark => Self::instrument_dark(accent),
            Theme::Instrument => Self::instrument_light(accent),
            Theme::Aqua => Self::aqua(),
            Theme::Classic => Self::classic(),
        }
    }

    /// The popover's version. In the Instrument theme it lies on a system material, not on a window.
    pub fn floating(self) -> Self {
        if self.framed() { self } else { Self { window: Color::TRANSPARENT, active: true, ..self } }
    }

    fn instrument_light(accent: Color) -> Self {
        Self {
            theme: Theme::Instrument,
            dark: false,
            active: true,
            window: hex(0xf6f6f8),
            card: Color::WHITE,
            hairline: hex(0x161625).alpha(0.11),
            text: hex(0x1d1d21),
            dim: hex(0x62636b),
            track: Color::BLACK.alpha(0.055),
            hover: Color::BLACK.alpha(0.045),
            raised: Color::WHITE,
            series: [hex(0x127aed), hex(0xcb7332), hex(0x079981)],
            accent,
            on_accent: Color::WHITE,
            good: hex(0x138451),
            warn: hex(0xae5108),
            bad: hex(0xd92d2e),
            text_size: 1.0,
        }
    }

    fn instrument_dark(accent: Color) -> Self {
        Self {
            theme: Theme::Instrument,
            dark: true,
            active: true,
            window: hex(0x1e1e20),
            card: hex(0x202023),
            hairline: hex(0xfffeff).alpha(0.133),
            text: hex(0xf2f2f5),
            dim: hex(0xb3b3ba),
            track: Color::WHITE.alpha(0.07),
            hover: Color::WHITE.alpha(0.055),
            raised: hex(0x636368),
            series: [hex(0x51a5ff), hex(0xefaa68), hex(0x46d3b4)],
            accent,
            on_accent: Color::WHITE,
            good: hex(0x51d996),
            warn: hex(0xffb256),
            bad: hex(0xeb6263),
            text_size: 1.0,
        }
    }

    /// Mac OS X 10.4: brushed metal and blue gel.
    fn aqua() -> Self {
        Self {
            theme: Theme::Aqua,
            dark: false,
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
            text_size: 1.0,
        }
    }

    /// Platinum, the look of Mac OS 8 and 9: grey, bevelled, with lavender for what is selected.
    fn classic() -> Self {
        Self {
            theme: Theme::Classic,
            dark: false,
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
            text_size: 1.0,
        }
    }

    pub fn classic_look(&self) -> bool { self.theme == Theme::Classic }
    pub fn aqua_look(&self) -> bool { self.theme == Theme::Aqua }
    pub fn framed(&self) -> bool { self.theme.framed() }

    pub fn font(&self, size: f32, weight: f32) -> TextStyle {
        match self.theme {
            // Geneva has one weight, and a made-up bold would smear it.
            Theme::Classic => TextStyle::new(size, 400.0).family(GENEVA),
            Theme::Aqua => TextStyle::new(size, if weight < 600.0 { 400.0 } else { 700.0 }).family(LUCIDA_GRANDE),
            Theme::Instrument => TextStyle::new(size, weight).family(SYSTEM).features("'tnum' 1"),
        }
    }

    /// Titles, buttons and large readings.
    pub fn display(&self, size: f32, weight: f32) -> TextStyle {
        match self.theme {
            Theme::Classic => TextStyle::new(size, 400.0).family(CHICAGO),
            // Tiger set its headings and buttons in the plain weight.
            Theme::Aqua => self.font(size, 400.0),
            Theme::Instrument => self.font(size, weight).tracking(if size > 20.0 { -0.3 } else { 0.0 }),
        }
    }

    pub fn body(&self) -> TextStyle { self.font(self.sized(if self.framed() { 11.0 } else { 13.0 }), 400.0) }
    pub fn strong(&self) -> TextStyle {
        if self.classic_look() { self.display(self.sized(12.0), 400.0) } else { self.font(self.sized(if self.aqua_look() { 11.0 } else { 13.0 }), 600.0) }
    }
    pub fn small(&self) -> TextStyle { self.font(self.sized(if self.framed() { 10.0 } else { 11.0 }), 400.0) }

    /// `size` as large as the user wants text.
    pub fn sized(&self, size: f32) -> f32 { size * self.text_size }

    /// The same where there is only so much room.
    pub fn sized_in_line(&self, size: f32) -> f32 { size * self.text_size.min(1.25) }

    /// The corner of a surface. Classic is square.
    pub fn corner(&self) -> f32 {
        match self.theme {
            Theme::Instrument => 13.0,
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
    use crate::ui::aqua_lcd;

    /// WCAG's relative luminance of an encoded sRGB colour.
    fn luminance(rgb: [f32; 3]) -> f32 {
        let [r, g, b] = rgb.map(|v| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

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
        for (theme, dark) in [(Theme::Instrument, false), (Theme::Instrument, true), (Theme::Aqua, false), (Theme::Classic, false)] {
            let skin = Skin::new(theme, dark, hex(0x0072ed));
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
        // The Instrument display is dark in both light and dark modes.
        for screen in [hex(0x122329), hex(0x081217)] {
            let surface = over(screen, [0.0; 3]);
            for (name, ink) in [("display text", hex(0xeef9ff)), ("display muted", hex(0xa2b6bf))] {
                let ratio = contrast(over(ink, surface), surface);
                assert!(ratio >= 4.5, "{name} on display: {ratio:.2}");
            }
        }
        // Aqua's display is pale, and its ends are a little darker than its middle.
        for glass in aqua_lcd::GLASS.map(|(_, color)| over(hex(color), [0.0; 3])) {
            for (name, ink) in [("text", aqua_lcd::INK), ("muted", aqua_lcd::MUTED)] {
                let ratio = contrast(over(hex(ink), glass), glass);
                assert!(ratio >= 4.5, "{name} on Aqua's display: {ratio:.2}");
            }
        }
        // Inactive switcher segments sit on a tinted track in both the window and the popover.
        for (dark, base, track_a) in [(false, hex(0xf6f6f8), 0.12), (false, hex(0xf2f2f4), 0.12), (true, hex(0x1e1e20), 0.24), (true, hex(0x28282b), 0.24)] {
            let skin = Skin::new(Theme::Instrument, dark, hex(0x0072ed));
            let track = over(hex(0x767680).alpha(track_a), over(base, [0.0; 3]));
            let ratio = contrast(over(skin.dim, track), track);
            assert!(ratio >= 4.5, "Instrument dark={dark} dim on switcher track: {ratio:.2}");
        }
    }
}
