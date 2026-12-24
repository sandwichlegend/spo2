//! Bondi's translucent plastic: a tint over a blur of whatever is behind the window.

use rune::{Color, El, MaterialParams, Shape, ShapeGradient, SystemMaterial};

use super::skin::hex;

/// How much of the tint is colour rather than what is behind it.
pub const DENSITY: f32 = 0.64;
const BLUR: f32 = 30.0;
/// White text has to stay readable over a white page, so what shows through is darkened.
pub const DIMMING: f32 = 0.36;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Plastic {
    /// Coloured all the way through, for light mode.
    Solid,
    /// Dark, with a light in one corner, for dark mode.
    Lit,
}

impl Plastic {
    /// The tint from its top edge to its bottom.
    pub fn tint(self) -> [Color; 3] {
        match self {
            Plastic::Solid => [hex(0x1f7f9a), hex(0x007c99), hex(0x006d86)],
            Plastic::Lit => [hex(0x003344), hex(0x00293b), hex(0x001b28)],
        }
    }

    /// Lays the plastic behind `inside`. `load` is the CPU's, from 0 to 1, which the light follows.
    /// `solid` leaves out what is behind the window, for people who ask macOS for less transparency.
    pub fn behind(self, inside: El, radius: f32, load: f32, solid: bool) -> El {
        let [top, middle, bottom] = self.tint();
        let density = if solid { 1.0 } else { DENSITY };
        // Rune draws this fill only where there is no desktop to blur, as in a snapshot.
        let inside = inside.radius(radius).fill(middle).shape_with(move |[w, h], _| {
            let all = [0.0, 0.0, w, h];
            let paint = |shape: Shape, gradient| shape.rounded_rect_gradient(all, radius, gradient);
            let body = [(0.0, top.alpha(density)), (0.38, middle.alpha(density)), (1.0, bottom.alpha(density))];
            let shape = paint(Shape::new(), ShapeGradient::linear_angle(2.93, body));
            let glow = |centre: [f32; 2], reach: [f32; 2], stops: &[(f32, Color)]| {
                ShapeGradient::radial([w * centre[0], h * centre[1]], [w * reach[0], h * reach[1]], stops)
            };
            match self {
                Plastic::Solid => {
                    let light = hex(0x42afd0);
                    paint(shape, glow([0.84, 1.04], [0.7, 0.6], &[(0.0, light.alpha(0.4)), (0.72, light.alpha(0.0))]))
                }
                Plastic::Lit => {
                    let bright = 0.42 + load * 0.5;
                    let stops = [(0.0, hex(0x309dbd).alpha(bright)), (0.45, hex(0x007c99).alpha(bright * 0.55)), (1.0, hex(0x007c99).alpha(0.0))];
                    paint(shape, glow([0.96, 0.92], [0.46 + load * 0.34, 0.44 + load * 0.4], &stops))
                }
            }
        });
        if solid {
            return inside;
        }
        let through = MaterialParams::new().blur(BLUR).saturation(1.7).brightness(DIMMING);
        inside.system_material_with(SystemMaterial::Backdrop, through)
    }
}
