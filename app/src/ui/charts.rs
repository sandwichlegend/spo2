//! Readings as pictures: history graphs, rings and dials, and the columns of cores.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use rune::{Color, El, LineCap, Shape, Tx, col, el, row, text};

use super::Ui;
use super::parts::bevel;
use super::skin::Skin;
use crate::config::Theme;
use crate::engine::{Core, known};
use crate::frame::{HISTORY, Series, ghz, scale};
use crate::history::{DAY, Minute};

/// History over the last [`HISTORY`] samples. The first series has a wash under its line. Pointing
/// at any graph takes every reading on screen back to that moment, and all of them mark it.
pub fn graph(ui: &Ui, skin: &Skin, key: &'static str, series: &'static [Series], height: f32) -> El {
    let lines: Vec<Vec<f32>> = ui.frame.iter().flat_map(|f| series.iter().map(|&s| f.line(s, HISTORY))).collect();
    let (low, high) = scale(series, lines.iter().flatten().copied());
    let (back, look) = (ui.back, *skin);
    let name = series.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join(", ");
    // A scale that stretches to fit says how far it has stretched.
    let fits = !matches!(series[0], Series::Cpu | Series::Gpu | Series::Memory | Series::Temperature);
    let top = text(series[0].words(high)).key("top").absolute(5.0, 3.0).font(skin.font(10.0, 400.0)).color(skin.dim).a11y_hidden();
    el().key(key)
        .role("img")
        .label(format!("History of {name}"))
        .w_full()
        .h(height)
        .fill(skin.well)
        .shape_with(move |size, _| plot(&look, size, &lines, [low, high], HISTORY, back))
        .children(fits.then_some(top))
        .on_pointer_move_local(|ui: &mut Ui, at, _: &mut Tx| {
            let back = ((1.0 - at.x / at.w.max(1.0)) * (HISTORY - 1) as f32).round().max(0.0) as usize;
            ui.rewind(Some(back));
        })
        .on_hover_change(|ui: &mut Ui, inside, _: &mut Tx| {
            if !inside {
                ui.rewind(None);
            }
        })
}

/// The last day by the minute. Pointing at it picks the minute the page describes.
pub fn day_graph(ui: &Ui, skin: &Skin, series: &[Series], day: &[Minute], end: u64, height: f32) -> El {
    let lines: Vec<Vec<f32>> = series
        .iter()
        .map(|&s| {
            // Minutes with no reading stay gaps.
            let mut line = vec![f32::NAN; DAY];
            for minute in day {
                let back = end.checked_sub(minute.at).map(|secs| secs as usize / 60).filter(|&back| back < DAY);
                if let Some(back) = back {
                    line[DAY - 1 - back] = minute.read(s);
                }
            }
            line
        })
        .collect();
    let (low, high) = scale(series, lines.iter().flatten().copied());
    let (back, look) = (ui.day_back, *skin);
    let top = text(series[0].words(high)).key("top").absolute(5.0, 3.0).font(skin.font(10.0, 400.0)).color(skin.dim).a11y_hidden();
    el().key("day-graph")
        .role("img")
        .label("The last 24 hours")
        .w_full()
        .h(height)
        .fill(skin.well)
        .shape_with(move |size, _| plot(&look, size, &lines, [low, high], DAY, back))
        .child(top)
        .on_pointer_move_local(|ui: &mut Ui, at, _: &mut Tx| {
            ui.rewind_day(Some(((1.0 - at.x / at.w.max(1.0)).clamp(0.0, 1.0) * (DAY - 1) as f32).round() as usize));
        })
        .on_hover_change(|ui: &mut Ui, inside, _: &mut Tx| {
            if !inside {
                ui.rewind_day(None);
            }
        })
}

fn plot(skin: &Skin, [w, h]: [f32; 2], lines: &[Vec<f32>], [low, high]: [f32; 2], span: usize, back: Option<usize>) -> Shape {
    let classic = skin.is(Theme::Classic);
    // Classic plots inside a sunken, framed well.
    let inset = if classic { 2.0 } else { 0.0 };
    let (wide, tall) = (w - 2.0 * inset, h - 2.0 * inset);
    let x = |back: usize| inset + wide - back as f32 * wide / (span - 1) as f32;
    let y = |v: f32| inset + tall - 1.0 - ((v - low) / (high - low)).clamp(0.0, 1.0) * (tall - 3.0);
    let (width, wash) = match skin.theme {
        Theme::Native => (1.5, skin.series[0].alpha(0.14)),
        Theme::Glass => (2.0, skin.series[0].alpha(0.2)),
        Theme::Classic => (1.0, skin.series[0].mix(Color::WHITE, 0.72)),
        Theme::Mono => (1.0, skin.series[0].alpha(0.1)),
    };
    let mut shape = Shape::new();
    for (n, line) in lines.iter().enumerate().rev() {
        for run in runs(line) {
            let points: Vec<[f32; 2]> = run.iter().map(|&(i, v)| [x(line.len() - 1 - i), y(v)]).collect();
            if n == 0 && points.len() > 1 {
                let mut area = points.clone();
                area.push([points[points.len() - 1][0], inset + tall - 1.0]);
                area.push([points[0][0], inset + tall - 1.0]);
                shape = shape.fill(area, wash);
            }
            shape = shape.stroke(points, width, skin.series[n]);
        }
    }
    let rule = skin.hairline;
    shape = shape.rect([inset, inset + (tall / 2.0).round(), wide, 1.0], rule.alpha(rule.a * 0.5));
    shape = if classic {
        bevel(bevel(shape, [0.0, 0.0, w, h], skin.hairline, Color::WHITE), [1.0, 1.0, w - 2.0, h - 2.0], Color::BLACK, Color::BLACK)
    } else {
        shape.rect([0.0, h - 1.0, w, 1.0], rule)
    };
    let Some(back) = back else { return shape };
    // The moment on show: a line down every graph, and a bead where each series crosses it.
    shape = shape.rect([x(back).round() - 0.5, inset, 1.0, tall], skin.dim);
    let (paper, round) = (if skin.dark { Color::BLACK } else { Color::WHITE }, if classic || skin.is(Theme::Mono) { 0.0 } else { 4.0 });
    for (n, line) in lines.iter().enumerate() {
        let at = line.len().checked_sub(back + 1).map(|i| line[i]).filter(|v| v.is_finite());
        if let Some(v) = at {
            let (cx, cy) = (x(back).round(), y(v).round());
            shape = shape
                .rounded_rect([cx - 4.0, cy - 4.0, 8.0, 8.0], round, paper)
                .rounded_rect([cx - 2.5, cy - 2.5, 5.0, 5.0], round, skin.series[n]);
        }
    }
    shape
}

/// Splits a line at its missing readings.
fn runs(line: &[f32]) -> Vec<Vec<(usize, f32)>> {
    let points: Vec<(usize, f32)> = line.iter().copied().enumerate().collect();
    points.split(|(_, v)| !v.is_finite()).filter(|run| !run.is_empty()).map(<[_]>::to_vec).collect()
}

/// Parts of a whole round a ring, with words in the middle. A dial is a ring open at the bottom,
/// and `limit` marks where on it trouble starts.
pub fn ring(skin: &Skin, key: &'static str, size: f32, dial: bool, parts: Vec<(f32, Color)>, limit: Option<f32>, middle: Vec<El>) -> El {
    let (theme, track, ink) = (skin.theme, skin.track, skin.text);
    let thick = match theme {
        Theme::Native => (size * 0.1).max(4.0),
        Theme::Glass => (size * 0.13).max(5.0),
        Theme::Classic => (size * 0.14).max(5.0),
        Theme::Mono => 2.0,
    };
    let face = col().key(key).size(size, size).center().children(middle);
    // A whole ring's track is the element's own border, which has no seam.
    let face = if dial { face } else { face.radius(size / 2.0).border(thick, track) };
    face.shape_with(move |[w, h], _| {
        let (centre, radius) = ([w / 2.0, h / 2.0], (w.min(h) - thick) / 2.0);
        let (start, sweep) = if dial { (0.75 * PI, 1.5 * PI) } else { (-FRAC_PI_2, TAU) };
        let arc = |r: f32, from: f32, to: f32| arc(centre, r, start + from * sweep, start + to * sweep);
        let band = |from: f32, to: f32| -> Vec<[f32; 2]> {
            arc(radius + thick / 2.0, from, to).into_iter().chain(arc(radius - thick / 2.0, from, to).into_iter().rev()).collect()
        };
        let capped = |shape: Shape, from: f32, to: f32, color: Color| {
            // In halves that overlap a little: a band that closes on itself is no simple outline.
            let middle = (from + to) / 2.0;
            let shape = shape.fill(band(from, middle + 0.002), color).fill(band(middle, to), color);
            // Glass rounds the ends of what it draws.
            if theme != Theme::Glass || (to - from) >= 1.0 {
                return shape;
            }
            [from, to].into_iter().fold(shape, |shape, at| {
                let [x, y] = arc(radius, at, at)[0];
                shape.rounded_rect([x - thick / 2.0, y - thick / 2.0, thick, thick], thick / 2.0, color)
            })
        };
        let mut shape = if dial { capped(Shape::new(), 0.0, 1.0, track) } else { Shape::new() };
        // Neighbours keep a sliver of track between them.
        let gap = if parts.len() > 1 { 1.5 / (radius * sweep) } else { 0.0 };
        let mut from = 0.0;
        for &(share, color) in &parts {
            let to = (from + share.clamp(0.0, 1.0)).min(1.0);
            if to - from > gap + 0.004 {
                shape = capped(shape, from, to - gap, color);
            }
            from = to;
        }
        if theme == Theme::Classic {
            let line = |shape: Shape, points| shape.stroke_with(points, dial, 1.0, LineCap::Round, Color::BLACK);
            shape = if dial {
                line(shape, band(0.0, 1.0))
            } else {
                line(line(shape, arc(radius + thick / 2.0 - 0.5, 0.0, 1.0)), arc(radius - thick / 2.0, 0.0, 1.0))
            };
        }
        if let Some(limit) = limit {
            let (inner, outer) = (arc(radius - thick / 2.0 - 2.0, limit, limit)[0], arc(radius + thick / 2.0 + 1.0, limit, limit)[0]);
            shape = shape.line(inner, outer, 1.5, LineCap::Butt, ink);
        }
        shape
    })
}

/// Points along a circle from one angle to another, in radians clockwise from three o'clock.
fn arc(centre: [f32; 2], r: f32, from: f32, to: f32) -> Vec<[f32; 2]> {
    // A point for every two points of arc keeps the curve smooth.
    let steps = (((to - from).abs() * r / 2.0).ceil() as usize).max(2);
    (0..=steps)
        .map(|i| {
            let (sin, cos) = (from + (to - from) * i as f32 / steps as f32).sin_cos();
            [centre[0] + r * cos, centre[1] + r * sin]
        })
        .collect()
}

/// One column per core, grouped by cluster, with each cluster's name and clock.
pub fn cores(skin: &Skin, cores: &[Core], height: f32) -> El {
    let mut groups = row().key("cores").w_full().gap(10.0);
    for cluster in cores.chunk_by(|a, b| a.kind() == b.kind()) {
        let mut bars = row().key("bars").w_full().gap(if skin.is(Theme::Classic) { 1.0 } else { 2.0 });
        for (i, core) in cluster.iter().enumerate() {
            let used = known(core.usage).unwrap_or(0.0).clamp(0.0, 100.0) / 100.0;
            let (theme, track, fill) = (skin.theme, skin.track, skin.series[0]);
            bars = bars.child(el().key(format!("core{i}")).grow(1.0).flex_basis(0.0).h(height).shape_with(move |[w, h], _| {
                let level = (h * used).round();
                match theme {
                    Theme::Native | Theme::Glass => {
                        let round = if theme == Theme::Glass { (w / 2.0).min(4.0) } else { 2.0 };
                        Shape::new().rounded_rect([0.0, 0.0, w, h], round, track).rounded_rect([0.0, h - level, w, level], round, fill)
                    }
                    Theme::Classic => Shape::new()
                        .rect([0.0, 0.0, w, h], Color::BLACK)
                        .rect([1.0, 1.0, w - 2.0, h - 2.0], track)
                        .rect([1.0, (h - level).min(h - 2.0), w - 2.0, level.max(1.0) - 1.0], fill)
                        .rect([1.0, (h - level).min(h - 2.0), 1.0, level.max(1.0) - 1.0], fill.mix(Color::WHITE, 0.45)),
                    Theme::Mono => {
                        // Ticks from the bottom up: lit ones are in use.
                        let mut shape = Shape::new();
                        let mut y = h - 1.0;
                        while y >= 0.0 {
                            shape = shape.rect([0.0, y, w, 1.0], if h - y <= level { fill } else { track });
                            y -= 3.0;
                        }
                        shape
                    }
                }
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
                .child(text(ghz(clock)).key("clock").font(skin.small()).color(skin.text)),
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
