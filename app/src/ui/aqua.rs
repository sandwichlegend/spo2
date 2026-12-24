//! What Mac OS X 10.4 drew: pinstripes, gel buttons, group boxes, Activity Monitor's graph of small
//! blocks, and the window frame itself. The colours were measured from its own windows.

use rune::{Color, El, Shape, ShapeGradient, Tx, col, el, row, text};

use super::Ui;
use super::charts::then;
use super::platinum::{TITLE, resize_edges};
use super::skin::{Skin, hex};

/// The round corners at the top of a window. Its bottom ones are square.
const CORNER: f32 = 6.0;
/// What a graph draws its series in, on black.
pub const INKS: [u32; 3] = [0x00f000, 0xff4a2e, 0x5b8cff];

fn down([_, y, _, h]: [f32; 4], stops: &[(f32, Color)]) -> ShapeGradient { ShapeGradient::linear([0.0, y], [0.0, y + h], stops) }

fn inset([x, y, w, h]: [f32; 4], by: f32) -> [f32; 4] { [x + by, y + by, w - 2.0 * by, h - 2.0 * by] }

/// Two-point stripes of `light` and `dark` down a box.
fn pinstripes(shape: Shape, [x, y, w, h]: [f32; 4], light: Color, dark: Color) -> Shape {
    let count = (h / 4.0).ceil() as usize;
    (0..count).map(|i| 2.0 + 4.0 * i as f32).filter(|at| *at < h).fold(shape.rect([x, y, w, h], light), |shape, at| {
        shape.rect([x, y + at, w, 2.0_f32.min(h - at)], dark)
    })
}

/// The white glass of a control at rest.
fn white_gel(rect: [f32; 4]) -> ShapeGradient {
    down(rect, &[(0.0, hex(0xfefefe)), (0.48, hex(0xededed)), (0.52, hex(0xdcdcdc)), (1.0, Color::WHITE)])
}

/// The blue glass of what is chosen, or comes next.
fn blue_gel(rect: [f32; 4]) -> ShapeGradient {
    down(rect, &[(0.0, hex(0xe4ebf8)), (0.14, hex(0xbbd5f0)), (0.48, hex(0x9ec7f0)), (0.52, hex(0x70adef)), (1.0, hex(0xc1feff))])
}

/// Glass of any colour, lit from above and glowing at the bottom.
fn gel(rect: [f32; 4], color: Color) -> ShapeGradient {
    let lit = |by| color.mix(Color::WHITE, by);
    down(rect, &[(0.0, lit(0.75)), (0.46, lit(0.3)), (0.5, color), (1.0, lit(0.5))])
}

/// A push button's body: a pill, blue when it is the one to press.
pub fn pill(shape: Shape, [w, h]: [f32; 2], main: bool) -> Shape {
    let (whole, face) = ([0.0, 0.0, w, h], inset([0.0, 0.0, w, h], 1.0));
    let edge = if main { ShapeGradient::vertical(hex(0x1c2f8c), hex(0x4a5a78)) } else { ShapeGradient::vertical(hex(0x858585), hex(0x616161)) };
    shape
        .rounded_rect([0.0, 1.0, w, h], h / 2.0, Color::BLACK.alpha(0.16))
        .rounded_rect_gradient(whole, h / 2.0, edge)
        .rounded_rect_gradient(face, h / 2.0 - 1.0, if main { blue_gel(face) } else { white_gel(face) })
}

/// One segment of a row of tabs.
pub fn segment(shape: Shape, [w, h]: [f32; 2], on: bool) -> Shape {
    let face = [0.0, 0.0, w, h];
    shape.rect_gradient(face, if on { blue_gel(face) } else { white_gel(face) })
}

pub fn checkbox(shape: Shape, [w, h]: [f32; 2], on: bool) -> Shape {
    let face = inset([0.0, 0.0, w, h], 1.0);
    let shape = shape
        .rounded_rect([0.0, 1.0, w, h], 3.0, Color::BLACK.alpha(0.16))
        .rounded_rect([0.0, 0.0, w, h], 3.0, if on { hex(0x2a3f8f) } else { hex(0x777777) })
        .rounded_rect_gradient(face, 2.0, if on { blue_gel(face) } else { white_gel(face) });
    if on { shape.stroke(vec![[3.5, 6.5], [6.0, 10.0], [12.5, -0.5]], 2.0, Color::BLACK) } else { shape }
}

/// The progress bar: gel end to end in a pale trough.
pub fn progress(shape: Shape, [w, h]: [f32; 2], parts: &[(f32, Color)]) -> Shape {
    let inside = inset([0.0, 0.0, w, h], 1.0);
    let shape = shape
        .rect([0.0, 1.0, w, h], Color::WHITE)
        .rect([0.0, 0.0, w, h], hex(0x8e8e8e))
        .rect_gradient(inside, ShapeGradient::vertical(hex(0xd2d2d2), hex(0xfafafa)));
    let mut x = 1.0;
    parts.iter().fold(shape, |shape, &(share, color)| {
        let wide = (share.clamp(0.0, 1.0) * (w - 2.0)).round().min(w - 1.0 - x);
        let bar = [x, 1.0, wide, h - 2.0];
        x += wide.max(0.0);
        if wide < 2.0 { shape } else { shape.rect_gradient(bar, gel(bar, color)).rect([x - 1.0, 1.0, 1.0, h - 2.0], color.mix(Color::BLACK, 0.45)) }
    })
}

/// The colour a series is drawn in, framed as Activity Monitor's legend was.
pub fn swatch(color: Color) -> El {
    el().key("swatch").size(11.0, 11.0).a11y_hidden().shape(
        Shape::new().rect([0.0, 0.0, 11.0, 11.0], hex(0x7f7f7f)).rect([1.0, 1.0, 9.0, 9.0], Color::WHITE).rect([2.0, 2.0, 7.0, 7.0], color),
    )
}

/// A round-cornered box in the pinstripes, with its title over it.
pub fn group_box(title: Option<El>, said: Option<El>, inside: El) -> El {
    let head = title.map(|title| row().key("head").w_full().px(4.0).pb(4.0).center_y().gap(12.0).child(title).child(el().key("space").grow(1.0)).children(said));
    let inside = inside.padding(12.0).shape_with(|[w, h], _| {
        let shape = Shape::new().rounded_rect_gradient([0.0, 0.0, w, h], 5.0, down([0.0, 0.0, w, 8.0], &[(0.0, hex(0x9b9b9b)), (1.0, hex(0xc8c8c8))]));
        pinstripes(shape.rounded_rect([1.0, 1.0, w - 2.0, h - 2.0], 4.0, hex(0xe8e8e8)), [1.0, 5.0, w - 2.0, h - 10.0], hex(0xe8e8e8), hex(0xe4e4e4))
    });
    col().key("group").w_full().children(head).child(inside)
}

/// A white box for rows, with a darker line along its top.
pub fn list_box(inside: El) -> El {
    inside.padding(1.0).shape_with(|[w, h], _| {
        Shape::new().rect([0.0, 0.0, w, h], hex(0xbebebe)).rect([0.0, 0.0, w, 1.0], hex(0x8e8e8e)).rect([1.0, 1.0, w - 2.0, h - 2.0], Color::WHITE)
    })
}

/// A column's heading, blue where the rows are sorted by it.
pub fn heading(shape: Shape, [w, h]: [f32; 2], on: bool) -> Shape {
    let face = [0.0, 0.0, w, h];
    if on {
        let blue = down(face, &[(0.0, hex(0xd0e2f5)), (0.48, hex(0x8ebbe8)), (0.52, hex(0x65a5e4)), (1.0, hex(0xbbfcff))]);
        return shape.rect_gradient(face, blue).rect([0.0, h - 1.0, w, 1.0], hex(0x6693c0));
    }
    let white = down(face, &[(0.0, Color::WHITE), (0.48, hex(0xf1f1f1)), (0.52, hex(0xe3e3e3)), (1.0, Color::WHITE)]);
    shape.rect_gradient(face, white).rect([0.0, h - 1.0, w, 1.0], hex(0xb2b2b2)).rect([w - 1.0, 0.0, 1.0, h], hex(0xc4c4c4))
}

/// A block and the gap after it, across and up.
const PITCH: [f32; 2] = [4.0, 3.0];

/// A black screen, and how many rows of blocks it has.
fn screen(shape: Shape, [w, h]: [f32; 2]) -> (Shape, f32) {
    let shape = shape.rect([0.0, 1.0, w, h], Color::WHITE).rect([0.0, 0.0, w, h], hex(0x6e6e6e)).rect([1.0, 1.0, w - 2.0, h - 2.0], Color::BLACK);
    (shape, ((h - 3.0) / PITCH[1]).floor().max(1.0))
}

/// Cuts whole columns into blocks.
fn cut(shape: Shape, [w, h]: [f32; 2], rows: f32) -> Shape {
    (1..=rows as usize).fold(shape, |shape, i| shape.rect([1.0, h - 1.0 - PITCH[1] * i as f32, w - 2.0, 1.0], Color::BLACK))
}

/// How many blocks a reading lights. Even the lowest lights one, as a gap means no reading.
fn lit(share: f32, rows: f32) -> f32 { (share.clamp(0.0, 1.0) * rows).round().max(1.0) }

/// Activity Monitor's graph. The first series fills its columns, and the others are a block each.
pub fn blocks(size: [f32; 2], lines: &[Vec<f32>], (low, high): (f32, f32), span: usize, back: Option<usize>) -> Shape {
    let [w, h] = size;
    let (mut shape, rows) = screen(Shape::new(), size);
    let count = ((w - 2.0) / PITCH[0]).floor().max(1.0) as usize;
    // Flush right, where the newest reading is.
    let left = w - 1.0 - count as f32 * PITCH[0];
    let tall = |v: f32| lit((v - low) / (high - low), rows) * PITCH[1];
    for (n, line) in lines.iter().enumerate() {
        for column in 0..count {
            let first = column * span / count;
            let past = ((column + 1) * span / count).max(first + 1);
            // The highest of the readings that share a column, so no spike is lost.
            let shared = (first..past).filter_map(|i| line.get((i + line.len()).checked_sub(span)?).copied());
            let Some(v) = shared.filter(|v| v.is_finite()).reduce(f32::max) else { continue };
            let (tall, deep) = (tall(v), if n == 0 { tall(v) } else { PITCH[1] });
            // At rest the others leave the first one's lowest blocks in sight.
            if n == 0 || tall > PITCH[1] {
                shape = shape.rect([left + 1.0 + column as f32 * PITCH[0], h - 1.0 - tall, PITCH[0] - 1.0, deep], hex(INKS[n]));
            }
        }
    }
    shape = cut(shape, size, rows);
    let Some(back) = back else { return shape };
    let at = (w - 2.0 - back as f32 * (w - 3.0) / (span - 1) as f32).round();
    shape = shape.rect([at, 1.0, 1.0, h - 2.0], Color::WHITE);
    then(lines, back).into_iter().fold(shape, |shape, (n, v)| {
        let y = h - 1.0 - tall(v);
        shape.rect([at - 3.0, y - 2.0, 7.0, 6.0], Color::WHITE).rect([at - 2.0, y - 1.0, 5.0, 4.0], hex(INKS[n]).mix(Color::BLACK, 0.3))
    })
}

/// One reading as a column of blocks.
pub fn column(size: [f32; 2], share: f32) -> Shape {
    let [w, h] = size;
    let (shape, rows) = screen(Shape::new(), size);
    let tall = lit(share, rows) * PITCH[1];
    cut(shape.rect([3.0, h - 1.0 - tall, w - 6.0, tall], hex(INKS[0])), size, rows)
}

#[derive(Clone, Copy)]
enum Light {
    Close,
    Minimize,
    Zoom,
}

/// One of the three glass buttons. Its sign shows while the pointer is over any of them.
fn light(kind: Light, live: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let (label, glass) = match kind {
        Light::Close => ("Close", [0xc34a43, 0xf9b5aa]),
        Light::Minimize => ("Minimize", [0xe89e28, 0xfdfd91]),
        Light::Zoom => ("Zoom", [0x75b12d, 0xdbfd95]),
    };
    let [dark, glow] = if live { glass } else { [0xc4c4c4, 0xf4f4f4] }.map(hex);
    let rim = if live { ShapeGradient::vertical(dark.mix(Color::BLACK, 0.85), dark.mix(Color::BLACK, 0.35)) } else { ShapeGradient::vertical(hex(0x8a8a8a), hex(0xa8a8a8)) };
    let face = Shape::new()
        .rounded_rect([0.0, 1.0, 14.0, 14.0], 7.0, Color::WHITE.alpha(0.6))
        .rounded_rect_gradient([0.0, 0.0, 14.0, 14.0], 7.0, rim)
        .rounded_rect_gradient([1.0, 1.0, 12.0, 12.0], 6.0, down([0.0, 1.0, 0.0, 12.0], &[(0.0, dark), (0.35, dark), (1.0, glow)]))
        .rounded_rect_gradient([3.5, 1.5, 7.0, 4.0], 2.0, ShapeGradient::vertical(Color::WHITE.alpha(0.9), Color::WHITE.alpha(0.15)));
    let ink = dark.mix(Color::BLACK, 0.7);
    let sign = match kind {
        Light::Close => Shape::new().stroke(vec![[4.5, 4.5], [9.5, 9.5]], 1.5, ink).stroke(vec![[9.5, 4.5], [4.5, 9.5]], 1.5, ink),
        Light::Minimize => Shape::new().rect([3.5, 6.25, 7.0, 1.5], ink),
        Light::Zoom => Shape::new().rect([3.5, 6.25, 7.0, 1.5], ink).rect([6.25, 3.5, 1.5, 7.0], ink),
    };
    el().key(label)
        .role("button")
        .label(label)
        .size(14.0, 14.0)
        .radius(7.0)
        .shape(face)
        .press(Color::BLACK.alpha(0.3))
        .on_press(act)
        .child(el().key("sign").size(14.0, 14.0).a11y_hidden().shape(sign).group_opacity(0.0, 1.0))
}

/// Tiger's window. One not in use is paler, and its buttons lose their colour.
pub fn window(skin: &Skin, title: &str, inside: El) -> El {
    let live = skin.active;
    let lights = row()
        .key("lights")
        .hover_group_pointer()
        .absolute(8.0, 4.0)
        .gap(7.0)
        .child(light(Light::Close, live, |_, tx| tx.close_window()))
        .child(light(Light::Minimize, live, |_, tx| tx.minimize()))
        .child(light(Light::Zoom, live, |_, tx| tx.toggle_maximized()));
    let bar = row()
        .key("title-bar")
        .w_full()
        .h(TITLE)
        .center()
        .window_drag_only()
        .on_double_press(|_: &mut Ui, tx: &mut Tx| tx.minimize())
        .shape_with(move |[w, h], _| {
            let [top, bottom, line] = if live { [0xe8e8e8, 0xcacaca, 0x8c8c8c] } else { [0xf4f4f4, 0xe6e6e6, 0xb0b0b0] }.map(hex);
            Shape::new()
                .rounded_rect_corners([0.0, 0.0, w, h], [CORNER, CORNER, 0.0, 0.0], hex(0xf9f9f9))
                .rounded_rect_corners_gradient([0.0, 1.0, w, h - 1.0], [CORNER, CORNER, 0.0, 0.0], ShapeGradient::vertical(top, bottom))
                .rect([0.0, h - 1.0, w, 1.0], line)
        })
        .child(text(title.to_owned()).key("name").font(skin.font(13.0, 400.0)).color(if live { Color::BLACK } else { hex(0x7a7a7a) }))
        .child(lights);
    let content = inside.w_full().grow(1.0).min_h(0.0).shape_with(|[w, h], _| {
        // The hairline keeps the window's edge clear of a white one behind it.
        let edge = Color::BLACK.alpha(0.28);
        pinstripes(Shape::new(), [0.0, 0.0, w, h], hex(0xf0f0f0), hex(0xececec)).rect([0.0, 0.0, 0.5, h], edge).rect([w - 0.5, 0.0, 0.5, h], edge).rect([0.0, h - 0.5, w, 0.5], edge)
    });
    let grip = el().key("grip").size(15.0, 15.0).pin(None, None, Some(1.0), Some(1.0)).a11y_hidden().shape([3.0, 7.0, 11.0].into_iter().fold(Shape::new(), |shape, at| {
        shape.stroke(vec![[at, 14.0], [14.0, at]], 1.0, hex(0x8a8a8a)).stroke(vec![[at + 1.0, 14.0], [14.0, at + 1.0]], 1.0, Color::WHITE)
    }));
    col().key("window").w_full().h_full().child(bar).child(content).child(grip).children(resize_edges())
}

/// The strip under the title bar, in paler stripes.
pub fn toolbar(line: El) -> El {
    line.shape_with(|[w, h], _| pinstripes(Shape::new(), [0.0, 0.0, w, h], hex(0xf7f7f7), hex(0xf4f4f4)).rect([0.0, h - 1.0, w, 1.0], hex(0x9f9f9f)))
}

/// What hangs from the menu bar, square where it meets it.
pub fn panel(inside: El) -> El {
    inside.radius(CORNER).shadow(5.0, 18.0, Color::BLACK.alpha(0.4)).shape_with(|[w, h], _| {
        let round = |by: f32| [0.0, 0.0, CORNER - by, CORNER - by];
        let shape = Shape::new().rounded_rect_corners([0.0, 0.0, w, h], round(0.0), hex(0xa0a0a0)).rounded_rect_corners([1.0, 0.0, w - 2.0, h - 1.0], round(1.0), hex(0xf0f0f0));
        pinstripes(shape, [1.0, 0.0, w - 2.0, h - CORNER], hex(0xf0f0f0), hex(0xececec))
    })
}

/// The window in miniature, for choosing a theme by its looks.
pub fn thumbnail([w, h]: [f32; 2], line: &[f32]) -> Shape {
    let mut shape = pinstripes(Shape::new(), [0.0, 0.0, w, h], hex(0xf0f0f0), hex(0xe8e8e8))
        .rect_gradient([0.0, 0.0, w, 14.0], ShapeGradient::vertical(hex(0xe8e8e8), hex(0xcacaca)))
        .rect([0.0, 14.0, w, 1.0], hex(0x8c8c8c))
        .rect([0.0, 15.0, 44.0, h - 15.0], hex(0xe7edf6))
        .rect([44.0, 15.0, 1.0, h - 15.0], hex(0xa5a5a5))
        .rounded_rect([w / 2.0 - 12.0, 5.0, 24.0, 4.0], 2.0, hex(0x444444));
    for (i, [dark, glow]) in [[0xc34a43, 0xf9b5aa], [0xe89e28, 0xfdfd91], [0x75b12d, 0xdbfd95]].into_iter().enumerate() {
        let at = [5.0 + 10.0 * i as f32, 3.5, 7.0, 7.0];
        shape = shape.rounded_rect(at, 3.5, hex(dark).mix(Color::BLACK, 0.6)).rounded_rect_gradient(inset(at, 1.0), 2.5, ShapeGradient::vertical(hex(dark), hex(glow)));
    }
    shape = shape.rect([0.0, 19.0, 44.0, 10.0], hex(0x3875d7));
    for i in 0..7 {
        let (y, ink) = (22.0 + 12.0 * i as f32, if i == 0 { Color::WHITE } else { hex(0x4a5f85) });
        shape = shape.rounded_rect([6.0, y, 4.0, 4.0], 1.5, ink).rounded_rect([14.0, y + 0.5, 18.0, 3.0], 1.5, ink);
    }
    let wide = ((w - 64.0) / 2.0).floor();
    for i in 0..4 {
        let [x, y, tall] = [51.0 + (wide + 5.0) * (i % 2) as f32, 21.0 + 46.0 * (i / 2) as f32, 41.0];
        shape = shape
            .rounded_rect([x, y, wide, tall], 4.0, hex(0xa8a8a8))
            .rounded_rect([x + 1.0, y + 1.0, wide - 2.0, tall - 2.0], 3.0, hex(0xe4e4e4))
            .rounded_rect([x + 5.0, y + 5.0, 16.0, 6.0], 2.0, hex(0x222222))
            .rect([x + 5.0, y + 15.0, wide - 10.0, 21.0], Color::BLACK);
        for column in 0..((wide - 11.0) / 4.0) as usize {
            let blocks = (line[(column + i * 5) % line.len()] * 6.0).round().max(1.0) as usize;
            for block in 0..blocks {
                shape = shape.rect([x + 6.0 + 4.0 * column as f32, y + 33.0 - 3.0 * block as f32, 3.0, 2.0], hex(INKS[0]));
            }
        }
    }
    shape
}
