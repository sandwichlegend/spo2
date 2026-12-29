//! Surfaces and controls, in the shape each theme gives them.

use rune::{Color, El, Shape, Tx, col, el, row, text};

use super::{Ui, aqua, platinum_pages};
use super::platinum::{face, group_box, push, shade, tick, trough};
use super::readout::TOUCH;
use super::skin::{Skin, hex};
use crate::config::Theme;

/// A titled block of readings: a card, or Classic's etched box. `value` stands at the title's far end.
pub fn section(skin: &Skin, key: impl Into<String>, title: &str, value: impl Into<String>, body: Vec<El>) -> El {
    let value = value.into();
    let said = (!value.is_empty()).then(|| text(value).key("value").truncate().font(skin.small()).color(skin.dim));
    boxed(skin, key, title, said, body)
}

/// A [`section`] with anything at its title's far end, such as a control. Classic has it on a line of its own.
pub fn boxed(skin: &Skin, key: impl Into<String>, title: &str, said: Option<El>, body: Vec<El>) -> El {
    let key = key.into();
    let block = col().key(key.clone()).role("group").label(title).w_full().gap(8.0);
    let name = text(title.to_owned()).key("title").font(skin.strong()).color(skin.text);
    if skin.classic_look() {
        let said = said.map(|said| row().key("said").w_full().justify_end().child(said));
        return group_box(skin, (!title.is_empty()).then_some(name), block.children(said).children(body));
    }
    if skin.aqua_look() {
        let name = name.font(skin.font(13.0, 400.0)).color(hex(0x262626));
        return aqua::group_box(&key, name, said, block.children(body));
    }
    let head = row().key("head").w_full().center_y().gap(12.0).child(name).child(el().key("space").grow(1.0)).children(said);
    card(skin, block.px(16.0).pt(12.0).pb(14.0)).children((!title.is_empty()).then_some(head)).children(body)
}

/// The Instrument theme's surface.
pub fn card(skin: &Skin, block: El) -> El {
    block.radius(skin.corner()).continuous_corners().fill(skin.card).border(0.5, skin.hairline)
}

/// A small square in a data colour, beside the name of what it stands for.
pub fn swatch(skin: &Skin, color: Color) -> El {
    if skin.aqua_look() {
        return aqua::swatch(color);
    }
    let dot = el().key("swatch").size(8.0, 8.0).fill(color);
    if skin.classic_look() { dot.border(1.0, Color::BLACK) } else { dot.radius(2.5) }
}

/// A named value on a line of its own.
pub fn pair(skin: &Skin, key: impl Into<String>, name: &str, value: String) -> El {
    keyed(skin, key, None, name, value)
}

/// A named value, with a swatch when it is also a mark's legend.
pub fn keyed(skin: &Skin, key: impl Into<String>, color: Option<Color>, name: &str, value: String) -> El {
    row()
        .key(key.into())
        .w_full()
        .center_y()
        .gap(6.0)
        .children(color.map(|color| swatch(skin, color)))
        .child(text(name.to_owned()).key("name").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.dim))
        .child(text(value).key("value").font(skin.body()).color(skin.text))
}

pub fn note(skin: &Skin, key: &'static str, words: impl Into<String>) -> El {
    text(words.into()).key(key).w_full().wrap().font(skin.small()).color(skin.dim)
}

/// The reading a page is about, large. A unit is smaller than its number, and what the reading is
/// made of stands beside it: on one line, or on two in the old themes.
pub fn figure(skin: &Skin, size: f32, value: &str, about: [String; 2]) -> El {
    // "1.2 MB/s" has a unit; "22%" and "53°" are read as one.
    let (number, unit) = value.split_once(' ').unwrap_or((value, ""));
    let small = |key: &'static str, words: String| text(words).key(key).truncate().font(skin.small()).color(skin.dim);
    let line = row()
        .key("figure")
        .w_full()
        .items_baseline()
        .child(text(number.to_owned()).key("number").font(skin.display(size, 600.0)).color(skin.text))
        .children((!unit.is_empty()).then(|| text(format!(" {unit}")).key("unit").pl(3.0).font(skin.display(if skin.framed() { 12.0 } else { size * 0.54 }, 600.0)).color(skin.text)));
    if skin.framed() {
        let [a, b] = about;
        return line.center_y().child(col().key("about").pl(10.0).grow(1.0).flex_basis(0.0).min_w(0.0).child(small("a", a)).child(small("b", b)));
    }
    let words = about.into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" · ");
    line.child(small("about", words).pl(8.0).grow(1.0).flex_basis(0.0).min_w(0.0))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Dot,
    Alert,
}

/// A small sign beside words that say the same thing.
pub fn mark(kind: Mark, color: Color) -> El {
    el().key("mark").size(10.0, 10.0).a11y_hidden().shape(match kind {
        Mark::Dot => Shape::new().rounded_rect([1.0, 1.0, 8.0, 8.0], 4.0, color),
        Mark::Alert => Shape::new().fill(vec![[5.0, 0.5], [9.8, 9.0], [0.2, 9.0]], color),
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

/// The body every button shares.
fn control(skin: &Skin, key: String, words: &str, weight: Weight, grouped: bool) -> El {
    let main = weight == Weight::Main;
    let label = |style, ink| text(words.to_owned()).key("words").font(style).color(ink).a11y_hidden();
    let base = row().key(key).focusable(true).center();
    if skin.classic_look() {
        return push(base, weight == Weight::Chosen, main).child(label(skin.display(12.0, 400.0), skin.text));
    }
    if skin.aqua_look() {
        // Its joined buttons are `aqua::segments`.
        return aqua::push(base, main).child(label(skin.font(13.0, 400.0), skin.text));
    }
    let base = base.h(if grouped { 20.0 } else { 24.0 }).px(11.0).radius(if grouped { 5.0 } else { 7.0 });
    let style = skin.font(12.0, if weight == Weight::Plain { 400.0 } else { 500.0 });
    match weight {
        Weight::Main => base.fill(skin.accent).hover(Color::WHITE.alpha(0.12)).press(Color::BLACK.alpha(0.12)).child(label(style, skin.on_accent)),
        Weight::Chosen => base.fill(skin.raised).shadow(1.0, 2.5, Color::BLACK.alpha(0.16)).child(label(style, skin.text)),
        Weight::Plain if grouped => base.hover(skin.hover).child(label(style, skin.text)),
        Weight::Plain => base.fill(skin.track).hover(skin.hover).press(skin.track).child(label(style, skin.text)),
    }
}

pub fn button(skin: &Skin, key: impl Into<String>, words: &str, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    control(skin, key.into(), words, Weight::Plain, false).role("button").label(words).on_press(act)
}

pub fn quiet_fill(skin: &Skin) -> Color { if skin.dark { hex(0x39393d) } else { Color::WHITE } }

/// A button for a finger, on the phone, in the shape of its theme. The `main` one is what to do next.
pub fn press(skin: &Skin, key: &'static str, words: &str, main: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let made = row().key(key).role("button").label(words).focusable(true).h(TOUCH).px(18.0).center().on_press(act);
    let said = |ink: Color| text(words.to_owned()).key("words").font(if skin.classic_look() { skin.display(skin.sized_in_line(12.0), 400.0) } else { skin.font(skin.sized_in_line(12.5), 500.0) }).color(ink).a11y_hidden();
    match skin.theme {
        Theme::Instrument if main => made.radius(TOUCH / 2.0).fill(skin.accent).child(said(skin.on_accent)),
        Theme::Instrument => made.radius(TOUCH / 2.0).fill(quiet_fill(skin)).border(0.6, skin.hairline).child(said(skin.text)),
        Theme::Aqua => aqua::segment_of(TOUCH, made, [true, true], main).child(said(Color::BLACK)),
        Theme::Classic => platinum_pages::segment(made, true, false).child(said(Color::BLACK)),
    }
}

/// The button for what to do next.
pub fn main_button(skin: &Skin, key: impl Into<String>, words: &str, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let made = control(skin, key.into(), words, Weight::Main, false).role("button").label(words).on_press(act);
    // In the old themes its look says that Return presses it.
    if skin.framed() { made.default_button() } else { made }
}

/// Holds [`choice`]s: one track in the Instrument theme, `aqua::segments` in Aqua, a row of buttons in Classic.
pub fn choices(skin: &Skin, key: &'static str, label: &str) -> El {
    let group = row().key(key).role("radiogroup").label(label).center_y();
    match skin.theme {
        Theme::Classic => group.gap(4.0),
        Theme::Aqua => group,
        Theme::Instrument => group.padding(2.0).radius(7.0).fill(skin.track),
    }
}

/// One of a group, of which one is chosen.
pub fn choice(skin: &Skin, key: impl Into<String>, words: &str, on: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let weight = if on { Weight::Chosen } else { Weight::Plain };
    control(skin, key.into(), words, weight, true).role("radio").label(words).checked(on).on_press(act)
}

/// On or off: a switch in the Instrument theme, a checkbox in the old ones.
pub fn toggle(skin: &Skin, key: impl Into<String>, label: &str, on: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    switch_face(skin, key, on).role("switch").label(label).checked(on).focusable(true).on_press(act)
}

/// Only how a [`toggle`] looks, for a line that is pressed as a whole.
pub fn switch_face(skin: &Skin, key: impl Into<String>, on: bool) -> El {
    let base = row().key(key.into());
    match skin.theme {
        Theme::Instrument => {
            let knob = el().key("knob").size(14.0, 14.0).radius(7.0).fill(if on { skin.on_accent } else { Color::WHITE }).shadow(1.0, 2.0, Color::BLACK.alpha(0.25));
            let base = base.size(30.0, 18.0).padding(2.0).radius(9.0).fill(if on { skin.accent } else { skin.dim.alpha(0.35) });
            (if on { base.justify_end() } else { base.justify_start() }).child(knob)
        }
        Theme::Aqua => base.radius(3.0).press_group().child(el().key("box").size(14.0, 14.0).a11y_hidden().child(shade([3.0; 4], 0.3)).shape_with(move |size, _| aqua::checkbox(Shape::new(), size, on))),
        Theme::Classic => base.size(12.0, 12.0).border(1.0, Color::BLACK).press_group().child(face(0.0, &[0xa5a5a5, 0xffffff, 0xe7e7e7], &[0xb3b3b3, 0x777777, 0x969696])).children(on.then(tick)),
    }
}

/// Parts of a whole along a bar.
pub fn meter(skin: &Skin, key: &'static str, parts: Vec<(f32, Color)>) -> El {
    let track = skin.track;
    let place = el().key(key).w_full().h(if skin.framed() { 14.0 } else { 10.0 }).a11y_hidden();
    match skin.theme {
        Theme::Aqua => return place.shape_with(move |size, _| aqua::progress(Shape::new(), size, &parts)),
        Theme::Classic => return place.shape_with(move |size, _| trough(Shape::new(), size, &parts)),
        Theme::Instrument => {}
    }
    // Its parts are elements, so that each glides to a new reading.
    let parts = parts.into_iter().enumerate().map(|(i, (share, color))| el().key(format!("part{i}")).h_full().w_frac(share.clamp(0.0, 1.0)).pr(1.5).child(el().key("fill").w_full().h_full().fill(color)));
    place.radius(5.0).clip_rounded(5.0).fill(track).children(parts)
}
