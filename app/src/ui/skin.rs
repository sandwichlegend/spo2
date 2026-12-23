//! The two themes, as one set of colours, fonts and shapes.

use rune::tok::Family;
use rune::{Color, TextStyle};

/// San Francisco, by the name inside its font file. It falls back to Rune's own sans.
const SYSTEM: Family = Family::Named(".SF NS, System Font");

#[derive(Clone, Copy)]
pub struct Skin {
    pub mono: bool,
    pub dark: bool,
    pub window: Color,
    pub card: Color,
    pub hairline: Color,
    pub text: Color,
    pub dim: Color,
    /// The empty part of a bar, and the fill of a quiet button.
    pub track: Color,
    pub hover: Color,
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
    pub fn new(mono: bool, system_dark: bool) -> Self {
        if mono {
            Self::mono()
        } else if system_dark {
            Self::native_dark()
        } else {
            Self::native_light()
        }
    }

    /// Near-black with one accent. The other series are greys, told apart by lightness and label.
    fn mono() -> Self {
        let (text, accent) = (hex(0xd6d9d4), hex(0x8fd694));
        Self {
            mono: true,
            dark: true,
            window: hex(0x0b0c0b),
            card: Color::TRANSPARENT,
            hairline: hex(0x232623),
            text,
            dim: hex(0x868c86),
            track: hex(0x1c1f1c),
            hover: hex(0x171a17),
            series: [accent, text, hex(0x6b726b)],
            accent,
            on_accent: hex(0x0b0c0b),
            good: accent,
            warn: text,
            bad: text,
        }
    }

    fn native_dark() -> Self {
        Self {
            mono: false,
            dark: true,
            window: hex(0x1e1e1e),
            card: Color::WHITE.alpha(0.055),
            hairline: Color::WHITE.alpha(0.09),
            text: Color::WHITE.alpha(0.92),
            dim: Color::WHITE.alpha(0.58),
            track: Color::WHITE.alpha(0.1),
            hover: Color::WHITE.alpha(0.07),
            series: [hex(0x338ced), hex(0xe76624), hex(0x00a888)],
            accent: hex(0x338ced),
            on_accent: Color::WHITE,
            good: hex(0x0aac23),
            warn: hex(0xd28e05),
            bad: hex(0xeb6263),
        }
    }

    fn native_light() -> Self {
        Self {
            mono: false,
            dark: false,
            window: hex(0xf5f5f5),
            card: Color::WHITE.alpha(0.75),
            hairline: Color::BLACK.alpha(0.08),
            text: Color::BLACK.alpha(0.88),
            dim: Color::BLACK.alpha(0.56),
            track: Color::BLACK.alpha(0.08),
            hover: Color::BLACK.alpha(0.05),
            series: [hex(0x257de0), hex(0xf47230), hex(0x00b894)],
            accent: hex(0x257de0),
            on_accent: Color::WHITE,
            good: hex(0x008a17),
            warn: hex(0xf2a600),
            bad: hex(0xec4647),
        }
    }

    pub fn font(&self, size: f32, weight: f32) -> TextStyle {
        if self.mono {
            TextStyle::new(size - 0.5, if weight > 500.0 { 600.0 } else { 400.0 }).family(Family::Named("OpenMono"))
        } else {
            TextStyle::new(size, weight).family(SYSTEM).features("'tnum' 1")
        }
    }

    pub fn body(&self) -> TextStyle { self.font(12.0, 400.0) }
    pub fn strong(&self) -> TextStyle { self.font(12.0, 600.0) }
    pub fn small(&self) -> TextStyle { self.font(11.0, 400.0) }

    /// The terminal theme writes its own words in lower case. Process names stay as they are.
    pub fn say(&self, words: &str) -> String {
        if self.mono { words.to_lowercase() } else { words.to_owned() }
    }

    pub fn radius(&self, native: f32) -> f32 { if self.mono { 0.0 } else { native } }
}
