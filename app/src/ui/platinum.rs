//! What Mac OS 8 drew: bevels, group boxes, wells, cylinders, and the window frame itself.

use rune::{Anim, Color, Curve, Easing, El, ResizeEdge, Shape, ShapeGradient, Tx, col, el, row, text};

use super::Ui;
use super::skin::{Skin, hex};

/// The height of a title bar, and of a floating window's.
pub const TITLE: f32 = 22.0;
/// The frame's body on the other three sides.
pub const BODY: f32 = 6.0;

/// One-point edges inside a box: `lit` along the top and left, `shaded` along the bottom and right.
/// That way round the box looks raised; swapped, sunken.
pub fn bevel(shape: Shape, [x, y, w, h]: [f32; 4], lit: Color, shaded: Color) -> Shape {
    shape
        .rect([x, y, w, 1.0], lit)
        .rect([x, y, 1.0, h], lit)
        .rect([x, y + h - 1.0, w, 1.0], shaded)
        .rect([x + w - 1.0, y, 1.0, h], shaded)
}

/// A white field sunk into the grey, framed in black. Its content belongs two points in.
pub fn well(shape: Shape, [x, y, w, h]: [f32; 4]) -> Shape {
    bevel(shape, [x, y, w, h], hex(0x999999), Color::WHITE)
        .rect([x + 1.0, y + 1.0, w - 2.0, h - 2.0], Color::BLACK)
        .rect([x + 2.0, y + 2.0, w - 4.0, h - 4.0], Color::WHITE)
}

/// Content in a [`well`].
pub fn sunken(inside: El) -> El { inside.padding(2.0).shape_with(|[w, h], _| well(Shape::new(), [0.0, 0.0, w, h])) }

/// An etched box whose title breaks the line along its top.
pub fn group_box(skin: &Skin, title: Option<El>, inside: El) -> El {
    let face = skin.window;
    let inside = inside.px(12.0).pt(if title.is_some() { 18.0 } else { 12.0 }).pb(12.0).shape_with(move |[w, h], _| {
        // The line runs through the middle of the title's capitals.
        let (y, line) = (7.0, hex(0x888888));
        let lit = bevel(Shape::new(), [1.0, y + 1.0, w - 1.0, h - y - 1.0], Color::WHITE, Color::WHITE);
        bevel(lit, [0.0, y, w - 1.0, h - y - 1.0], line, line)
    });
    inside.children(title.map(|t| row().key("title-patch").absolute(9.0, 0.0).h(15.0).px(5.0).center_y().fill(face).child(t)))
}

/// The four tones of a lit cylinder: its edge, its highlight, its body and its shadow.
fn tones(color: Color) -> [Color; 4] {
    const LIT: [[u32; 4]; 5] = [
        [0x9999ff, 0xccccff, 0x6666cc, 0x333399],
        [0xff9933, 0xffcc99, 0xcc6600, 0x884400],
        [0x33bbbb, 0x99eeee, 0x118888, 0x005555],
        [0xaa66aa, 0xddaadd, 0x884488, 0x552255],
        [0xdd4444, 0xffaaaa, 0xb00000, 0x660000],
    ];
    let known = LIT.iter().find(|tones| hex(tones[2]) == color).map(|tones| tones.map(hex));
    known.unwrap_or_else(|| [color.mix(Color::WHITE, 0.3), color.mix(Color::WHITE, 0.65), color, color.mix(Color::BLACK, 0.4)])
}

/// A cylinder lying on its side, `h` tall, filling the trough from `x`.
fn cylinder(shape: Shape, [x, y, w, h]: [f32; 4], color: Color) -> Shape {
    let [edge, lit, base, dark] = tones(color);
    let at = |share: f32| (h * share).round();
    shape
        .rect([x, y, w, h], base)
        .rect([x, y, w, at(0.5)], edge)
        .rect([x, y + 1.0, w, at(0.28)], lit)
        .rect([x, y + h - at(0.22), w, at(0.22)], dark)
        .rect([x + w - 1.0, y, 1.0, h], Color::BLACK)
}

/// The progress bar: cylinders end to end in a grey trough.
pub fn trough(shape: Shape, [w, h]: [f32; 2], parts: &[(f32, Color)]) -> Shape {
    let shape = bevel(shape, [0.0, 0.0, w, h], hex(0xaaaaaa), Color::WHITE)
        .rect([1.0, 1.0, w - 2.0, h - 2.0], Color::BLACK)
        .rect_gradient([2.0, 2.0, w - 4.0, h - 4.0], ShapeGradient::vertical(hex(0x999999), hex(0xdddddd)));
    let mut x = 2.0;
    parts.iter().fold(shape, |shape, &(share, color)| {
        let wide = (share.clamp(0.0, 1.0) * (w - 4.0)).round().min(w - 2.0 - x);
        let left = x;
        x += wide.max(0.0);
        if wide < 2.0 { shape } else { cylinder(shape, [left, 2.0, wide, h - 4.0], color) }
    })
}

/// A column that fills upwards, lit from the left, in a white well.
pub fn column(shape: Shape, [w, h]: [f32; 2], share: f32, color: Color) -> Shape {
    let [edge, lit, base, dark] = tones(color);
    let tall = (share.clamp(0.0, 1.0) * (h - 4.0)).round();
    let shape = well(shape, [0.0, 0.0, w, h]);
    if tall < 1.0 {
        return shape;
    }
    let (y, wide) = (h - 2.0 - tall, w - 4.0);
    shape
        .rect([2.0, y, wide, tall], edge)
        .rect([3.0, y, (wide * 0.3).round(), tall], lit)
        .rect([2.0 + (wide * 0.65).round(), y, wide - (wide * 0.65).round(), tall], base)
        .rect([2.0, y, wide, 1.0], dark)
}

/// The old systems changed what was pressed at once, with no fade either way.
pub fn at_once(el: El) -> El { el.press_motion(Anim::INSTANT, Anim::INSTANT) }

/// Fills part of a press group with `rest`, and with `held` while the group is held.
pub fn turns(el: El, rest: Color, held: Color) -> El { at_once(el.a11y_hidden().fill(rest).group_press().press_fill(held)) }

/// Makes `el` go darker while it is held, for one drawn as a shape, which `press` has no effect on.
pub fn dent(el: El, corners: [f32; 4], by: f32) -> El { el.press_group().child(shade(corners, by)) }

/// The dark over what is held, in a press group.
pub fn shade(corners: [f32; 4], by: f32) -> El {
    turns(el().key("shade").absolute(0.0, 0.0).w_full().h_full().corners(corners), Color::TRANSPARENT, Color::BLACK.alpha(by))
}

/// The face of a button or a checkbox, inside its black outline: boxes on boxes, by their greys at
/// rest and while held. These are from Mac OS 8.1's own.
pub fn face(round: f32, rest: &[u32], held: &[u32]) -> El {
    let boxes = rest.iter().zip(held).enumerate().map(|(i, (&rest, &held))| {
        // Each is a dot further in than the last, by turns at the right and bottom and then the left and top.
        let (near, far) = ((i / 2) as f32, i.div_ceil(2) as f32);
        turns(el().key(format!("box{i}")).pin(Some(near), Some(near), Some(far), Some(far)), hex(rest), hex(held))
    });
    el().key("face").pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0)).clip_rounded(round).children(boxes)
}

/// Makes `body` a push button. The `chosen` one of a group is held in, and Return presses the `main` one.
pub fn push(body: El, chosen: bool, main: bool) -> El {
    let rest = if chosen { [0xc4c4c4, 0x7c7c7c, 0xb0b0b0, 0x8c8c8c, 0x9e9e9e] } else { [0x969696, 0xe7e7e7, 0xc0c0c0, 0xffffff, 0xe7e7e7] };
    at_once(body.press_group().press_color(Color::WHITE))
        .h(20.0)
        .px(12.0)
        .radius(3.0)
        .border(1.0, Color::BLACK)
        .shape_with(move |size, _| if main { default_ring(Shape::new(), size).rounded_rect([0.0, 0.0, size[0], size[1]], 3.0, Color::BLACK) } else { Shape::new() })
        .child(face(2.0, &rest, &[0xa5a5a5, 0x666666, 0x969696, 0x777777, 0x878787]))
}

/// The top of a list's column, darker where the rows are sorted by it.
pub fn list_head(skin: &Skin, name: &'static str, right: bool, sorted: bool) -> El {
    let cell = row().key(name).h_full().px(7.0).center_y().child(text(name).key("words").font(skin.small()).color(skin.text));
    let cell = if right { cell.justify_end() } else { cell };
    cell.fill(if sorted { hex(0xbbbbbb) } else { hex(0xdddddd) })
        .shape_with(|[w, h], _| bevel(Shape::new(), [0.0, 0.0, w - 1.0, h], Color::WHITE, hex(0xaaaaaa)).rect([w - 1.0, 0.0, 1.0, h], Color::BLACK))
}

/// The mark in a checkbox, and its shadow, as runs of dots from Mac OS 8.1's own.
pub fn tick() -> El {
    const TICK: [[f32; 3]; 10] = [[11.0, 1.0, 2.0], [10.0, 2.0, 1.0], [9.0, 3.0, 2.0], [8.0, 4.0, 2.0], [2.0, 5.0, 2.0], [7.0, 5.0, 2.0], [3.0, 6.0, 2.0], [6.0, 6.0, 2.0], [4.0, 7.0, 3.0], [5.0, 8.0, 1.0]];
    const SHADOW: [[f32; 3]; 6] = [[10.0, 4.0, 1.0], [9.0, 5.0, 2.0], [8.0, 6.0, 1.0], [7.0, 7.0, 1.0], [6.0, 8.0, 1.0], [5.0, 9.0, 1.0]];
    let dots = |shape, runs: &[[f32; 3]], ink| runs.iter().fold(shape, |shape: Shape, &[x, y, wide]| shape.rect([x, y, wide, 1.0], ink));
    el().key("tick").absolute(0.0, 0.0).size(13.0, 12.0).inert().a11y_hidden().shape(dots(dots(Shape::new(), &TICK, Color::BLACK), &SHADOW, Color::BLACK.alpha(0.35)))
}

/// The sign for something that opens in place, in a press group. It is blue while held, and turns
/// in the twelfth of a second that Mac OS 8.1 took.
pub fn triangle(open: bool) -> El {
    let wide = |y: u8| f32::from(y.min(8 - y) + 1);
    let outline = (0..9).fold(Shape::new(), |shape, y| shape.rect([2.0, f32::from(y), wide(y), 1.0], Color::BLACK));
    let inside = (2..7).map(|y| turns(el().key(format!("line{y}")).absolute(3.0, f32::from(y)).size(wide(y) - 2.0, 1.0), hex(0xccccff), hex(0x5454b3)));
    el().key("triangle")
        .size(9.0, 9.0)
        .a11y_hidden()
        .rotate(if open { std::f32::consts::FRAC_PI_2 } else { 0.0 })
        .rotate_motion(Curve::Tween { duration: 0.083, easing: Easing::Linear })
        .shape(outline)
        .children(inside)
}

/// The second outline of the button that Return would press.
fn default_ring(shape: Shape, [w, h]: [f32; 2]) -> Shape {
    shape
        .rounded_rect([-3.0, -3.0, w + 6.0, h + 6.0], 6.0, Color::BLACK)
        .rounded_rect([-2.0, -2.0, w + 4.0, h + 4.0], 5.0, hex(0x969696))
        .rounded_rect([-2.0, -2.0, w + 3.0, h + 3.0], 5.0, hex(0xe7e7e7))
        .rounded_rect([-1.0, -1.0, w + 2.0, h + 2.0], 4.0, hex(0xc0c0c0))
}

/// The ridges of a title bar in use.
fn ridges(key: &'static str, rows: usize) -> El {
    el().key(key).grow(1.0).h(rows as f32 * 2.0).shape_with(move |[w, _], _| {
        (0..rows).fold(Shape::new(), |shape, i| {
            let y = 2.0 * i as f32;
            shape.rect([0.0, y, w - 1.0, 1.0], Color::WHITE).rect([1.0, y + 1.0, w - 1.0, 1.0], hex(0x777777))
        })
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Gadget {
    Close,
    Zoom,
    Collapse,
}

fn gadget(kind: Gadget, side: f32, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let (key, label) = match kind {
        Gadget::Close => ("close", "Close"),
        Gadget::Zoom => ("zoom", "Zoom"),
        Gadget::Collapse => ("collapse", "Roll up"),
    };
    let ink = hex(0x222222);
    let face = Shape::new()
        .rect([0.0, 0.0, side, side], hex(0x777777))
        .rect([1.0, 1.0, side, side], Color::WHITE)
        .rect([1.0, 1.0, side - 1.0, side - 1.0], ink)
        .rect_gradient([2.0, 2.0, side - 3.0, side - 3.0], ShapeGradient::linear([2.0, 2.0], [side, side], [(0.0, hex(0x999999)), (1.0, hex(0xf2f2f2))]));
    let face = match kind {
        Gadget::Close => face,
        Gadget::Zoom => face.rect([2.0, 7.0, 6.0, 1.0], ink).rect([7.0, 2.0, 1.0, 6.0], ink),
        Gadget::Collapse => face.rect([2.0, 5.0, side - 3.0, 1.0], ink).rect([2.0, 8.0, side - 3.0, 1.0], ink),
    };
    dent(el().key(key), [0.0; 4], 0.27).role("button").label(label).size(side, side).shape(face).on_press(act)
}

/// A window's outline and body, all but what is in it.
fn body(shape: Shape, [w, h]: [f32; 2]) -> Shape {
    bevel(shape.rect([0.0, 0.0, w, h], Color::BLACK).rect([1.0, 1.0, w - 2.0, h - 2.0], hex(0xcccccc)), [1.0, 1.0, w - 2.0, h - 2.0], Color::WHITE, hex(0x999999))
}

/// Mac OS 8's window. Unused windows lose their ridges and boxes, and their title greys.
pub fn window(ui: &Ui, skin: &Skin, title: &str, inside: El) -> El {
    let live = skin.active;
    let name = text(title.to_owned()).key("name").font(skin.display(12.0, 400.0)).color(if live { Color::BLACK } else { hex(0x777777) });
    let mut bar = row()
        .key("title-bar")
        .w_full()
        .h(TITLE)
        .px(BODY)
        .center_y()
        .gap(6.0)
        .window_drag_only()
        .on_double_press(|ui: &mut Ui, tx: &mut Tx| ui.roll_up(tx));
    bar = if live {
        bar.child(gadget(Gadget::Close, 13.0, |_, tx| tx.close_window()))
            .child(ridges("left", 6))
            .child(name)
            .child(ridges("right", 6))
            .child(gadget(Gadget::Zoom, 13.0, |_, tx| tx.toggle_maximized()))
            .child(gadget(Gadget::Collapse, 13.0, |ui, tx| ui.roll_up(tx)))
    } else {
        bar.justify_center().child(name)
    };
    let frame = col().key("window").w_full().h_full().shape_with(|size, _| body(Shape::new(), size));
    if ui.rolled_up.is_some() {
        return frame.child(bar);
    }
    let content = col().key("content-frame").w_full().grow(1.0).min_h(0.0).px(BODY).pb(BODY).child(
        inside.w_full().grow(1.0).min_h(0.0).padding(1.0).fill(skin.window).border(1.0, Color::BLACK).shape_with(|[w, h], _| {
            Shape::new().rect([1.0, 1.0, w - 2.0, 1.0], Color::WHITE).rect([1.0, 1.0, 1.0, h - 2.0], Color::WHITE)
        }),
    );
    frame.child(bar).child(content).children(resize_edges())
}

/// A window with no system frame needs its own edges to pull on.
pub fn resize_edges() -> [El; 5] {
    let edge = |key: &'static str, side: ResizeEdge| el().key(key).window_resize(side);
    [
        edge("left-edge", ResizeEdge::West).w(4.0).pin(Some(0.0), Some(TITLE), None, Some(16.0)),
        edge("right-edge", ResizeEdge::East).w(4.0).pin(None, Some(TITLE), Some(0.0), Some(16.0)),
        edge("bottom-edge", ResizeEdge::South).h(4.0).pin(Some(16.0), None, Some(16.0), Some(0.0)),
        edge("left-corner", ResizeEdge::SouthWest).size(16.0, 6.0).pin(Some(0.0), None, None, Some(0.0)),
        edge("right-corner", ResizeEdge::SouthEast).size(16.0, 6.0).pin(None, None, Some(0.0), Some(0.0)),
    ]
}

/// A menu: a raised sheet with a hard shadow.
pub fn menu(inside: El) -> El {
    inside.px(2.0).py(4.0).shape_with(|[w, h], _| {
        let shadow = Shape::new().rect([3.0, h, w - 1.0, 2.0], Color::BLACK.alpha(0.45)).rect([w, 3.0, 2.0, h - 3.0], Color::BLACK.alpha(0.45));
        bevel(shadow.rect([0.0, 0.0, w, h], Color::BLACK).rect([1.0, 1.0, w - 2.0, h - 2.0], hex(0xdddddd)), [1.0, 1.0, w - 2.0, h - 2.0], Color::WHITE, hex(0x999999))
    })
}

/// A floating window, with the short title bar those had.
pub fn windoid(skin: &Skin, inside: El) -> El {
    let bar = row().key("title-bar").w_full().h(13.0).px(3.0).center_y().child(ridges("ridges", 4)).a11y_hidden();
    let content = inside.w_full().fill(skin.window).border(1.0, Color::BLACK).shape_with(|[w, h], _| {
        Shape::new().rect([1.0, 1.0, w - 2.0, 1.0], Color::WHITE).rect([1.0, 1.0, 1.0, h - 2.0], Color::WHITE)
    });
    col().key("windoid").w_full().px(4.0).pt(1.0).pb(4.0).shape_with(|size, _| body(Shape::new(), size)).child(bar).child(content)
}
