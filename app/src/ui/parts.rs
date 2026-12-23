//! Pieces both themes are built from.

use rune::{Color, El, LineCap, Shape, Tx, col, el, row, text};

use super::skin::Skin;
use super::{Hover, Ui};
use crate::engine::{Core, known};
use crate::frame::{HISTORY, Series, recent, scale};

/// A titled block: a card in the native theme, a rule and some air in the terminal one.
pub fn section(skin: &Skin, key: &'static str, title: &str, value: String, body: Vec<El>) -> El {
    let head = row()
        .key("head")
        .center_y()
        .gap(8.0)
        .child(text(skin.say(title)).key("title").font(skin.strong()).color(if skin.mono { skin.dim } else { skin.text }))
        .child(el().key("space").grow(1.0))
        .child(text(value).key("value").font(skin.strong()).color(skin.text));
    let block = col().key(key).role("group").label(title).w_full().gap(8.0).child(head).children(body);
    if skin.mono {
        block.pt(10.0).pb(4.0).border_sides([1.0, 0.0, 0.0, 0.0], skin.hairline)
    } else {
        block.padding(12.0).radius(12.0).continuous_corners().fill(skin.card).border(0.5, skin.hairline)
    }
}

pub fn pair(skin: &Skin, key: impl Into<String>, name: &str, value: String) -> El {
    keyed(skin, key, None, name, value)
}

/// A named value, with a swatch when it is also a mark's legend.
pub fn keyed(skin: &Skin, key: impl Into<String>, swatch: Option<Color>, name: &str, value: String) -> El {
    let mut line = row().key(key.into()).w_full().center_y().gap(6.0);
    if let Some(color) = swatch {
        line = line.child(el().key("swatch").size(8.0, 8.0).radius(skin.radius(2.5)).fill(color));
    }
    line.child(text(skin.say(name)).key("name").font(skin.body()).color(skin.dim))
        .child(el().key("space").grow(1.0))
        .child(text(value).key("value").font(skin.body()).color(skin.text))
}

pub fn note(skin: &Skin, key: &'static str, words: String) -> El {
    text(words).key(key).w_full().wrap().font(skin.small()).color(skin.dim)
}

/// History over the last [`HISTORY`] samples. The first series has a wash under its line. Pointing
/// at it moves the readout of whoever asks [`reading`].
pub fn graph(ui: &Ui, skin: &Skin, key: &'static str, series: &'static [Series], height: f32) -> El {
    let lines: Vec<Vec<f32>> =
        ui.frame.iter().flat_map(|f| series.iter().map(|&s| recent(f.history.get(s), HISTORY))).collect();
    let (low, high) = scale(series, lines.iter().flatten().copied());
    let back = ui.hover.filter(|h| h.graph == key).map(|h| h.back);
    let skin = *skin;
    let name = series.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join(", ");
    el().key(key)
        .role("img")
        .label(format!("History of {name}"))
        .w_full()
        .h(height)
        .shape_with(move |[w, h], _| {
            let x = |back: usize| w - back as f32 * w / (HISTORY - 1) as f32;
            let y = |v: f32| h - 1.0 - ((v - low) / (high - low)).clamp(0.0, 1.0) * (h - 3.0);
            let mut shape = Shape::new().rect([0.0, h - 1.0, w, 1.0], skin.hairline);
            for (n, line) in lines.iter().enumerate().rev() {
                let color = skin.series[n];
                for run in runs(line) {
                    let points: Vec<[f32; 2]> = run.iter().map(|&(i, v)| [x(line.len() - 1 - i), y(v)]).collect();
                    if n == 0 && points.len() > 1 {
                        let mut area = points.clone();
                        area.push([points[points.len() - 1][0], h - 1.0]);
                        area.push([points[0][0], h - 1.0]);
                        shape = shape.fill(area, color.alpha(if skin.mono { 0.08 } else { 0.14 }));
                    }
                    shape = shape.stroke(points, if skin.mono { 1.0 } else { 1.5 }, color);
                }
            }
            if let Some(back) = back {
                shape = shape.line([x(back), 0.0], [x(back), h], 1.0, LineCap::Butt, skin.dim);
            }
            shape
        })
        .on_pointer_move_local(move |ui: &mut Ui, at, _: &mut Tx| {
            let back = ((1.0 - at.x / at.w.max(1.0)) * (HISTORY - 1) as f32).round().max(0.0) as usize;
            ui.hover = Some(Hover { graph: key, back });
        })
        .on_hover_change(move |ui: &mut Ui, inside, _: &mut Tx| {
            if !inside && ui.hover.is_some_and(|h| h.graph == key) {
                ui.hover = None;
            }
        })
}

/// Splits a line at its missing readings.
fn runs(line: &[f32]) -> Vec<Vec<(usize, f32)>> {
    let points: Vec<(usize, f32)> = line.iter().copied().enumerate().collect();
    points.split(|(_, v)| !v.is_finite()).filter(|run| !run.is_empty()).map(<[_]>::to_vec).collect()
}

/// What graph `key` shows under the pointer, or `now` when the pointer is elsewhere.
pub fn reading(ui: &Ui, key: &'static str, series: &'static [Series], now: String) -> String {
    let (Some(hover), Some(frame)) = (ui.hover.filter(|h| h.graph == key), &ui.frame) else { return now };
    let words: Option<Vec<String>> = series
        .iter()
        .map(|&s| {
            let line = frame.history.get(s);
            line.len().checked_sub(hover.back + 1).map(|i| s.words(line[i]))
        })
        .collect();
    match words {
        Some(words) => format!("{}  {}s ago", words.join("  "), hover.back * ui.config.interval_secs as usize),
        None => now,
    }
}

/// One column per core, grouped by cluster.
pub fn cores(skin: &Skin, cores: &[Core], height: f32) -> El {
    let mut groups = row().key("cores").w_full().gap(10.0);
    for cluster in cores.chunk_by(|a, b| a.kind() == b.kind()) {
        let mut bars = row().key("bars").w_full().gap(2.0);
        for (i, core) in cluster.iter().enumerate() {
            let used = known(core.usage).unwrap_or(0.0).clamp(0.0, 100.0) / 100.0;
            let (track, fill, round) = (skin.track, skin.series[0], skin.radius(2.0));
            bars = bars.child(el().key(format!("core{i}")).grow(1.0).flex_basis(0.0).h(height).shape_with(move |[w, h], _| {
                Shape::new()
                    .rounded_rect([0.0, 0.0, w, h], round, track)
                    .rounded_rect([0.0, h - h * used, w, h * used], round, fill)
            }));
        }
        let clock = cluster.iter().filter_map(|c| known(c.mhz)).reduce(f32::max).unwrap_or(f32::NAN);
        let name = format!("{} {}", cluster.len(), cluster_name(cluster[0].kind(), cores));
        groups = groups.child(
            col()
                .key(name.clone())
                .grow(cluster.len() as f32)
                .flex_basis(0.0)
                .min_w(0.0)
                .gap(4.0)
                .child(bars)
                .child(text(skin.say(&name)).key("name").font(skin.small()).color(skin.dim).truncate())
                .child(text(crate::frame::ghz(clock)).key("clock").font(skin.small()).color(skin.text)),
        );
    }
    groups
}

/// Apple's name for a cluster. Chips with a middle tier call it Performance and the top one Super.
fn cluster_name(kind: char, cores: &[Core]) -> &'static str {
    let tiered = cores.iter().any(|c| c.kind() == 'M');
    match kind {
        'E' => "Efficiency",
        'P' if tiered => "Super",
        _ => "Performance",
    }
}

/// Parts of a whole, with a gap between neighbours.
pub fn stack(skin: &Skin, key: &'static str, parts: Vec<(f32, Color)>) -> El {
    let (track, round) = (skin.track, skin.radius(3.0));
    el().key(key).w_full().h(if skin.mono { 4.0 } else { 8.0 }).shape_with(move |[w, h], _| {
        let mut shape = Shape::new().rounded_rect([0.0, 0.0, w, h], round, track);
        let mut x = 0.0;
        for &(share, color) in &parts {
            let wide = share.clamp(0.0, 1.0) * w;
            if wide > 2.0 {
                shape = shape.rounded_rect([x, 0.0, wide - 2.0, h], round, color);
            }
            x += wide;
        }
        shape
    })
}

pub fn button(skin: &Skin, key: impl Into<String>, words: &str, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    choice(skin, key, words, false, act).role("button")
}

/// A button that can be the chosen one of its group.
pub fn choice(skin: &Skin, key: impl Into<String>, words: &str, on: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let (fill, ink) = if on { (skin.accent, skin.on_accent) } else { (skin.track, skin.text) };
    row()
        .key(key.into())
        .role("radio")
        .label(words)
        .checked(on)
        .focusable(true)
        .h(24.0)
        .px(10.0)
        .center()
        .radius(skin.radius(7.0))
        .fill(fill)
        .hover(if on { fill } else { skin.hover })
        .on_press(act)
        .child(text(skin.say(words)).key("words").font(skin.body()).color(ink).a11y_hidden())
}
