//! Surfaces and controls, in the shape each theme gives them.

use rune::{Color, El, Shape, Tx, col, el, row, text};

use super::Ui;
use super::skin::Skin;
use crate::config::Theme;

/// One-point edges inside a box: `lit` along the top and left, `shaded` along the bottom and right.
/// That way round the box looks raised; swapped, sunken.
pub fn bevel(shape: Shape, [x, y, w, h]: [f32; 4], lit: Color, shaded: Color) -> Shape {
    shape
        .rect([x, y, w, 1.0], lit)
        .rect([x, y, 1.0, h], lit)
        .rect([x, y + h - 1.0, w, 1.0], shaded)
        .rect([x + w - 1.0, y, 1.0, h], shaded)
}

/// Where a section's content goes: a card, a glass plate, an etched box or just a rule.
pub fn surface(skin: &Skin, block: El) -> El {
    match skin.theme {
        Theme::Native => block.padding(12.0).radius(skin.corner()).continuous_corners().fill(skin.card).border(0.5, skin.hairline),
        Theme::Glass => {
            let edge = Color::WHITE.alpha(if skin.dark { 0.1 } else { 0.6 });
            block.padding(14.0).radius(skin.corner()).continuous_corners().fill(skin.card).border(0.5, edge)
        }
        Theme::Classic => {
            let groove = skin.hairline;
            block.padding(10.0).shape_with(move |[w, h], _| {
                let lit = bevel(Shape::new(), [1.0, 1.0, w - 1.0, h - 1.0], Color::WHITE, Color::WHITE);
                bevel(lit, [0.0, 0.0, w - 1.0, h - 1.0], groove, groove)
            })
        }
        Theme::Mono => block.pt(10.0).pb(4.0).border_sides([1.0, 0.0, 0.0, 0.0], skin.hairline),
    }
}

/// A titled block of readings.
pub fn section(skin: &Skin, key: &'static str, title: &str, value: String, body: Vec<El>) -> El {
    let head = row()
        .key("head")
        .w_full()
        .center_y()
        .gap(8.0)
        .child(text(skin.say(title)).key("title").font(skin.strong()).color(if skin.is(Theme::Mono) { skin.dim } else { skin.text }))
        .child(el().key("space").grow(1.0))
        .child(text(value).key("value").font(skin.strong()).color(skin.text));
    surface(skin, col().key(key).role("group").label(title).w_full().gap(8.0).child(head).children(body))
}

pub fn pair(skin: &Skin, key: impl Into<String>, name: &str, value: String) -> El {
    keyed(skin, key, None, name, value)
}

/// A named value, with a swatch when it is also a mark's legend.
pub fn keyed(skin: &Skin, key: impl Into<String>, swatch: Option<Color>, name: &str, value: String) -> El {
    let mut line = row().key(key.into()).w_full().center_y().gap(6.0);
    if let Some(color) = swatch {
        let dot = el().key("swatch").size(8.0, 8.0).fill(color);
        line = line.child(match skin.theme {
            Theme::Native => dot.radius(2.5),
            Theme::Glass => dot.radius(4.0),
            Theme::Classic => dot.border(1.0, Color::BLACK),
            Theme::Mono => dot,
        });
    }
    line.child(text(skin.say(name)).key("name").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.dim))
        .child(text(value).key("value").font(skin.body()).color(skin.text))
}

pub fn note(skin: &Skin, key: &'static str, words: String) -> El {
    text(words).key(key).w_full().wrap().font(skin.small()).color(skin.dim)
}

/// The reading a section is about, large, with what it is made of beside it.
pub fn figure(skin: &Skin, value: String, caption: String) -> El {
    row()
        .key("figure")
        .w_full()
        .items_baseline()
        .gap(10.0)
        .child(text(value).key("value").font(skin.figure()).color(skin.text))
        .child(text(caption).key("caption").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.small()).color(skin.dim))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Dot,
    Alert,
    Rewind,
}

/// A small sign beside words that say the same thing.
pub fn mark(kind: Mark, color: Color) -> El {
    el().key("mark").size(10.0, 10.0).a11y_hidden().shape(match kind {
        Mark::Dot => Shape::new().rounded_rect([1.0, 1.0, 8.0, 8.0], 4.0, color),
        Mark::Alert => Shape::new().fill(vec![[5.0, 0.5], [9.8, 9.0], [0.2, 9.0]], color),
        Mark::Rewind => Shape::new()
            .fill(vec![[5.0, 1.0], [5.0, 9.0], [0.0, 5.0]], color)
            .fill(vec![[10.0, 1.0], [10.0, 9.0], [5.0, 5.0]], color),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Weight {
    Plain,
    /// The chosen one of a group.
    Chosen,
    /// The thing to do next.
    Main,
}

/// The body every button shares. Terminal has no boxes, so a lone button gets brackets and a
/// chosen one an underline.
fn control(skin: &Skin, key: String, words: &str, weight: Weight, grouped: bool) -> El {
    let (chosen, main) = (weight == Weight::Chosen, weight == Weight::Main);
    let ink = match skin.theme {
        Theme::Mono if chosen || main => skin.accent,
        Theme::Native | Theme::Glass if main => skin.on_accent,
        _ => skin.text,
    };
    let words = if skin.is(Theme::Mono) && !grouped { format!("[{}]", skin.say(words)) } else { skin.say(words) };
    let label = text(words).key("words").font(if main || chosen { skin.strong() } else { skin.body() }).color(ink).a11y_hidden();
    let base = row().key(key).focusable(true).center().child(label);
    match skin.theme {
        Theme::Native | Theme::Glass => {
            let glass = skin.is(Theme::Glass);
            let (height, pad) = if glass { (28.0, 14.0) } else { (24.0, 11.0) };
            // Inside a group's track a button is two points smaller all round.
            let height = if grouped { height - 4.0 } else { height };
            let base = base.h(height).px(pad).radius(if glass { height / 2.0 } else if grouped { 5.0 } else { 7.0 });
            match weight {
                Weight::Main => base.fill(skin.accent).hover(Color::WHITE.alpha(0.12)),
                Weight::Chosen => base.fill(skin.raised).shadow(1.0, 2.5, Color::BLACK.alpha(0.16)),
                Weight::Plain if grouped => base.hover(skin.hover),
                Weight::Plain => base.fill(skin.track).hover(skin.hover),
            }
        }
        Theme::Classic => {
            let (face, lit, shaded) =
                if chosen { (skin.raised, skin.hairline, Color::WHITE) } else { (skin.window, Color::WHITE, skin.hairline) };
            let base = base.h(20.0).px(10.0).fill(face).press_fill(skin.raised).border(1.0, Color::BLACK);
            let base = base.shape_with(move |[w, h], _| bevel(Shape::new(), [1.0, 1.0, w - 2.0, h - 2.0], lit, shaded));
            // The default button wears a second, heavier outline.
            if main { base.outline(2.0, 1.0, Color::BLACK) } else { base }
        }
        Theme::Mono => {
            let rule = if chosen { skin.accent } else { Color::TRANSPARENT };
            base.h(22.0).border_sides([0.0, 0.0, 1.0, 0.0], rule).hover(skin.hover)
        }
    }
}

pub fn button(skin: &Skin, key: impl Into<String>, words: &str, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    control(skin, key.into(), words, Weight::Plain, false).role("button").label(words).on_press(act)
}

/// The button for what to do next.
pub fn main_button(skin: &Skin, key: impl Into<String>, words: &str, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    control(skin, key.into(), words, Weight::Main, false).role("button").label(words).on_press(act)
}

/// Holds [`choice`]s: one track in the macOS themes, a row of buttons or words in the others.
pub fn choices(skin: &Skin, key: &'static str, label: &str) -> El {
    let group = row().key(key).role("radiogroup").label(label).center_y();
    match skin.theme {
        Theme::Native => group.padding(2.0).radius(7.0).fill(skin.track),
        Theme::Glass => group.padding(2.0).radius(14.0).fill(skin.track),
        Theme::Classic => group.gap(3.0),
        Theme::Mono => group.gap(16.0),
    }
}

/// One of a group, of which one is chosen.
pub fn choice(skin: &Skin, key: impl Into<String>, words: &str, on: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let weight = if on { Weight::Chosen } else { Weight::Plain };
    control(skin, key.into(), words, weight, true).role("radio").label(words).checked(on).on_press(act)
}

/// On or off: a switch in the macOS themes, a checkbox in Classic, `[x]` in Terminal.
pub fn toggle(skin: &Skin, key: impl Into<String>, label: &str, on: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let base = row().key(key.into()).role("switch").label(label).checked(on).focusable(true).on_press(act);
    match skin.theme {
        Theme::Native | Theme::Glass => {
            let (w, h) = if skin.is(Theme::Glass) { (38.0, 22.0) } else { (30.0, 18.0) };
            let knob = el().key("knob").size(h - 4.0, h - 4.0).radius((h - 4.0) / 2.0).fill(Color::WHITE);
            let base = base.size(w, h).padding(2.0).radius(h / 2.0).fill(if on { skin.accent } else { skin.dim.alpha(0.4) });
            (if on { base.justify_end() } else { base.justify_start() }).child(knob.shadow(1.0, 2.0, Color::BLACK.alpha(0.25)))
        }
        Theme::Classic => {
            let shaded = skin.hairline;
            base.size(12.0, 12.0).fill(Color::WHITE).border(1.0, Color::BLACK).shape_with(move |[w, h], _| {
                let shape = bevel(Shape::new(), [1.0, 1.0, w - 2.0, h - 2.0], shaded, Color::WHITE);
                if !on {
                    return shape;
                }
                shape.stroke(vec![[2.5, 6.0], [5.0, 9.0], [10.5, 1.0]], 2.0, Color::BLACK)
            })
        }
        Theme::Mono => base.child(
            text(if on { "[x]" } else { "[ ]" }).key("box").font(skin.body()).color(if on { skin.accent } else { skin.dim }).a11y_hidden(),
        ),
    }
}

/// Parts of a whole along a bar.
pub fn meter(skin: &Skin, key: &'static str, parts: Vec<(f32, Color)>) -> El {
    let (track, theme, lit) = (skin.track, skin.theme, skin.hairline);
    let height = match theme {
        Theme::Native => 6.0,
        Theme::Glass => 8.0,
        Theme::Classic => 12.0,
        Theme::Mono => 9.0,
    };
    el().key(key).w_full().h(height).shape_with(move |[w, h], _| match theme {
        Theme::Native | Theme::Glass => {
            let mut shape = Shape::new().rounded_rect([0.0, 0.0, w, h], h / 2.0, track);
            let mut x = 0.0;
            for &(share, color) in &parts {
                let wide = share.clamp(0.0, 1.0) * w;
                if wide > 2.0 {
                    shape = shape.rounded_rect([x, 0.0, wide - 1.5, h], h / 2.0, color);
                }
                x += wide;
            }
            shape
        }
        Theme::Classic => {
            // A sunken trough with a black frame, and a fill with a lit top edge.
            let mut shape = bevel(Shape::new().rect([0.0, 0.0, w, h], Color::BLACK).rect([1.0, 1.0, w - 2.0, h - 2.0], track), [1.0, 1.0, w - 2.0, h - 2.0], lit, track);
            let mut x = 1.0;
            for &(share, color) in &parts {
                let wide = (share.clamp(0.0, 1.0) * (w - 2.0)).round();
                if wide >= 1.0 {
                    shape = shape
                        .rect([x, 1.0, wide, h - 2.0], color)
                        .rect([x, 1.0, wide, 2.0], color.mix(Color::WHITE, 0.45))
                        .rect([x + wide - 1.0, 1.0, 1.0, h - 2.0], Color::BLACK);
                }
                x += wide;
            }
            shape
        }
        Theme::Mono => {
            // A row of ticks, as a terminal's meters are.
            let mut ends = Vec::new();
            let mut sum = 0.0;
            for &(share, color) in &parts {
                sum += share.clamp(0.0, 1.0);
                ends.push((sum * w, color));
            }
            let mut shape = Shape::new();
            let mut x = 0.0;
            while x < w {
                let color = ends.iter().find(|(end, _)| x + 0.5 < *end).map_or(track, |&(_, color)| color);
                shape = shape.rect([x, 0.0, 1.0, h], color);
                x += 3.0;
            }
            shape
        }
    })
}
