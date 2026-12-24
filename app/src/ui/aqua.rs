//! What Mac OS X 10.4 drew: pinstripes, gel buttons, pop-up menus, scroll bars, tab views, Activity
//! Monitor's graph of small blocks, and the window frame itself. The colours were measured from its own windows.

use std::f32::consts::TAU;

use rune::{Color, El, Phase, PopupMenu, ScrollSpec, Shape, ShapeGradient, Tx, col, el, row, text};

use super::{Page, Ui, icons};
use super::charts::{arc, then};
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
    el().key("swatch").size(15.0, 15.0).a11y_hidden().shape(
        Shape::new().rect([0.0, 0.0, 15.0, 15.0], hex(0x8a8a8a)).rect([1.0, 1.0, 13.0, 13.0], Color::WHITE).rect([3.0, 3.0, 9.0, 9.0], color),
    )
}

/// A round-cornered box in the pinstripes, with its title over it.
pub fn group_box(key: &str, title: El, said: Option<El>, inside: El) -> El {
    let head = row().key("head").w_full().px(8.0).pb(5.0).center_y().gap(12.0).child(title).child(el().key("space").grow(1.0)).children(said);
    let inside = inside.padding(14.0).shape_with(|[w, h], _| box_face([0.0, 0.0, w, h]));
    col().key(format!("{key}-group")).w_full().child(head).child(inside)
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
        return shape.rect_gradient(face, blue).rect([0.0, h - 1.0, w, 1.0], hex(0x6693c0)).fill(vec![[7.0, 6.0], [14.0, 6.0], [10.5, 12.0]], hex(0x2f4d74));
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

/// Tiger's window. One not in use is paler, and its buttons lose their colour. The pill at the end
/// of the title bar puts the toolbar away.
pub fn window(ui: &Ui, skin: &Skin, title: &str, toolbar: Option<El>, inside: El) -> El {
    let live = skin.active;
    let lights = row()
        .key("lights")
        .hover_group_pointer()
        .absolute(8.0, 4.0)
        .gap(7.0)
        .child(light(Light::Close, live, |_, tx| tx.close_window()))
        .child(light(Light::Minimize, live, |_, tx| tx.minimize()))
        .child(light(Light::Zoom, live, |_, tx| tx.toggle_maximized()));
    let lozenge = toolbar.is_some().then(|| {
        let face = Shape::new()
            .rounded_rect([0.0, 1.0, 26.0, 11.0], 5.5, Color::WHITE.alpha(0.7))
            .rounded_rect([0.0, 0.0, 26.0, 11.0], 5.5, hex(if live { 0x5e5e5e } else { 0xa0a0a0 }))
            .rounded_rect_gradient([1.0, 1.0, 24.0, 9.0], 4.5, ShapeGradient::vertical(hex(0xc9c9c9), Color::WHITE));
        el().key("lozenge")
            .role("button")
            .label("Show or hide the toolbar")
            .size(26.0, 11.0)
            .radius(5.5)
            .pin(None, Some(5.0), Some(8.0), None)
            .shape(face)
            .press(Color::BLACK.alpha(0.3))
            .on_press(|ui: &mut Ui, _: &mut Tx| ui.toolbar_hidden = !ui.toolbar_hidden)
    });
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
        .child(lights)
        .children(lozenge);
    let content = inside.w_full().grow(1.0).min_h(0.0).shape_with(|[w, h], _| {
        // The hairline keeps the window's edge clear of a white one behind it.
        let edge = Color::BLACK.alpha(0.28);
        pinstripes(Shape::new(), [0.0, 0.0, w, h], hex(0xf0f0f0), hex(0xececec)).rect([0.0, 0.0, 0.5, h], edge).rect([w - 0.5, 0.0, 0.5, h], edge).rect([0.0, h - 0.5, w, 0.5], edge)
    });
    let grip = el().key("grip").size(15.0, 15.0).pin(None, None, Some(1.0), Some(1.0)).a11y_hidden().shape([3.0, 7.0, 11.0].into_iter().fold(Shape::new(), |shape, at| {
        shape.stroke(vec![[at, 14.0], [14.0, at]], 1.0, hex(0x8a8a8a)).stroke(vec![[at + 1.0, 14.0], [14.0, at + 1.0]], 1.0, Color::WHITE)
    }));
    let toolbar = toolbar.filter(|_| !ui.toolbar_hidden);
    col().key("window").w_full().h_full().child(bar).children(toolbar).child(content).child(grip).children(resize_edges())
}

/// The strip under the title bar that holds the pages, in paler stripes.
pub fn toolbar(items: El) -> El {
    items.w_full().h(56.0).px(6.0).shape_with(|[w, h], _| pinstripes(Shape::new(), [0.0, 0.0, w, h], hex(0xf7f7f7), hex(0xf4f4f4)).rect([0.0, h - 1.0, w, 1.0], hex(0x9f9f9f)))
}

/// Behind the toolbar's chosen item.
pub fn pressed_in(shape: Shape, [w, h]: [f32; 2]) -> Shape {
    let side = ShapeGradient::vertical(hex(0xc8c8c8), hex(0x9a9a9a));
    pinstripes(shape, [0.0, 0.0, w, h - 1.0], hex(0xdddddd), hex(0xdadada)).rect_gradient([0.0, 0.0, 1.0, h - 1.0], side.clone()).rect_gradient([w - 1.0, 0.0, 1.0, h - 1.0], side)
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
    let body = inside.w_full().px(20.0).pt(22.0).pb(14.0).shape_with(|[w, h], _| box_face([0.0, 0.0, w, h]));
    col().key("tab-view").w_full().pt(11.0).child(body).child(row().key("tab-row").w_full().absolute(0.0, 0.0).justify_center().child(tabs))
}

/// A group box's surface.
fn box_face([x, y, w, h]: [f32; 4]) -> Shape {
    let shape = Shape::new().rounded_rect_gradient([x, y, w, h], 5.0, down([x, y, w, 8.0], &[(0.0, hex(0x9b9b9b)), (1.0, hex(0xc8c8c8))]));
    pinstripes(shape.rounded_rect([x + 1.0, y + 1.0, w - 2.0, h - 2.0], 4.0, hex(0xe8e8e8)), [x + 1.0, y + 5.0, w - 2.0, h - 10.0], hex(0xe8e8e8), hex(0xe4e4e4))
}

/// A button that opens a menu of `options`, tipped in blue. `pick` gets the place of the one picked.
pub fn popup(skin: &Skin, key: &'static str, label: &str, options: Vec<String>, chosen: usize, wide: f32, pick: impl Fn(&mut Ui, usize, &mut Tx) + Clone + 'static) -> El {
    let shown = options.get(chosen).cloned().unwrap_or_default();
    row()
        .key(key)
        .role("button")
        .label(format!("{label}: {shown}"))
        .focusable(true)
        .size(wide, 21.0)
        .pl(9.0)
        .pr(24.0)
        .center_y()
        .radius(4.0)
        .press(Color::BLACK.alpha(0.18))
        .shape_with(|[w, h], _| {
            let (face, tip) = (inset([0.0, 0.0, w, h], 1.0), [w - 20.0, 1.0, 19.0, h - 2.0]);
            let round = [0.0, 3.0, 3.0, 0.0];
            let mut shape = Shape::new()
                .rounded_rect([0.0, 1.0, w, h], 4.0, Color::BLACK.alpha(0.16))
                .rounded_rect_gradient([0.0, 0.0, w, h], 4.0, ShapeGradient::vertical(hex(0x858585), hex(0x616161)))
                .rounded_rect_gradient(face, 3.0, white_gel(face))
                .rounded_rect_corners([w - 20.0, 0.0, 20.0, h], [0.0, 4.0, 4.0, 0.0], hex(0x2a3f8f))
                .rounded_rect_corners_gradient(tip, round, blue_gel(tip));
            let middle = w - 10.5;
            for [peak, foot] in [[5.0, 8.5], [15.5, 12.0]] {
                shape = shape.fill(vec![[middle, peak], [middle + 3.0, foot], [middle - 3.0, foot]], Color::BLACK);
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

/// Content that scrolls, beside a bar of blue gel when there is more than fits.
pub fn scrolled(ui: &Ui, key: &'static str, inside: El) -> El {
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
    // A page's bar stops short of the window's grip.
    let foot = if key == "processes" { 0.0 } else { 15.0 };
    let bar = (at[1] > 0.5).then(|| {
        el().key("bar").w(BAR).mb(foot).a11y_hidden().shape_with(move |size, _| scroll_bar(size, thumb(at, size[1]))).on_drag(move |ui: &mut Ui, drag, tx| {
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
        })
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

/// The small square button under a list, with a plus or a minus on it.
pub fn square(key: &'static str, label: &str, plus: bool) -> El {
    el().key(key).role("button").label(label.to_owned()).focusable(true).size(23.0, 20.0).press(Color::BLACK.alpha(0.18)).shape_with(move |[w, h], _| {
        let face = inset([0.0, 0.0, w, h], 1.0);
        let (x, y, ink) = (w / 2.0, h / 2.0, hex(0x333333));
        let shape = Shape::new().rect([0.0, 0.0, w, h], hex(0x8e8e8e)).rect_gradient(face, white_gel(face)).rect([x - 4.0, y - 1.0, 8.0, 2.0], ink);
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
    let mut shape = pinstripes(Shape::new(), [0.0, 0.0, w, h], hex(0xf0f0f0), hex(0xe8e8e8))
        .rect_gradient([0.0, 0.0, w, 12.0], ShapeGradient::vertical(hex(0xe8e8e8), hex(0xcacaca)))
        .rect([0.0, 12.0, w, 1.0], hex(0x8c8c8c))
        .rect([0.0, 13.0, w, 18.0], hex(0xf7f7f7))
        .rect([0.0, 31.0, w, 1.0], hex(0x9f9f9f))
        .rect([4.0, 13.0, 16.0, 18.0], hex(0xdadada))
        .rounded_rect([w / 2.0 - 12.0, 4.5, 24.0, 3.0], 1.5, hex(0x444444));
    for (i, [dark, glow]) in [[0xc34a43, 0xf9b5aa], [0xe89e28, 0xfdfd91], [0x75b12d, 0xdbfd95]].into_iter().enumerate() {
        let at = [4.0 + 9.0 * i as f32, 2.5, 7.0, 7.0];
        shape = shape.rounded_rect(at, 3.5, hex(dark).mix(Color::BLACK, 0.6)).rounded_rect_gradient(inset(at, 1.0), 2.5, ShapeGradient::vertical(hex(dark), hex(glow)));
    }
    for (i, color) in [0x3f7fd0, 0xa9b1ba, 0x2f8a48, 0xd2382a, 0x2b63b8, 0x8d949c].into_iter().enumerate() {
        let at = [8.0 + 18.0 * i as f32, 16.0, 8.0, 8.0];
        shape = shape.rounded_rect_gradient(at, 2.0, gel(at, hex(color))).rect([8.0 + 18.0 * i as f32, 26.5, 8.0, 1.5], hex(0x555555));
    }
    let table = [6.0, 37.0, w - 12.0, 36.0];
    shape = shape.rect(table, hex(0x8e8e8e)).rect(inset(table, 1.0), Color::WHITE);
    let (head, sorted) = ([7.0, 38.0, w - 14.0, 6.0], [w - 48.0, 38.0, 20.0, 6.0]);
    shape = shape.rect_gradient(head, white_gel(head)).rect_gradient(sorted, blue_gel(sorted));
    for i in 0..4 {
        let y = 44.0 + 7.0 * i as f32;
        if i % 2 == 1 {
            shape = shape.rect([7.0, y, w - 14.0, 7.0], hex(0xdfe9fb));
        }
        shape = shape.rect([11.0, y + 3.0, 34.0 - 5.0 * (i % 3) as f32, 2.0], hex(0x555555)).rect([w - 42.0, y + 3.0, 10.0, 2.0], hex(0x555555));
    }
    shape = shape.rounded_rect([6.0, 81.0, w - 12.0, h - 87.0], 4.0, hex(0xa8a8a8)).rounded_rect([7.0, 82.0, w - 14.0, h - 89.0], 3.0, hex(0xe4e4e4));
    let tabs = [w / 2.0 - 32.0, 77.5, 64.0, 8.0];
    shape = shape.rounded_rect(tabs, 2.5, hex(0x7c7c7c)).rounded_rect_gradient(inset(tabs, 1.0), 1.5, white_gel(tabs)).rect_gradient([tabs[0] + 1.0, 78.5, 15.0, 6.0], blue_gel([0.0, 78.5, 0.0, 6.0]));
    for (i, ink) in [0x1a8f1a, 0xb3261e, 0x555555].into_iter().enumerate() {
        shape = shape.rect([13.0, 90.0 + 5.0 * i as f32, 20.0, 2.0], hex(0x555555)).rect([37.0, 90.0 + 5.0 * i as f32, 9.0, 2.0], hex(ink));
    }
    shape = shape.rect([w - 72.0, 89.0, 60.0, 17.0], Color::BLACK);
    for column in 0..14 {
        let blocks = (line[column % line.len()] * 5.0).round().max(1.0) as usize;
        for block in 0..blocks {
            shape = shape.rect([w - 70.0 + 4.0 * column as f32, 103.0 - 3.0 * block as f32, 3.0, 2.0], hex(INKS[usize::from(block == 0)]));
        }
    }
    shape
}
