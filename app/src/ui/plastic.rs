//! Bondi's translucent plastic: a tint over Liquid Glass, which shows what is behind the window.

use rune::{Color, El, Shape, ShapeGradient, SystemMaterial};

use crate::config::Flavor;

/// How bright a white page is through macOS's dark glass, from 0 to 1. Measured, and rounded up.
pub const WHITE_PAGE: f32 = 0.7;
/// How opaque the lesser text is.
pub const DIM: f32 = 0.92;
const CONTRAST: f32 = 4.5;

type Rgb = [f32; 3];

#[derive(Clone, Copy, PartialEq)]
pub struct Plastic {
    pub flavor: Flavor,
    /// Dark, with a light in one corner, for dark mode. Otherwise it is coloured all the way through.
    pub lit: bool,
    /// How much of what is behind the window comes through, from 0 to 1.
    pub through: f32,
}

impl Flavor {
    fn rgb(self) -> Rgb {
        match self {
            Flavor::Bondi => [0.0, 0.486, 0.6],
            Flavor::Blueberry => [0.184, 0.373, 0.784],
            Flavor::Grape => [0.435, 0.247, 0.702],
            Flavor::Strawberry => [0.753, 0.165, 0.294],
            Flavor::Tangerine => [0.761, 0.337, 0.047],
            Flavor::Lime => [0.302, 0.486, 0.055],
            Flavor::Graphite => [0.333, 0.38, 0.424],
        }
    }

    pub fn color(self) -> Color { opaque(self.rgb()) }
}

impl Plastic {
    /// `translucency` is a percentage.
    pub fn new(flavor: Flavor, lit: bool, translucency: u8) -> Self {
        // At the most, the tint is still what gives the window its colour.
        Self { flavor, lit, through: 0.6 * f32::from(translucency) / 100.0 }
    }

    /// The tint from its top edge to its bottom.
    pub fn tint(self) -> [Color; 3] {
        let shades = if self.lit { [0.42, 0.34, 0.23] } else { [1.06, 1.0, 0.88] };
        shades.map(|shade| self.shade(shade, self.through))
    }

    /// The colour of the light in the corner.
    pub fn light(self) -> Color { self.shade(1.2, 0.0) }

    /// The plastic with nothing coming through it.
    pub fn solid(self) -> Color { self.shade(if self.lit { 0.34 } else { 1.0 }, 0.0) }

    /// The flavour, lighter or darker, that lets `through` of what is behind it show. It is never so
    /// light that white text is hard to read on it.
    fn shade(self, shade: f32, through: f32) -> Color {
        // A white page would wash the colour out, so the tint leaves room for what the page adds.
        // Dark plastic has little colour to take from, and needs no room.
        let room = if self.lit { 0.0 } else { WHITE_PAGE * through };
        let cover = |level: f32| self.flavor.rgb().map(|c| ((c * level).min(1.0) * if self.lit { 1.0 - through } else { 1.0 } - room).max(0.0));
        let readable = |level: f32| {
            let page = cover(level).map(|c| c + WHITE_PAGE * through);
            let text = page.map(|c| DIM + c * (1.0 - DIM));
            (luminance(text) + 0.05) / (luminance(page) + 0.05) >= CONTRAST
        };
        let level = (0..100).map(|less| shade * (1.0 - less as f32 / 100.0)).find(|&level| readable(level)).unwrap_or(0.0);
        opaque(cover(level).map(|c| c / (1.0 - through))).alpha(1.0 - through)
    }

    /// Lays the plastic behind `inside`. `load` is the CPU's, from 0 to 1, which the light follows.
    /// `solid` leaves out what is behind the window, for people who ask macOS for less transparency.
    pub fn behind(self, inside: El, radius: f32, load: f32, solid: bool) -> El {
        let plastic = if solid { Self { through: 0.0, ..self } } else { self };
        let ([top, middle, bottom], light) = (plastic.tint(), plastic.light());
        let inside = inside.radius(radius).fill(plastic.solid()).shape_with(move |[w, h], _| {
            let paint = |shape: Shape, gradient| shape.rounded_rect_gradient([0.0, 0.0, w, h], radius, gradient);
            let shape = paint(Shape::new(), ShapeGradient::linear_angle(2.93, [(0.0, top), (0.38, middle), (1.0, bottom)]));
            // Dark plastic glows brighter and wider as the CPU works harder.
            let (centre, reach, bright) = if plastic.lit {
                ([0.96, 0.92], [0.46 + load * 0.34, 0.44 + load * 0.4], 0.42 + load * 0.5)
            } else {
                ([0.84, 1.04], [0.7, 0.6], 0.4)
            };
            let stops = [(0.0, light.alpha(bright)), (0.45, light.alpha(bright * 0.45)), (1.0, light.alpha(0.0))];
            paint(shape, ShapeGradient::radial([w * centre[0], h * centre[1]], [w * reach[0], h * reach[1]], stops))
        });
        if solid { inside } else { inside.system_material(SystemMaterial::Glass) }
    }
}

fn opaque([r, g, b]: Rgb) -> Color {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    Color::srgb(byte(r) << 16 | byte(g) << 8 | byte(b))
}

/// WCAG's relative luminance of an encoded sRGB colour.
pub fn luminance(rgb: Rgb) -> f32 {
    let [r, g, b] = rgb.map(|v| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
