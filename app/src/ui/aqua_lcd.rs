//! The pale green screen iTunes told its songs on, with readings on it: graphs of small square
//! cells, dark where lit and faint where not, and plain dark figures.

use rune::{Align, Color, El, Shadow, Shape, ShapeGradient, Tx, col, el, row, text};

use super::aqua::icon;
use super::icons;
use super::pages::{glance, series};
use super::parts::{button, press};
use super::readout::{self, Kind, Silence, TOUCH, part, sample_time, silence, tracked};
use super::skin::{Skin, hex};
use super::{Channel, Page, Ui};
use crate::engine::{Snapshot, known};
use crate::frame::{HISTORY, Series, scale};
use crate::times::clock_time;

/// The glass from its top to its foot.
pub const GLASS: [(f32, u32); 4] = [(0.0, 0xdfe5c4), (0.22, 0xeef2d8), (0.6, 0xf4f7e4), (1.0, 0xe9eed2)];
pub const INK: u32 = 0x2b2f1e;
pub const MUTED: u32 = 0x5c6349;
const LIT: u32 = 0x4d543a;
/// How much of an unlit cell can be seen, and of one in the column the pointer is on.
const UNLIT: f32 = 0.075;
const POINTED: f32 = 0.34;

/// The overview's screen in the window and in the popover.
pub const TALL: [f32; 2] = [330.0, 198.0];
/// The room at the sides of the window's screen.
const SIDE: f32 = 21.0;

fn rule() -> Color { hex(0x5a6140).alpha(0.24) }

/// The light on a screen `tall` points high, for a shape that starts `top` points down it.
fn glass(top: f32, tall: f32) -> ShapeGradient { ShapeGradient::linear([0.0, -top], [0.0, tall - top], GLASS.map(|(at, color)| (at, hex(color)))) }

/// The screen itself, let into the metal.
pub fn screen(tall: f32, round: f32, inside: El) -> El {
    let sunk = Shadow { x: 0.0, y: 2.0, blur: 5.0, spread: 0.0, color: Color::BLACK.alpha(0.4), inset: true };
    let shade = el().key("shade").pin(Some(0.5), Some(0.5), Some(0.5), Some(0.5)).radius(round).a11y_hidden().box_shadow(sunk);
    col()
        .key("screen")
        .w_full()
        .h(tall)
        .shape_with(move |[w, h], _| {
            Shape::new()
                .rounded_rect([0.0, 1.0, w, h], round, Color::WHITE.alpha(0.8))
                .rounded_rect([0.0, 0.0, w, h], round, hex(0x6f7263))
                .rounded_rect_gradient([1.0, 1.0, w - 2.0, h - 2.0], round - 1.0, glass(-1.0, h).clone())
        })
        .child(shade)
        .child(inside)
}

/// Where a graph lies on a screen, as what is cut out of it has to match the glass behind.
#[derive(Clone, Copy)]
pub struct Place {
    pub top: f32,
    pub tall: f32,
}

/// The samples that share a column on a graph `wide` points across, and how far apart its columns are.
fn columns(wide: f32) -> (usize, f32) {
    // On half points, which are whole dots of a Retina screen, and never finer than can be made out.
    (1..=HISTORY).map(|each| (each, (2.0 * wide * each as f32 / HISTORY as f32).floor() / 2.0)).find(|&(_, pitch)| pitch >= 3.0).unwrap_or((1, 3.0))
}

/// How wide a graph comes out that has `room`: a whole number of its columns, or all of it where they are
/// wide enough that half a point between them does not show.
fn width_in(room: f32) -> f32 {
    let (each, pitch) = columns(room);
    if pitch >= 5.0 {
        return room.floor();
    }
    HISTORY.div_ceil(each) as f32 * pitch - 1.0
}

/// A graph of cells `rise` points apart up the screen. Even the lowest reading lights one, as none means no reading.
pub fn cells([w, h]: [f32; 2], line: &[f32], (low, high): (f32, f32), rise: f32, back: Option<usize>, at: Place) -> Shape {
    let (each, _) = columns(w + 1.0);
    let rows = ((h + 1.0) / rise).floor();
    let (whole, foot) = (rows * rise - 1.0, h);
    let count = HISTORY.div_ceil(each);
    // From the right, where the newest reading is.
    let edge = |column: usize| w + 1.0 - (2.0 * (w + 1.0) * column as f32 / count as f32).round() / 2.0;
    let mut shape = Shape::new();
    for column in 0..count {
        let x = edge(column + 1);
        let wide = edge(column) - x - 1.0;
        let ghost = if back.is_some_and(|back| back / each == column) { POINTED } else { UNLIT };
        shape = shape.rect([x, foot - whole, wide, whole], hex(LIT).alpha(ghost));
        // The highest of the readings that share a column, so no spike is lost.
        let shared = (column * each..(column + 1) * each).filter_map(|back| line.get(line.len().checked_sub(back + 1)?).copied());
        if let Some(v) = shared.filter(|v| v.is_finite()).reduce(f32::max) {
            let lit = (((v - low) / (high - low)).clamp(0.0, 1.0) * rows).round().max(1.0) * rise - 1.0;
            shape = shape.rect([x, foot - lit, wide, lit], hex(LIT));
        }
    }
    // Whole columns cut into cells by lines of the glass itself.
    (1..rows as usize).fold(shape, |shape, i| shape.rect_gradient([0.0, foot - rise * i as f32, w, 1.0], glass(at.top, at.tall)))
}

/// A reading as a column of cells in a small screen of its own.
pub fn level(shape: Shape, [w, h]: [f32; 2], share: f32) -> Shape {
    const RISE: f32 = 3.0;
    let rows = ((h - 5.0) / RISE).floor();
    let (whole, lit) = (rows * RISE - 1.0, (share.clamp(0.0, 1.0) * rows).round().max(1.0) * RISE - 1.0);
    let foot = h - 3.0;
    let shape = shape
        .rounded_rect([0.0, 1.0, w, h], 3.0, Color::WHITE.alpha(0.7))
        .rounded_rect([0.0, 0.0, w, h], 3.0, hex(0x6f7263))
        .rounded_rect([1.0, 1.0, w - 2.0, h - 2.0], 2.0, hex(GLASS[1].1))
        .rect([3.0, foot - whole, w - 6.0, whole], hex(LIT).alpha(UNLIT))
        .rect([3.0, foot - lit, w - 6.0, lit], hex(LIT));
    (1..rows as usize).fold(shape, |shape, i| shape.rect([3.0, foot - RISE * i as f32, w - 6.0, 1.0], hex(GLASS[1].1)))
}

/// One channel's last minutes as cells.
fn graph(ui: &Ui, key: &'static str, one: Series, bounds: Option<(f32, f32)>, [w, h]: [f32; 2], rise: f32, at: Place) -> El {
    let line: Vec<f32> = ui.source().map(|f| f.line(one, HISTORY)).unwrap_or_default();
    let bounds = bounds.unwrap_or_else(|| scale(&[one], line.iter().copied()));
    let back = ui.back_pos();
    el().key(key).size(w, h).shape_with(move |size, _| cells(size, &line, bounds, rise, back, at))
}

fn small(skin: &Skin, size: f32, words: String) -> El { text(words).font(skin.font(size, 400.0)).color(hex(MUTED)) }

/// A graph with its scale at the left and the time along its foot.
#[allow(clippy::too_many_arguments)]
fn scope(ui: &Ui, skin: &Skin, one: Series, all: &'static [Series], bounds: (f32, f32), [w, h]: [f32; 2], rise: f32, at: Place, gutter: f32, compact: bool, opens: Option<Page>) -> El {
    let size = if compact { 9.0 } else { 10.0 };
    let times = readout::times(ui, compact).into_iter().enumerate().map(|(i, words)| small(skin, size, words).key(format!("t{i}")));
    // Each number is centred on its line, so the first and last reach past the graph.
    let marks = col()
        .key("scale")
        .pin(Some(-gutter - 9.0), Some(-6.0), None, Some(-6.0))
        .w(gutter + 9.0 - if compact { 4.0 } else { 7.0 })
        .justify_between()
        .items_end()
        .a11y_hidden()
        .children((gutter > 0.0).then(|| readout::marks(one, bounds)).into_iter().flatten().enumerate().map(|(i, words)| small(skin, size, words).key(format!("y{i}"))));
    let plot = graph(ui, "scope", one, Some(bounds), [w, h], rise, at).child(marks);
    col().key("scope-cell").pl(gutter).gap(if compact { 4.0 } else { 6.0 }).child(tracked(ui, plot, all, opens)).child(row().key("times").w(w).justify_between().children(times))
}

/// A reading in large figures, its sign smaller.
pub fn figure(skin: &Skin, (number, unit): (String, &str), sizes: [f32; 5]) -> El { figure_in(skin, (number, unit), sizes, hex(INK)) }

pub fn figure_in(skin: &Skin, (number, unit): (String, &str), [size, line, tight, small, gap]: [f32; 5], ink: Color) -> El {
    let words = |key: &'static str, words: String, size: f32, tight: f32| text(words).key(key).font(skin.font(size, 400.0).lh(line).tracking(tight)).color(ink).a11y_hidden();
    row().key("value").h(line).ml(-size / 24.0).items_baseline().child(words("number", number, size, tight)).children((!unit.is_empty()).then(|| words("unit", unit.to_owned(), if unit == "°" { size * 0.8 } else { small }, 0.0).pl(gap)))
}

pub fn caption(skin: &Skin, name: &str, size: f32) -> El { text(name.to_owned()).key("caption").font(skin.font(size, 700.0)).color(hex(MUTED)).a11y_hidden() }

/// An outlined bar, filled from the left.
fn gauge(share: f32, tall: f32) -> El {
    el().key("gauge").w_full().h(tall).a11y_hidden().shape_with(move |[w, h], _| {
        let ink = hex(INK);
        Shape::new()
            .rect([0.0, 0.0, w, 1.0], ink)
            .rect([0.0, h - 1.0, w, 1.0], ink)
            .rect([0.0, 0.0, 1.0, h], ink)
            .rect([w - 1.0, 0.0, 1.0, h], ink)
            .rect([2.0, 2.0, ((w - 4.0) * share.clamp(0.0, 1.0)).round(), h - 4.0], ink)
    })
}

/// The line along the top: whose screen it is, how often it reads, and the time.
fn top_line(ui: &Ui, skin: &Skin, readings: bool) -> El {
    let said = |key: &'static str, words: String| small(skin, 11.0, words).key(key);
    row()
        .key("top-line")
        .w_full()
        .h(36.0)
        .pt(2.0)
        .center_y()
        .gap(16.0)
        .child(text("SpO₂").key("brand").font(skin.font(13.0, 700.0)).color(hex(INK)))
        .child(el().key("space").grow(1.0))
        .children(readings.then(|| said("rate", format!("{} s / sample", ui.interval_secs()))))
        .children(readings.then(|| said("time", clock_time(sample_time(ui, ui.back_pos().unwrap_or(0)), true))))
}

fn opens(page: Page, compact: bool) -> impl Fn(&mut Ui, &mut Tx) + 'static { move |ui: &mut Ui, _: &mut Tx| if compact { ui.open_in_window(page) } else { ui.go(page) } }

/// The overview's screen, `wide` points across: one channel large, the others under it, and the sensors along its foot.
pub fn overview(ui: &Ui, skin: &Skin, s: &Snapshot, wide: f32, compact: bool) -> El {
    let lead = readout::lead(ui, s);
    let side = if compact { 11.0 } else { SIDE };
    let inner = wide - 2.0 * side;
    let tall = if ui.touch() { 202.0 } else { TALL[usize::from(compact)] };
    let (gutter, reading, air) = if compact { (22.0, 74.0, 9.0) } else { (34.0, 202.0, 34.0) };
    let graph_wide = width_in(inner - gutter - reading - air);
    let top = if compact { 2.0 } else { 36.0 };

    let page = lead.page();
    let long = lead.parts(s).0.len() >= 3;
    let sizes = match (compact, long) {
        (true, true) => [31.0, 45.0, -2.0, 15.0, 3.0],
        (true, false) => [41.0, 45.0, -2.5, 19.0, 4.0],
        (false, true) => [80.0, 88.0, -4.5, 34.0, 6.0],
        (false, false) => [92.0, 88.0, -5.0, 40.0, 8.0],
    };
    let read = col()
        .key("lead-figure")
        .label(format!("Open {} page, {} {}", lead.page().name(), lead.name(), lead.value(s)))
        .w(reading)
        .child(caption(skin, lead.name(), if compact { 10.0 } else { 11.0 }))
        .child(figure_in(skin, lead.parts(s), sizes, readout::lead_busy(ui, s).unwrap_or(hex(INK))))
        .child(gauge(lead.fraction(s), if compact { 8.0 } else { 11.0 }).mt(if compact { 3.0 } else { 5.0 }));
    let (plot_top, plot_tall, rise, band) = if compact { (10.0, 59.0, 3.0, 100.0) } else { (15.0, 111.5, 4.5, 160.0) };
    let line = ui.source().map(|f| f.line(lead.series(), HISTORY)).unwrap_or_default();
    let bounds = scale(&[lead.series()], line.into_iter());
    let place = Place { top: top + plot_top, tall };
    let primary = row()
        .key("primary")
        .w_full()
        .h(band)
        .pt(plot_top)
        .items_start()
        .justify_between()
        .child(scope(ui, skin, lead.series(), lead.plotted(), bounds, [graph_wide, plot_tall], rise, place, gutter, compact, compact.then_some(page)))
        .child(readout::lead_part(ui, read, s, opens(page, compact)));

    let others: Vec<Channel> = Channel::available(ui, s).into_iter().filter(|&c| c != lead).collect();
    let under = if compact { 60.0 } else { 88.0 };
    let cell_tall = if compact { 29.0 } else { 44.0 };
    let place = Place { top: top + band + (under - cell_tall) / 2.0, tall };
    // One on its own lines up with the graph and the figure above it.
    let alone = others.len() == 1;
    let halves = others.into_iter().enumerate().map(|(at, channel)| {
        let wide = if alone { graph_wide } else { width_in(if compact { 60.0 } else { (inner * 0.5 - 172.0).min(250.0) }) };
        let open = col()
            .key("readout")
            .label(format!("Open {} page", channel.page().name()))
            .child(caption(skin, channel.name(), if compact { 10.0 } else { 11.0 }))
            .child(figure(skin, channel.parts(s), if compact { [23.0, 26.0, -1.0, 12.0, 2.0] } else { [37.0, 41.0, -1.5, 18.0, 3.0] }));
        let open = part(ui, if alone { open.w(reading) } else { open }, opens(channel.page(), compact));
        let half = row()
            .key(format!("channel-{}", channel.name()))
            .role("button")
            .label(format!("Enlarge {}, {}", channel.name(), channel.value(s)))
            .help(format!("Enlarge {}", channel.name()))
            .focusable(true)
            .w_full()
            .h_full()
            .center_y()
            .gap(if compact { 9.0 } else { 22.0 })
            .hover(hex(INK).alpha(0.045))
            .on_press(move |ui: &mut Ui, _: &mut Tx| ui.set_lead(channel))
            .child(graph(ui, "cells", channel.series(), None, [wide, cell_tall], 3.0, place).a11y_hidden())
            .child(open);
        let half = if alone { half.pl(gutter).justify_between() } else if at > 0 { half.pl(if compact { 9.0 } else { 20.0 }) } else { half };
        let part = el().key(format!("half{at}")).grow(1.0).flex_basis(0.0).min_w(0.0).h_full().child(half);
        // The line between them stops short of the ones above and below.
        let split = el().key("split").pin(Some(0.0), Some(12.0), None, Some(12.0)).w(1.0).fill(rule()).a11y_hidden();
        part.children((at > 0).then_some(split))
    });
    let secondary = row().key("secondary").w_full().h(under).border_sides([1.0, 0.0, 0.0, 0.0], rule()).children(halves);

    let inside = col().key("inside").w_full().h_full().px(side).pt(if compact { 2.0 } else { 0.0 }).children((!compact).then(|| top_line(ui, skin, true))).child(primary).child(secondary).children(strip(ui, skin, s, compact));
    screen(tall, if compact { 7.0 } else { 8.0 }, inside)
}

/// The sensors along the foot of the screen.
fn strip(ui: &Ui, skin: &Skin, s: &Snapshot, compact: bool) -> Option<El> {
    let all = readout::sensors(ui, s, compact);
    if all.is_empty() {
        return None;
    }
    let many = all.len() > 3;
    let size = if compact { 11.0 } else { 12.0 };
    let cells = all.into_iter().map(|one| {
        let picture = match one.kind {
            Kind::Heat => Some((Page::Sensors, 17.0)),
            Kind::Memory => Some((Page::Memory, 24.0)),
            Kind::Battery { .. } => Some((Page::Battery, 20.0)),
            _ => None,
        };
        let charging = one.kind == Kind::Battery { charging: true };
        // In the popover a picture does for a name.
        let named = !compact || picture.is_none() || (!many && one.kind != Kind::Memory);
        let cell = row()
            .key(one.label.to_owned() + if one.kind == Kind::Heat { "-heat" } else { "" })
            .label(one.spoken())
            .h(26.0)
            .center_y()
            .gap(if compact { 4.0 } else { 6.0 })
            .children(picture.map(|(page, side)| {
                let side = if compact { side * 0.85 } else { side };
                if charging { icons::charging(icon(page, side), side) } else { icon(page, side) }
            }))
            .children(named.then(|| small(skin, size, one.label.to_owned()).key("name").a11y_hidden()))
            .child(text(one.value).key("value").font(skin.font(size, 400.0)).color(hex(INK)).a11y_hidden());
        part(ui, cell, opens(one.page, compact))
    });
    let strip = readout::whole_strip(ui, row().key("sensors-strip"));
    Some(strip.w_full().h(if ui.touch() { TOUCH } else if compact { 34.0 } else { 44.0 }).center_y().justify_between().border_sides([1.0, 0.0, 0.0, 0.0], rule()).children(cells))
}

/// The screen with nothing to show: a server that is off, connecting or shut to us.
pub fn quiet(ui: &Ui, skin: &Skin, tall: f32, compact: bool) -> El {
    let Silence { title, reason, action, last } = silence(ui);
    let [head, body] = if compact { [15.0, 11.0] } else { [20.0, 12.0] };
    let said = |key: &'static str, words: String, size: f32| small(skin, size, words).key(key).max_w(if compact { 250.0 } else { 420.0 }).wrap().align(Align::Center);
    let middle = col()
        .key("quiet")
        .w_full()
        .grow(1.0)
        .center()
        .gap(6.0)
        .child(text(title).key("title").font(skin.font(head, 700.0)).color(hex(INK)))
        .children(reason.map(|words| said("reason", words, body)))
        .children(action.map(|remedy| {
            let (words, touch) = (remedy.words(), ui.touch());
            let act = move |ui: &mut Ui, _: &mut Tx| remedy.act(ui, compact);
            if touch { press(skin, "remedy", words, false, act) } else { button(skin, "remedy", words, act) }.mt(10.0)
        }))
        .children(last.map(|words| said("last-reading", words, 11.0).mt(10.0)));
    let inside = col().key("inside").w_full().h_full().px(if compact { 11.0 } else { SIDE }).children((!compact).then(|| top_line(ui, skin, false))).child(middle);
    screen(tall, if compact { 7.0 } else { 8.0 }, inside)
}

/// The band of figures over a page's graph, under the top line.
const HEAD: f32 = 74.0;

/// A reading with its name over it, and what it is made of beside it.
fn reading(skin: &Skin, name: &str, value: String, about: String) -> El {
    let (number, unit) = readout::split(value);
    let said = small(skin, 11.0, about).key("about").truncate().grow(1.0).flex_basis(0.0).min_w(0.0);
    let line = row().key("line").w_full().items_baseline().gap(12.0).child(figure(skin, (number, &unit), [42.0, 48.0, -2.0, 20.0, 5.0])).child(said);
    col().key("reading").w_full().h(HEAD).gap(1.0).child(caption(skin, name, 11.0)).child(line)
}

/// The room inside a page's screen that is `wide` points across.
pub fn inner(wide: f32) -> f32 { wide - 2.0 * SIDE }

/// A page's screen with `right` beside its reading, and a `body` that is `tall` points high under them.
pub fn readings(ui: &Ui, skin: &Skin, name: &str, [value, about]: [String; 2], right: El, body: El, tall: f32) -> El {
    let head = row()
        .key("metric-headline")
        .w_full()
        .h(HEAD)
        .gap(14.0)
        .child(el().key("reading-cell").grow(1.0).flex_basis(0.0).min_w(0.0).child(reading(skin, name, value, about)))
        .child(right.h_full().items_end().pb(16.0));
    screen(36.0 + HEAD + tall, 8.0, col().key("inside").w_full().h_full().px(SIDE).child(top_line(ui, skin, true)).child(head).child(body))
}

/// One share's graph for the body of [`readings`], in `room` points across. `plot` is a point less than a whole number of its cells.
pub fn share_scope(ui: &Ui, skin: &Skin, one: &'static [Series], room: f32, plot: f32) -> El {
    let bounds = scale(one, ui.source().into_iter().flat_map(|f| f.line(one[0], HISTORY)));
    let place = Place { top: 36.0 + HEAD, tall: 36.0 + HEAD + plot + 34.0 };
    scope(ui, skin, one[0], one, bounds, [width_in(room - 34.0), plot], 4.5, place, 34.0, false, None)
}

/// The last minutes in small, for beside a reading.
pub fn sparkline(ui: &Ui, one: Series, wide: f32) -> El { graph(ui, "sparkline", one, None, [width_in(wide), 23.0], 3.0, Place { top: 68.0, tall: 420.0 }).a11y_hidden() }

/// Joined buttons of ink on the glass. The one that is on is the other way round.
pub fn segment(skin: &Skin, body: El, words: &'static str, first: bool, on: bool) -> El {
    let ink = if on { hex(GLASS[1].1) } else { hex(INK) };
    let body = body.h(19.0).px(9.0).center().ml(if first { 0.0 } else { -1.0 }).border(1.0, hex(INK));
    let body = if on { body.fill(hex(INK)) } else { body.hover(hex(INK).alpha(0.08)) };
    body.child(text(words).key("words").font(skin.font(10.0, 400.0)).color(ink).a11y_hidden())
}

/// Three boxes of ink, `lit` of them full.
pub fn boxes(lit: usize) -> El {
    el().key("bars").w_full().h(9.0).a11y_hidden().shape_with(move |[w, h], _| {
        let wide = ((w - 6.0) / 3.0).floor();
        (0..3).fold(Shape::new(), |shape, i| {
            let (x, ink) = (i as f32 * (wide + 3.0), hex(INK));
            let shape = shape.rect([x, 0.0, wide, 1.0], ink).rect([x, h - 1.0, wide, 1.0], ink).rect([x, 0.0, 1.0, h], ink).rect([x + wide - 1.0, 0.0, 1.0, h], ink);
            if i < lit { shape.rect([x + 2.0, 2.0, wide - 4.0, h - 4.0], ink) } else { shape }
        })
    })
}

/// An outlined column of cells, lit up to `share` of its height.
pub fn filled(shape: Shape, [w, h]: [f32; 2], share: f32) -> Shape {
    const RISE: f32 = 4.0;
    let (ink, foot) = (hex(INK), h - 3.0);
    let rows = ((h - 5.0) / RISE).floor();
    let lit = (share.clamp(0.0, 1.0) * rows).round() as usize;
    let shape = shape.rect([0.0, 0.0, w, 1.0], ink).rect([0.0, h - 1.0, w, 1.0], ink).rect([0.0, 0.0, 1.0, h], ink).rect([w - 1.0, 0.0, 1.0, h], ink);
    (0..rows as usize).fold(shape, |shape, i| {
        shape.rect([3.0, foot - RISE * (i + 1) as f32 + 1.0, w - 6.0, RISE - 1.0], hex(LIT).alpha(if i < lit { 1.0 } else { UNLIT }))
    })
}

/// The screen at the top of a metric's page. Two rates have a graph each, on one scale.
pub fn metric(ui: &Ui, skin: &Skin, page: Page, s: &Snapshot, wide: f32) -> El {
    let (value, _) = glance(page, s);
    let about = readout::about(page, s).into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" · ");
    let plotted = series(page);
    let head = |name: &str, value: String, about: String| reading(skin, name, value, about);
    let inner = inner(wide);
    let inside = col().key("inside").w_full().h_full().px(SIDE).child(top_line(ui, skin, true));
    if plotted.is_empty() {
        let charge = gauge(known(s.battery_percent).unwrap_or(0.0) / 100.0, 14.0);
        return screen(36.0 + HEAD + 32.0, 8.0, inside.child(head(page.name(), value, about)).child(charge));
    }
    const PLOT: f32 = 107.0;
    let tall = 36.0 + HEAD + PLOT + 34.0;
    let bounds = scale(plotted, ui.source().into_iter().flat_map(|f| plotted.iter().flat_map(|&s| f.line(s, HISTORY))));
    let gutter = if matches!(plotted[0], Series::Cpu | Series::Gpu | Series::Memory) { 34.0 } else { 62.0 };
    let place = Place { top: 36.0 + HEAD, tall };
    let two = plotted.len() > 1;
    let gap = if two { 26.0 } else { 0.0 };
    let room = (inner - gutter - gap) / plotted.len() as f32;
    let parts = plotted.iter().enumerate().map(|(at, &one)| {
        let gutter = if at == 0 { gutter } else { 0.0 };
        let head = if two {
            let name = match one { Series::NetDown => "Down", Series::NetUp => "Up", Series::DiskRead => "Read", _ => "Write" };
            head(name, one.words(one.read(s)), String::new()).pl(gutter)
        } else {
            head(page.name(), value.clone(), about.clone())
        };
        col().key(format!("part{at}")).child(head).child(scope(ui, skin, one, plotted, bounds, [width_in(room), PLOT], if two { 3.0 } else { 4.5 }, place, gutter, false, None))
    });
    screen(tall, 8.0, inside.child(row().key("parts").w_full().justify_between().children(parts)))
}
