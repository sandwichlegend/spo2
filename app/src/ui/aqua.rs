//! What Mac OS X 10.4 drew: a window of brushed metal with white panes let into it, as the Finder's
//! and iTunes' were, its buttons of the same metal, blue gel, scroll bars, Activity Monitor's graph
//! of small blocks, and a striped menu. The colours were measured from its own windows.

use std::f32::consts::TAU;

use rune::{Color, El, ImageFilter, Phase, Pixels, PopupMenu, ScrollSpec, Shape, ShapeGradient, Tx, col, el, row, text};

use super::{Page, Ui, icons};
use super::charts::{arc, then};
use super::platinum::{TITLE, dent, resize_edges, turns};
use super::skin::{Skin, hex};

/// The round corners of a window, and of the menu that hangs from the menu bar.
const CORNER: f32 = 6.0;
/// What a graph draws its series in, on black.
pub const INKS: [u32; 3] = [0x00f000, 0xff4a2e, 0x5b8cff];

fn down([_, y, _, h]: [f32; 4], stops: &[(f32, Color)]) -> ShapeGradient { ShapeGradient::linear([0.0, y], [0.0, y + h], stops) }

fn inset([x, y, w, h]: [f32; 4], by: f32) -> [f32; 4] { [x + by, y + by, w - 2.0 * by, h - 2.0 * by] }

/// The brushing is this many points each way before it comes round again.
const GRAIN: f32 = 512.0;

thread_local! {
    static BRUSHED: Pixels = brushed();
    /// For a window in use, and for one that is not.
    static SHEEN: [Pixels; 2] = [sheen(0xbe, 0xe7), sheen(0xd8, 0xee)];
}

/// How light falls across a sheet of metal: from `edge` at its sides to `middle`. A picture, as a
/// gradient this wide shows its steps.
fn sheen(edge: u8, middle: u8) -> Pixels {
    let across = (0..=255).flat_map(|x| {
        let near = 1.0 - (x as f32 / 127.5 - 1.0).abs();
        let grey = edge + (f32::from(middle - edge) * near.powf(1.2)).round() as u8;
        [grey, grey, grey, 255]
    });
    Pixels::from_rgba(256, 1, across.collect())
}

/// Brushed metal's grain, made once: short scratches, each fading out at its ends, on lines of
/// nearly one shade. It only darkens, so it lies over any sheen.
fn brushed() -> Pixels {
    const SIDE: usize = GRAIN as usize;
    const SCRATCHES: usize = 14;
    let mut seed = 0x9e37_79b9_u32;
    let mut chance = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / (1 << 24) as f32
    };
    let mut bytes = Vec::with_capacity(SIDE * SIDE * 4);
    for _ in 0..SIDE {
        let mut line = [10.0 + 4.0 * chance(); SIDE];
        for _ in 0..SCRATCHES {
            let (from, long) = ((chance() * GRAIN) as usize, 40.0 + 160.0 * chance());
            // Most are faint, and a few catch the light.
            let deep = 11.0 * (chance() - 0.5) * (0.4 + chance());
            for x in 0..long as usize {
                line[(from + x) % SIDE] += deep * (x as f32 / long * TAU / 2.0).sin();
            }
        }
        for shade in line {
            // Between two shades it is a matter of chance, or each step would show as an edge.
            bytes.extend([0, 0, 0, (shade.clamp(0.0, 40.0) + chance()) as u8]);
        }
    }
    Pixels::from_rgba(SIDE as u32, SIDE as u32, bytes)
}

/// The grain, over all of what it is put in.
fn grain() -> El {
    BRUSHED.with(|brushed| el().key("grain").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).mb(2.0).radius(CORNER).a11y_hidden().pixels_tile(brushed, [GRAIN, GRAIN]).image_filter(ImageFilter::Nearest))
}

/// A sheet of metal for a window to be made of, under everything else in it: brightest down its
/// middle, lit along its top edge and dark along its bottom.
fn sheet(live: bool) -> [El; 3] {
    let all = |key: &'static str| el().key(key).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).a11y_hidden();
    let light = SHEEN.with(|sheen| all("sheen").mt(1.0).mb(2.0).radius(CORNER).pixels(&sheen[usize::from(!live)]));
    let edges = all("edges").shape_with(|[w, h], _| {
        Shape::new()
            .rect([CORNER, 1.0, w - 2.0 * CORNER, 1.0], Color::WHITE.alpha(0.3))
            .rect([CORNER, 2.0, w - 2.0 * CORNER, 1.0], Color::WHITE.alpha(0.12))
            .rect([0.0, CORNER, 1.0, h - 2.0 * CORNER], Color::BLACK.alpha(0.09))
            .rect([w - 1.0, CORNER, 1.0, h - 2.0 * CORNER], Color::BLACK.alpha(0.09))
    });
    [light, grain(), edges]
}

/// The edges a sheet of metal shows round its face.
fn rim([w, h]: [f32; 2]) -> Shape {
    Shape::new().rounded_rect([0.0, 0.0, w, h], CORNER, hex(0x404040)).rounded_rect([0.0, 0.0, w, h - 1.0], CORNER, hex(0x8c8c8c)).rounded_rect([0.0, 0.0, w, h - 2.0], CORNER, hex(0xf8f8f8))
}

/// A pane let into the metal: shaded along its top, lit along its other sides.
fn well(shape: Shape, [x, y, w, h]: [f32; 4]) -> Shape {
    shape
        .rect([x, y - 1.0, w, 1.0], Color::BLACK.alpha(0.18))
        .rect([x - 1.0, y, w + 2.0, h], Color::WHITE.alpha(0.55))
        .rect([x, y + h, w, 1.0], Color::WHITE.alpha(0.75))
        .rect([x, y, w, h], hex(0x797979))
        .rect([x, y, w, 1.0], hex(0x666666))
        .rect([x, y + h - 1.0, w, 1.0], hex(0x666666))
}

/// A button of the same metal as the window, standing out of it.
fn plate(shape: Shape, rect: [f32; 4], round: [f32; 4]) -> Shape {
    let [x, y, w, h] = rect;
    let face = inset(rect, 1.0);
    shape
        .rounded_rect_corners([x, y - 1.0, w, h], round, Color::BLACK.alpha(0.1))
        .rounded_rect_corners([x, y + 1.0, w, h], round, Color::WHITE.alpha(0.3))
        .rounded_rect_corners(rect, round, hex(0x6c6c6c))
        .rounded_rect_corners_gradient(face, round.map(|r| (r - 1.0).max(0.0)), polished(face, false))
}

/// The face of a metal button: paler above its middle than below. One that is on is blue.
fn polished(face: [f32; 4], on: bool) -> ShapeGradient {
    if on {
        down(face, &[(0.0, hex(0x88a5d1)), (0.05, hex(0x91b4e6)), (0.68, hex(0xb2dcf6)), (0.75, hex(0x8fd1f6)), (0.95, hex(0x90d9f9)), (1.0, hex(0x8bc9e2))])
    } else {
        down(face, &[(0.0, hex(0xeaeaea)), (0.5, hex(0xf3f3f3)), (0.5, hex(0xdadada)), (1.0, hex(0xf2f2f2))])
    }
}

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

/// A push button's glass, a line at a time from the top, as Tiger drew it: clear, the default one
/// at rest, and any one held.
const CLEAR: [u32; 19] = [0xf9f9f9, 0xf4f4f4, 0xf1f1f1, 0xeeeeee, 0xececec, 0xececec, 0xececec, 0xededed, 0xdadada, 0xdfdfdf, 0xe3e3e3, 0xe7e7e7, 0xebebeb, 0xf0f0f0, 0xf3f3f3, 0xf9f9f9, 0xffffff, 0xffffff, 0xffffff];
const DEFAULT: [u32; 19] = [0xb5b6dd, 0xbec6e7, 0xadc0e4, 0x9db9e2, 0x8ab3e0, 0x7eb0e1, 0x81b1e3, 0x7cb1e5, 0x4795e2, 0x539eea, 0x58a2ec, 0x61abf8, 0x6ab4ff, 0x6eb8ff, 0x75c0ff, 0x78c6ff, 0x7fccff, 0x7ed3ff, 0x7acbec];
const HELD: [u32; 19] = [0xc8d5ed, 0xbbd2ec, 0xb0cdea, 0xa6c7e8, 0x9fc3e8, 0x9ac1e9, 0x98c1ec, 0x97c2ee, 0x6eadee, 0x77b5f4, 0x7fbcfa, 0x88c5ff, 0x8fccff, 0x95d2ff, 0x9cd9ff, 0x9fdfff, 0xa6e6ff, 0xacefff, 0xaff9ff];

/// Makes `body` a push button. The `main` one is blue at rest, and any one is while held.
pub fn push(body: El, main: bool) -> El {
    let lines = if main { DEFAULT } else { CLEAR }.into_iter().zip(HELD).enumerate().map(|(i, (rest, held))| {
        turns(el().key(format!("line{i}")).w_full().h(1.0), hex(rest), hex(held))
    });
    let glass = col().key("glass").pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0)).clip_rounded(9.5).children(lines);
    let rim = turns(el().key("rim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(10.5), hex(if main { 0x4a4a92 } else { 0x5f5f5f }), hex(0x43437d));
    let shadow = |[w, h]: [f32; 2], _: _| Shape::new().rounded_rect([0.0, 1.0, w, h], 10.5, Color::BLACK.alpha(0.25));
    body.press_group().h(21.0).px(16.0).radius(10.5).shape_with(shadow).child(rim).child(glass)
}

/// How dark metal and glass go while they are held.
const DENT: f32 = 0.45;

/// A row of joined buttons, of which the `chosen` one is blue. `pick` gets the place of the one pressed.
pub fn segments(skin: &Skin, key: &'static str, label: &str, names: &[&'static str], chosen: usize, pick: impl Fn(&mut Ui, usize, &mut Tx) + Clone + 'static) -> El {
    let last = names.len() - 1;
    let all = names.iter().enumerate().map(|(at, &name)| {
        let (on, pick) = (at == chosen, pick.clone());
        // Each has its left edge from the one before it.
        let (left, right) = (if at == 0 { 4.0 } else { 0.0 }, if at == last { 4.0 } else { 0.0 });
        dent(row().key(name), [left, right, right, left], DENT)
            .role("radio")
            .label(name)
            .checked(on)
            .focusable(true)
            .h(22.0)
            .px(12.0)
            .ml(if at == 0 { 0.0 } else { -1.0 })
            .center()
            .shape_with(move |[w, h], _| {
                let face = [1.0, 1.0, w - 2.0, h - 2.0];
                let shape = plate(Shape::new(), [0.0, 0.0, w, h], [left, right, right, left]);
                if on { shape.rounded_rect_corners_gradient(face, [left, right, right, left].map(|r: f32| (r - 1.0).max(0.0)), polished(face, true)) } else { shape }
            })
            .on_press(move |ui: &mut Ui, tx: &mut Tx| pick(ui, at, tx))
            .child(text(name).key("words").font(skin.font(12.0, 400.0)).color(Color::BLACK).a11y_hidden())
    });
    row().key(key).role("radiogroup").label(label.to_owned()).center_y().children(all)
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
    el().key("swatch").size(19.0, 19.0).a11y_hidden().shape(
        Shape::new()
            .rect([0.0, 0.0, 19.0, 19.0], hex(0x8a8a8a))
            .rect([1.0, 1.0, 17.0, 17.0], Color::WHITE)
            .rect([5.0, 5.0, 9.0, 9.0], color.mix(Color::BLACK, 0.25))
            .rect([6.0, 6.0, 7.0, 7.0], color),
    )
}

/// A round-cornered box sunk a little into the metal, with its title over it.
pub fn group_box(key: &str, title: El, said: Option<El>, inside: El) -> El {
    let head = row().key("head").w_full().px(1.0).pb(5.0).center_y().gap(12.0).child(title).child(el().key("space").grow(1.0)).children(said);
    let inside = inside.padding(14.0).shape_with(|[w, h], _| box_face([0.0, 0.0, w, h]));
    col().key(format!("{key}-group")).w_full().child(head).child(inside)
}

/// A white pane for rows, let into the metal.
pub fn list_box(inside: El) -> El {
    inside.padding(1.0).shape_with(|[w, h], _| well(Shape::new(), [0.0, 0.0, w, h]).rect([1.0, 1.0, w - 2.0, h - 2.0], Color::WHITE))
}

/// A column's heading, blue where the rows are sorted by it.
pub fn heading(shape: Shape, [w, h]: [f32; 2], on: bool) -> Shape {
    let face = [0.0, 0.0, w, h];
    if on {
        let blue = down(face, &[(0.0, hex(0xd0e2f5)), (0.48, hex(0x8ebbe8)), (0.52, hex(0x65a5e4)), (1.0, hex(0xbbfcff))]);
        return shape.rect_gradient(face, blue).rect([0.0, h - 1.0, w, 1.0], hex(0x6693c0)).fill(vec![[7.0, 6.0], [14.0, 6.0], [10.5, 12.0]], hex(0x2f4d74));
    }
    let white = down(face, &[(0.0, Color::WHITE), (0.48, hex(0xf1f1f1)), (0.52, hex(0xe3e3e3)), (1.0, Color::WHITE)]);
    shape.rect_gradient(face, white).rect([0.0, h - 1.0, w, 1.0], hex(0xb2b2b2)).rect([w - 1.0, 0.0, 1.0, h], hex(0xc4c4c4))
}

/// A block and the gap after it, across and up.
const PITCH: [f32; 2] = [4.0, 3.0];

/// A black screen, and how many rows of blocks it has.
fn screen(shape: Shape, [w, h]: [f32; 2]) -> (Shape, f32) {
    let shape = well(shape, [0.0, 0.0, w, h]).rect([1.0, 1.0, w - 2.0, h - 2.0], Color::BLACK);
    (shape, ((h - 3.0) / PITCH[1]).floor().max(1.0))
}

/// Cuts whole columns into blocks.
fn cut(shape: Shape, [w, h]: [f32; 2], rows: f32) -> Shape {
    (1..=rows as usize).fold(shape, |shape, i| shape.rect([1.0, h - 1.0 - PITCH[1] * i as f32, w - 2.0, 1.0], Color::BLACK))
}

/// How many blocks a reading lights. Even the lowest lights one, as a gap means no reading.
fn lit(share: f32, rows: f32) -> f32 { (share.clamp(0.0, 1.0) * rows).round().max(1.0) }

/// Activity Monitor's graph. The first series fills its columns. Another is a block each, or when
/// `stacked` the part of the first it accounts for, filling them from below.
pub fn blocks(size: [f32; 2], lines: &[Vec<f32>], (low, high): (f32, f32), span: usize, back: Option<usize>, stacked: bool) -> Shape {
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
            let (tall, deep) = (tall(v), if n == 0 || stacked { tall(v) } else { PITCH[1] });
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
    let rim = if live { ShapeGradient::vertical(dark.mix(Color::BLACK, 0.93), dark.mix(Color::BLACK, 0.35)) } else { ShapeGradient::vertical(hex(0x8a8a8a), hex(0xa8a8a8)) };
    let face = Shape::new()
        .rounded_rect([0.0, 1.0, 14.0, 14.0], 7.0, Color::WHITE.alpha(0.6))
        .rounded_rect_gradient([0.0, 0.0, 14.0, 14.0], 7.0, rim)
        .rounded_rect_gradient([1.0, 1.0, 12.0, 12.0], 6.0, down([0.0, 1.0, 0.0, 12.0], &[(0.0, dark), (0.34, dark), (0.9, glow), (1.0, glow.mix(dark, 0.3))]))
        .rounded_rect_gradient([3.0, 1.5, 8.0, 3.5], 1.75, ShapeGradient::vertical(Color::WHITE.alpha(0.95), Color::WHITE.alpha(0.1)));
    let ink = dark.mix(Color::BLACK, 0.7);
    let sign = match kind {
        Light::Close => Shape::new().stroke(vec![[4.5, 4.5], [9.5, 9.5]], 1.5, ink).stroke(vec![[9.5, 4.5], [4.5, 9.5]], 1.5, ink),
        Light::Minimize => Shape::new().rect([3.5, 6.25, 7.0, 1.5], ink),
        Light::Zoom => Shape::new().rect([3.5, 6.25, 7.0, 1.5], ink).rect([6.25, 3.5, 1.5, 7.0], ink),
    };
    dent(el().key(label), [7.0; 4], DENT)
        .role("button")
        .label(label)
        .size(14.0, 14.0)
        .radius(7.0)
        .shape(face)
        .on_press(act)
        .child(el().key("sign").size(14.0, 14.0).a11y_hidden().shape(sign).group_opacity(0.0, 1.0))
}

/// A Tiger window of brushed metal. One not in use is paler, and its buttons lose their colour.
/// `side` is its list of pages, which the pill at the end of the title bar puts away as the
/// Finder's did, and `said` is the line along its foot.
pub fn window(ui: &Ui, skin: &Skin, title: &str, side: Option<El>, said: String, inside: El) -> El {
    let live = skin.active;
    let lights = row()
        .key("lights")
        .hover_group_pointer()
        .absolute(8.0, 4.0)
        .gap(7.0)
        .child(light(Light::Close, live, |_, tx| tx.close_window()))
        .child(light(Light::Minimize, live, |_, tx| tx.minimize()))
        .child(light(Light::Zoom, live, |_, tx| tx.toggle_maximized()));
    let lozenge = side.is_some().then(|| {
        let face = Shape::new()
            .rounded_rect([0.0, 1.0, 26.0, 11.0], 5.5, Color::WHITE.alpha(0.7))
            .rounded_rect([0.0, 0.0, 26.0, 11.0], 5.5, hex(if live { 0x3a3a3a } else { 0xa0a0a0 }))
            .rounded_rect_gradient([1.0, 1.0, 24.0, 9.0], 4.5, down([0.0, 1.0, 0.0, 9.0], &[(0.0, hex(0xc0c0c0)), (0.15, hex(0xe9e9e9)), (0.45, hex(0xcacaca)), (0.85, hex(0xfcfcfc)), (1.0, hex(0xdcdcdc))]));
        dent(el().key("lozenge"), [5.5; 4], DENT)
            .role("button")
            .label("Show or hide the list of pages")
            .size(26.0, 11.0)
            .radius(5.5)
            .pin(None, Some(5.0), Some(8.0), None)
            .shape(face)
            .on_press(|ui: &mut Ui, _: &mut Tx| ui.side_hidden = !ui.side_hidden)
    });
    let ink = if live { Color::BLACK } else { hex(0x6e6e6e) };
    let bar = row()
        .key("title-bar")
        .w_full()
        .h(TITLE)
        .center()
        .window_drag_only()
        .on_double_press(|_: &mut Ui, tx: &mut Tx| tx.minimize())
        .child(text(title.to_owned()).key("name").font(skin.font(13.0, 400.0)).color(ink))
        .child(lights)
        .children(lozenge);
    let side = side.filter(|_| !ui.side_hidden);
    let body = row().key("body").w_full().grow(1.0).min_h(0.0).px(6.0).pt(2.0).gap(7.0).children(side).child(inside.h_full().grow(1.0).flex_basis(0.0).min_w(0.0));
    let said = text(said).key("words").truncate().font(skin.small()).color(ink);
    let foot = row().key("status").w_full().h(FOOT).px(22.0).center().window_drag_only().child(said);
    // Three scores across the corner, each lit from the right.
    let grip = el().key("grip").size(13.0, 13.0).pin(None, None, Some(3.0), Some(4.0)).a11y_hidden().shape([0.0, 4.0, 8.0].into_iter().fold(Shape::new(), |shape, at| {
        shape.stroke(vec![[at + 0.5, 12.5], [12.5, at + 0.5]], 1.0, hex(0x404040)).stroke(vec![[at + 1.5, 12.5], [12.5, at + 1.5]], 1.0, hex(0xf0f0f0))
    }));
    col()
        .key("window")
        .w_full()
        .h_full()
        .shape_with(|size, _| rim(size))
        .children(sheet(live))
        .child(bar)
        .child(body)
        .child(foot)
        .child(grip)
        .children(resize_edges())
}

/// The strip of metal along a window's foot.
const FOOT: f32 = 22.0;

/// A row of a window's list of pages, and the picture in it.
pub const SOURCE: [f32; 2] = [34.0, 32.0];

/// What fills the page that is open in a window's list: the Finder's blue, or grey when the window is not in use.
pub fn chosen_source(shape: Shape, [w, h]: [f32; 2], live: bool) -> Shape {
    let [line, top, bottom] = if live { [0x0b7dd8, 0x409ae3, 0x005fcd] } else { [0x8f8f8f, 0xb5b5b5, 0x8a8a8a] }.map(hex);
    shape.rect_gradient([0.0, 1.0, w, h - 1.0], ShapeGradient::linear([0.0, 1.0], [0.0, h], [(0.0, top), (1.0, bottom)])).rect([0.0, 0.0, w, 1.0], line)
}

/// The line between the groups of a window's list.
pub fn source_line(key: String) -> El {
    el().key(key).w_full().h(9.0).a11y_hidden().shape_with(|[w, _], _| Shape::new().rect([5.0, 4.0, w - 10.0, 1.0], hex(0xb3b3b3)))
}

/// A line scored across the metal.
pub fn score(key: &'static str) -> El {
    el().key(key).w_full().h(2.0).a11y_hidden().shape_with(|[w, _], _| Shape::new().rect([0.0, 0.0, w, 1.0], Color::BLACK.alpha(0.3)).rect([0.0, 1.0, w, 1.0], Color::WHITE.alpha(0.55)))
}

/// Where macOS keeps pictures of every Mac there was.
macro_rules! types {
    () => { "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/" };
}

/// The colour picture that stands for a page: the system's own where it has one.
pub fn icon(page: Page, side: f32) -> El {
    let path = match page {
        Page::Overview => concat!(types!(), "com.apple.imac-g4-17.icns"),
        Page::Cpu => concat!(types!(), "com.apple.powermac-g4-graphite.icns"),
        Page::Gpu => concat!(types!(), "com.apple.cinema-display.icns"),
        Page::Network => concat!(types!(), "GenericNetworkIcon.icns"),
        Page::Disk => "/System/Library/Extensions/IOStorageFamily.kext/Contents/Resources/Internal.icns",
        Page::Recorder => concat!(types!(), "Clock.icns"),
        Page::Servers => "",
        Page::General => concat!(types!(), "General.icns"),
        Page::Memory | Page::Sensors | Page::Battery | Page::MenuBar => "",
    };
    if let Some(picture) = Some(path).filter(|p| !p.is_empty()).and_then(|path| icons::system(path, side)) {
        return picture;
    }
    let drawn = match page {
        Page::Memory => memory_art,
        Page::Sensors => heat_art,
        Page::Battery => battery_art,
        Page::Servers => servers_art,
        Page::MenuBar => menu_bar_art,
        _ => return icons::symbol(page.symbol(), side * 0.75, hex(0x3d5a8c)),
    };
    el().key("drawn").size(side, side).a11y_hidden().shape(drawn(side / 32.0))
}

/// A stick of memory. These four are drawn on a square of 32, `k` times the size.
fn memory_art(k: f32) -> Shape {
    let at = |[x, y, w, h]: [f32; 4]| [x * k, y * k, w * k, h * k];
    let mut shape = Shape::new()
        .rounded_rect(at([1.0, 11.0, 30.0, 14.0]), k, Color::BLACK.alpha(0.25))
        .rounded_rect(at([1.0, 9.0, 30.0, 14.0]), k, hex(0x1d5c2c))
        .rounded_rect_gradient(at([1.5, 9.5, 29.0, 13.0]), k * 0.6, down(at([0.0, 9.5, 0.0, 13.0]), &[(0.0, hex(0x7cc98a)), (0.12, hex(0x3f9a55)), (1.0, hex(0x24703a))]));
    for i in 0..5 {
        let x = 3.2 + 5.3 * i as f32;
        shape = shape.rect(at([x, 11.5, 4.3, 6.5]), hex(0x111111)).rect_gradient(at([x + 0.3, 11.8, 3.7, 5.9]), down(at([0.0, 11.8, 0.0, 5.9]), &[(0.0, hex(0x7a7a7a)), (0.35, hex(0x3a3a3a)), (1.0, hex(0x1c1c1c))]));
    }
    (0..14).filter(|i| *i != 6).fold(shape, |shape, i| shape.rect_gradient(at([2.4 + 1.98 * i as f32, 19.7, 1.3, 3.3]), down(at([0.0, 19.7, 0.0, 3.3]), &[(0.0, hex(0xfff0a8)), (1.0, hex(0xc99a2e))])))
}

/// A glass thermometer.
fn heat_art(k: f32) -> Shape {
    let at = |[x, y, w, h]: [f32; 4]| [x * k, y * k, w * k, h * k];
    let glass = |rect: [f32; 4]| ShapeGradient::linear([rect[0], 0.0], [rect[0] + rect[2], 0.0], [(0.0, hex(0xd4dbe2)), (0.3, Color::WHITE), (1.0, hex(0xaeb8c2))]);
    let red = |rect: [f32; 4]| ShapeGradient::linear([rect[0], 0.0], [rect[0] + rect[2], 0.0], [(0.0, hex(0xd2281c)), (0.35, hex(0xff8a78)), (1.0, hex(0xa31208))]);
    let (tube, bulb) = (at([12.0, 1.5, 8.0, 22.0]), at([9.5, 18.0, 13.0, 13.0]));
    let (hot, pool) = (at([14.6, 9.0, 2.8, 14.0]), at([11.5, 20.0, 9.0, 9.0]));
    let rim = hex(0x68747f);
    let inner = 0.8 * k;
    let shape = Shape::new()
        .rounded_rect(tube, 4.0 * k, rim)
        .rounded_rect(bulb, 6.5 * k, rim)
        .rounded_rect_gradient(inset(tube, inner), 3.2 * k, glass(tube))
        .rounded_rect_gradient(inset(bulb, inner), 5.7 * k, glass(bulb))
        .rounded_rect_gradient(hot, 1.4 * k, red(hot))
        .rounded_rect_gradient(pool, 4.5 * k, red(pool))
        .rounded_rect(at([13.2, 21.4, 3.0, 2.2]), 1.1 * k, Color::WHITE.alpha(0.75));
    (0..4).fold(shape, |shape, i| shape.rect(at([20.8, 6.0 + 3.6 * i as f32, 3.4, 0.9]), rim))
}

fn battery_art(k: f32) -> Shape {
    let at = |[x, y, w, h]: [f32; 4]| [x * k, y * k, w * k, h * k];
    let (case, full) = (at([2.0, 9.0, 26.0, 14.0]), at([4.0, 11.0, 17.0, 10.0]));
    Shape::new()
        .rounded_rect(at([27.0, 13.0, 3.5, 6.0]), 1.2 * k, hex(0x7c8288))
        .rounded_rect(case, 2.5 * k, hex(0x5e666e))
        .rounded_rect_gradient(inset(case, k), 1.6 * k, down(case, &[(0.0, Color::WHITE), (0.5, hex(0xd4d9de)), (0.52, hex(0xbfc6cd)), (1.0, hex(0xeef2f5))]))
        .rounded_rect_gradient(full, k, gel(full, hex(0x46b52e)))
}

/// A brushed-metal Xserve rack for the Servers page.
fn servers_art(k: f32) -> Shape {
    let at = |[x, y, w, h]: [f32; 4]| [x * k, y * k, w * k, h * k];
    let mut shape = Shape::new();
    for (idx, y) in [4.0f32, 13.0, 22.0].into_iter().enumerate() {
        let unit = at([3.0, y, 26.0, 7.0]);
        let light = if idx == 1 { hex(0x3875d7) } else { hex(0x46b52e) };
        shape = shape
            .rounded_rect(at([3.0, y + 1.0, 26.0, 7.0]), 1.4 * k, Color::BLACK.alpha(0.25))
            .rounded_rect(unit, 1.4 * k, hex(0x5c646d))
            .rounded_rect_gradient(inset(unit, 0.8 * k), 0.9 * k, down(unit, &[(0.0, Color::WHITE), (0.5, hex(0xd4d9de)), (1.0, hex(0xb6bec6))]))
            .rounded_rect(at([6.0, y + 2.3, 2.4, 2.4]), 1.2 * k, light)
            .rect(at([11.0, y + 2.7, 15.0, 1.6]), hex(0x5a626a));
    }
    shape
}

/// A screen with a menu let down from its bar.
fn menu_bar_art(k: f32) -> Shape {
    let at = |[x, y, w, h]: [f32; 4]| [x * k, y * k, w * k, h * k];
    let screen = at([2.0, 4.0, 28.0, 23.0]);
    let mut shape = Shape::new()
        .rounded_rect(at([2.0, 5.5, 28.0, 23.0]), 1.5 * k, Color::BLACK.alpha(0.25))
        .rounded_rect(screen, 1.5 * k, hex(0x4a5563))
        .rect_gradient(inset(screen, k), ShapeGradient::vertical(hex(0x9cc6ee), hex(0x2c62b4)))
        .rect_gradient(at([3.0, 5.0, 26.0, 4.6]), ShapeGradient::vertical(Color::WHITE, hex(0xdadada)))
        .rect(at([13.0, 5.0, 8.0, 4.6]), hex(0x3875d7))
        .rect(at([12.6, 9.6, 14.6, 13.0]), hex(0x7e8894))
        .rect(at([13.0, 9.6, 13.8, 12.6]), hex(0xf7f7f7))
        .rect(at([13.0, 12.8, 13.8, 3.0]), hex(0x3875d7));
    for x in [5.0, 8.6, 15.0] {
        shape = shape.rect(at([x, 6.7, 2.6, 1.1]), if x > 14.0 { Color::WHITE } else { hex(0x222222) });
    }
    for (y, ink) in [(10.7, 0x555555), (13.8, 0xffffff), (17.0, 0x555555), (19.8, 0x555555)] {
        shape = shape.rect(at([15.0, y, 9.0, 1.0]), hex(ink));
    }
    shape
}

/// A row of tabs that overlaps the top of the box under it, as a tab view's does.
pub fn tab_view(tabs: El, inside: El) -> El {
    let body = inside.w_full().px(20.0).pt(24.0).pb(14.0).shape_with(|[w, h], _| box_face([0.0, 0.0, w, h]));
    col().key("tab-view").w_full().pt(11.0).child(body).child(row().key("tab-row").w_full().absolute(0.0, 0.0).justify_center().child(tabs))
}

/// A group box's surface: the metal a shade darker, ruled round, with light caught under it.
fn box_face(rect: [f32; 4]) -> Shape {
    let [x, y, w, h] = rect;
    let round = |shape: Shape, [x, y, w, h]: [f32; 4], color| {
        let (r, right, foot) = (4.5, x + w, y + h);
        let outline = format!(
            "M{} {y}H{}A{r} {r} 0 0 1 {right} {}V{}A{r} {r} 0 0 1 {} {foot}H{}A{r} {r} 0 0 1 {x} {}V{}A{r} {r} 0 0 1 {} {y}Z",
            x + r, right - r, y + r, foot - r, right - r, x + r, foot - r, y + r, x + r,
        );
        shape.stroke_svg(&outline, 1.0, rune::LineCap::Butt, color)
    };
    let shape = Shape::new().rounded_rect(inset(rect, 1.0), 4.0, Color::BLACK.alpha(0.05));
    round(round(shape, [x + 0.5, y + 1.5, w - 1.0, h - 1.0], Color::WHITE.alpha(0.5)), [x + 0.5, y + 0.5, w - 1.0, h - 1.0], Color::BLACK.alpha(0.3))
}

/// A button that opens a menu of `options`, with arrows both ways at its end. `pick` gets the place of the one picked.
pub fn popup(skin: &Skin, key: &'static str, label: &str, options: Vec<String>, chosen: usize, wide: f32, pick: impl Fn(&mut Ui, usize, &mut Tx) + Clone + 'static) -> El {
    let shown = options.get(chosen).cloned().unwrap_or_default();
    dent(row().key(key), [4.0; 4], DENT)
        .role("button")
        .label(format!("{label}: {shown}"))
        .focusable(true)
        .size(wide, 22.0)
        .pl(9.0)
        .pr(22.0)
        .center_y()
        .radius(4.0)
        .shape_with(|[w, h], _| {
            let mut shape = plate(Shape::new(), [0.0, 0.0, w, h], [4.0; 4]);
            let middle = w - 10.5;
            for [peak, foot] in [[5.5, 9.0], [16.5, 13.0]] {
                shape = shape.fill(vec![[middle, peak], [middle + 3.0, foot], [middle - 3.0, foot]], hex(0x1a1a1a));
            }
            shape
        })
        .child(text(shown).key("shown").truncate().font(skin.font(13.0, 400.0)).color(Color::BLACK).a11y_hidden())
        .on_press(move |_: &mut Ui, tx: &mut Tx| {
            let items = options.iter().enumerate().map(|(at, name)| (at.to_string(), name.clone()));
            let pick = pick.clone();
            tx.popup_menu(PopupMenu::picker(items, &chosen.to_string()), key, move |ui: &mut Ui, picked, tx| {
                if let Some(at) = picked.and_then(|id| id.parse().ok()) {
                    pick(ui, at, tx);
                }
            });
        })
}

/// The width of a scroll bar.
const BAR: f32 = 15.0;
/// The length its two arrows take, both at the bottom.
const ARROWS: f32 = 34.0;

/// Where a scroll bar's thumb is, as its top and its length, on a bar `h` long.
fn thumb([offset, max, view]: [f32; 3], h: f32) -> [f32; 2] {
    let track = (h - ARROWS).max(1.0);
    let long = (track * view / (view + max)).max(26.0).min(track);
    [(track - long) * (offset / max.max(1.0)).clamp(0.0, 1.0), long]
}

/// How far a list has scrolled, and the room its bar takes, if it has one.
pub fn scrolling(ui: &Ui, key: &str) -> [f32; 2] {
    let [offset, max, _] = ui.scrolls.get(key).copied().unwrap_or_default();
    [offset, if max > 0.5 { BAR } else { 0.0 }]
}

/// Content that scrolls, beside a bar of blue gel when there is more than fits. A bar that is not
/// in a pane already is `let_in` to the metal in one of its own.
pub fn scrolled(ui: &Ui, key: &'static str, let_in: bool, inside: El) -> El {
    let at = ui.scrolls.get(key).copied().unwrap_or_default();
    let view = col()
        .key(key)
        .h_full()
        .grow(1.0)
        .flex_basis(0.0)
        .min_w(0.0)
        .scroll(ScrollSpec::default())
        .on_scroll_offset_state(move |ui: &mut Ui, at, _| _ = ui.scrolls.insert(key, [at.offset[1], at.max[1], at.viewport[1]]))
        .child(inside);
    let bar = (at[1] > 0.5).then(|| {
        let bar = el().key("bar").w(BAR).h_full().a11y_hidden().shape_with(move |size, _| scroll_bar(size, thumb(at, size[1]))).on_drag(move |ui: &mut Ui, drag, tx| {
            let at = ui.scrolls.get(key).copied().unwrap_or_default();
            let ([top, long], track) = (thumb(at, drag.h), drag.h - ARROWS);
            let to = match drag.phase {
                Phase::Down if drag.y > track => {
                    drag.data = -1.0;
                    at[0] + if drag.y > track + ARROWS / 2.0 { 54.0 } else { -54.0 }
                }
                Phase::Down => {
                    // Off the thumb, it comes to the pointer.
                    drag.data = if (top..top + long).contains(&drag.y) { drag.y - top } else { long / 2.0 };
                    (drag.y - drag.data) * at[1] / (track - long).max(1.0)
                }
                Phase::Move if drag.data >= 0.0 => (drag.y - drag.data) * at[1] / (track - long).max(1.0),
                _ => return,
            };
            tx.scroll_to_instant(key, 0.0, to.clamp(0.0, at[1]));
        });
        if let_in { el().key("bar-pane").h_full().padding(1.0).ml(6.0).shape_with(|[w, h], _| well(Shape::new(), [0.0, 0.0, w, h])).child(bar) } else { bar }
    });
    row().key("scrolled").w_full().grow(1.0).flex_basis(0.0).min_h(0.0).child(view).children(bar)
}

fn across([x, _, w, _]: [f32; 4], stops: &[(f32, Color)]) -> ShapeGradient { ShapeGradient::linear([x, 0.0], [x + w, 0.0], stops) }

fn scroll_bar([w, h]: [f32; 2], [top, long]: [f32; 2]) -> Shape {
    let track = h - ARROWS;
    let whole = [0.0, 0.0, w, h];
    let shape = Shape::new()
        .rect_gradient(whole, across(whole, &[(0.0, hex(0xb8b8b8)), (0.15, hex(0xe2e2e2)), (0.5, hex(0xfafafa)), (1.0, hex(0xe8e8e8))]))
        .rect([0.0, 0.0, 1.0, h], hex(0xa2a2a2))
        .rect([1.0, track, w - 1.0, ARROWS], hex(0xb4b4b4));
    let pill = [2.0, top + 1.0, w - 3.0, long - 2.0];
    let glass = inset(pill, 1.0);
    let mut shape = shape
        .rounded_rect_gradient(pill, 6.0, across(pill, &[(0.0, hex(0x0f3f9c)), (1.0, hex(0x2f6fc4))]))
        .rounded_rect_gradient(glass, 5.0, across(glass, &[(0.0, hex(0x4a93e6)), (0.22, hex(0xc4e2fb)), (0.4, hex(0x8fc2f5)), (0.52, hex(0x4f97ea)), (0.8, hex(0x79c0fa)), (1.0, hex(0xb9eaff))]));
    for (i, way) in [(0.0, -1.0), (1.0, 1.0)] {
        let y = track + 1.0 + i * (ARROWS / 2.0);
        let face = [1.0, y, w - 1.0, ARROWS / 2.0 - 1.0];
        let (x, middle) = (w / 2.0 + 0.5, y + 8.0);
        shape = shape.rect_gradient(face, across(face, &[(0.0, hex(0xf2f2f2)), (0.5, Color::WHITE), (1.0, hex(0xdedede))])).fill(vec![[x, middle + 3.0 * way], [x + 3.5, middle - 2.5 * way], [x - 3.5, middle - 2.5 * way]], hex(0x333333));
    }
    shape
}

/// Rows in alternating colours all the way down, whether or not there is one to show, with lines
/// between the columns, whose widths from the right are `columns`. A row is `tall` points high, and the rows have scrolled
/// up by `gone`.
pub fn striped(shape: Shape, [w, h]: [f32; 2], tall: f32, gone: f32, columns: &[f32]) -> Shape {
    let gone = gone.max(0.0) % (2.0 * tall);
    let rows = ((h + gone) / tall).ceil() as usize;
    let shape = (0..rows).filter(|i| i % 2 == 1).fold(shape.rect([0.0, 0.0, w, h], Color::WHITE), |shape, i| {
        let top = tall * i as f32 - gone;
        let (y, foot) = (top.max(0.0), (top + tall).min(h));
        shape.rect([0.0, y, w, (foot - y).max(0.0)], hex(0xedf3fe))
    });
    let mut x = w;
    columns.iter().fold(shape, |shape, wide| {
        x -= wide;
        shape.rect([x - 1.0, 0.0, 1.0, h], hex(0xd9d9d9))
    })
}

/// A row of a list.
pub const ROW: f32 = 18.0;

/// What a chosen row is filled with. Its words are white.
pub const CHOSEN: u32 = 0x3875d7;

/// One of the pair of small buttons under a list: a plus, then a minus.
pub fn square(key: &'static str, label: &str, plus: bool) -> El {
    let corners = if plus { [4.0, 0.0, 0.0, 4.0] } else { [0.0, 4.0, 4.0, 0.0] };
    dent(el().key(key), corners, DENT).role("button").label(label.to_owned()).focusable(true).size(23.0, 20.0).shape_with(move |[w, h], _| {
        let (x, y, ink) = (w / 2.0, h / 2.0, hex(0x333333));
        let shape = plate(Shape::new(), [0.0, 0.0, w, h], corners).rect([x - 4.0, y - 1.0, 8.0, 2.0], ink);
        if plus { shape.rect([x - 1.0, y - 4.0, 2.0, 8.0], ink) } else { shape }
    })
}

/// The top of a list's column.
pub fn head(skin: &Skin, name: &str, sorted: bool) -> El {
    let words = text(name.to_owned()).key("words").truncate().font(skin.body()).color(Color::BLACK);
    row().key(name.to_owned()).h(17.0).px(8.0).center_y().child(words).shape_with(move |size, _| heading(Shape::new(), size, sorted))
}

/// Shares of a whole as slices of a disc. What is left over is pale.
pub fn pie(size: f32, parts: Vec<(f32, Color)>) -> El {
    el().key("pie").size(size, size).a11y_hidden().shape_with(move |[w, h], _| {
        let (middle, r) = ([w / 2.0, h / 2.0], w / 2.0 - 1.0);
        let mut from = 0.0_f32;
        let shape = Shape::new().rounded_rect([0.0, 0.0, w, h], w / 2.0, hex(0x6a6a6a)).rounded_rect([1.0, 1.0, w - 2.0, h - 2.0], r, hex(0xf4f4f4));
        let shape = parts.iter().fold(shape, |shape, &(share, color)| {
            let to = (from + share).min(1.0);
            // In halves, as a slice past half a turn is no simple outline.
            let half = (from + to) / 2.0;
            let shape = [(from, half + 0.002), (half, to)].into_iter().fold(shape, |shape, (a, b)| {
                let mut points = arc(middle, r, (a - 0.25) * TAU, (b - 0.25) * TAU);
                points.push(middle);
                shape.fill(points, color)
            });
            from = to;
            shape
        });
        shape.rounded_rect_gradient([w * 0.14, h * 0.05, w * 0.72, h * 0.42], h * 0.21, ShapeGradient::vertical(Color::WHITE.alpha(0.4), Color::WHITE.alpha(0.0)))
    })
}

/// What hangs from the menu bar: a menu, square where it meets it.
pub fn menu(inside: El) -> El {
    inside.py(4.0).radius(CORNER).shadow(5.0, 18.0, Color::BLACK.alpha(0.4)).shape_with(|[w, h], _| {
        let round = |by: f32| [0.0, 0.0, CORNER - by, CORNER - by];
        let shape = Shape::new().rounded_rect_corners([0.0, 0.0, w, h], round(0.0), hex(0xb4b4b4)).rounded_rect_corners([0.5, 0.0, w - 1.0, h - 0.5], round(0.5), hex(0xfafafa));
        pinstripes(shape, [0.5, 0.0, w - 1.0, h - CORNER], hex(0xfafafa), hex(0xf5f5f5))
    })
}

/// The menu bar: white, with the faintest stripes, and a shadow under it.
pub fn menu_bar([w, h]: [f32; 2]) -> Shape {
    pinstripes(Shape::new().rect([0.0, 0.0, w, h], hex(0x8e8e8e)), [1.0, 1.0, w - 2.0, h - 2.0], Color::WHITE, hex(0xf2f2f2))
}

/// The line between a menu's groups.
pub fn menu_line(key: &'static str) -> El {
    el().key(key).w_full().h(12.0).shape_with(|[w, _], _| Shape::new().rect([1.0, 5.0, w - 2.0, 1.0], hex(0xd6d6d6)))
}

/// The window in miniature, for choosing a theme by its looks.
pub fn thumbnail([w, h]: [f32; 2], line: &[f32]) -> Shape {
    let whole = [0.0, 0.0, w, h];
    let mut shape = Shape::new().rect_gradient(whole, across(whole, &[(0.0, hex(0xb9b9b9)), (0.5, hex(0xdedede)), (1.0, hex(0xb9b9b9))]));
    // Brushed, a line in every three.
    for y in (0..h as usize).step_by(3) {
        shape = shape.rect([0.0, y as f32, w, 1.0], Color::BLACK.alpha(if y % 2 == 0 { 0.05 } else { 0.02 }));
    }
    shape = shape.rect([0.0, 0.0, w, 1.0], hex(0xf8f8f8)).rounded_rect([w / 2.0 - 12.0, 4.5, 24.0, 3.0], 1.5, hex(0x333333));
    for (i, [dark, glow]) in [[0xc34a43, 0xf9b5aa], [0xe89e28, 0xfdfd91], [0x75b12d, 0xdbfd95]].into_iter().enumerate() {
        let at = [4.0 + 9.0 * i as f32, 2.5, 7.0, 7.0];
        shape = shape.rounded_rect(at, 3.5, hex(dark).mix(Color::BLACK, 0.6)).rounded_rect_gradient(inset(at, 1.0), 2.5, ShapeGradient::vertical(hex(dark), hex(glow)));
    }
    let pane = |shape: Shape, rect: [f32; 4]| shape.rect(rect, hex(0x6e6e6e)).rect(inset(rect, 1.0), Color::WHITE);
    let (side, table) = ([4.0, 13.0, 34.0, h - 22.0], [42.0, 13.0, w - 46.0, 52.0]);
    shape = pane(pane(shape, side), table).rect_gradient([5.0, 14.0, 32.0, 10.0], ShapeGradient::vertical(hex(0x409ae3), hex(0x005fcd)));
    for (i, color) in [0x3f7fd0, 0xa9b1ba, 0x2f8a48, 0xd2382a, 0x2b63b8, 0x8d949c].into_iter().enumerate() {
        let y = 16.0 + 10.0 * i as f32;
        let at = [8.0, y, 6.0, 6.0];
        shape = shape.rounded_rect_gradient(at, 1.5, gel(at, hex(color))).rect([17.0, y + 2.0, 15.0, 2.0], if i == 0 { Color::WHITE } else { hex(0x555555) });
    }
    let (head, sorted) = ([43.0, 14.0, w - 48.0, 6.0], [w - 38.0, 14.0, 16.0, 6.0]);
    shape = shape.rect_gradient(head, white_gel(head)).rect_gradient(sorted, blue_gel(sorted));
    for i in 0..6 {
        let y = 20.0 + 7.0 * i as f32;
        if i % 2 == 1 {
            shape = shape.rect([43.0, y, w - 48.0, 7.0], hex(0xdfe9fb));
        }
        if i < 4 {
            shape = shape.rect([47.0, y + 3.0, 30.0 - 5.0 * (i % 3) as f32, 2.0], hex(0x555555)).rect([w - 34.0, y + 3.0, 9.0, 2.0], hex(0x555555));
        }
    }
    let tabs = [(w + 38.0) / 2.0 - 26.0, 68.0, 52.0, 8.0];
    shape = shape.rounded_rect(tabs, 2.5, hex(0x6c6c6c)).rounded_rect_gradient(inset(tabs, 1.0), 1.5, polished(tabs, false)).rect_gradient([tabs[0] + 1.0, 69.0, 13.0, 6.0], polished([0.0, 69.0, 0.0, 6.0], true));
    for (i, ink) in [0x1a8f1a, 0xb3261e, 0x333333].into_iter().enumerate() {
        shape = shape.rect([46.0, 82.0 + 5.0 * i as f32, 14.0, 2.0], hex(0x333333)).rect([63.0, 82.0 + 5.0 * i as f32, 8.0, 2.0], hex(ink));
    }
    shape = shape.rect([w - 62.0, 80.0, 58.0, 17.0], hex(0x6e6e6e)).rect([w - 61.0, 81.0, 56.0, 15.0], Color::BLACK);
    for column in 0..13 {
        let blocks = (line[column % line.len()] * 4.0).round().max(1.0) as usize;
        for block in 0..blocks {
            shape = shape.rect([w - 59.0 + 4.0 * column as f32, 93.0 - 3.0 * block as f32, 3.0, 2.0], hex(INKS[usize::from(block == 0)]));
        }
    }
    shape.rect([0.0, h - 1.0, w, 1.0], hex(0x404040))
}
