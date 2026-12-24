//! Readings as pictures: graphs of the last minutes and of the day, rings, and columns of cores.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use rune::{Color, El, LineCap, Shape, ShapeGradient, Tx, col, el, row, text};

use super::{Ui, aqua};
use super::platinum::{column, well};
use super::skin::{Skin, hex};
use crate::config::Theme;
use crate::engine::{Core, known};
use crate::frame::{HISTORY, Series, ghz, scale};
use crate::history::Minute;
use crate::mac::{tick_name, utc_offset};

/// How a graph sits on its page.
#[derive(Clone, Copy, PartialEq)]
pub enum Fit {
    /// Out to the edges of its card, with no rules.
    Tile,
    /// Beside its scale, with rules across it.
    Page,
    /// A small line beside a name.
    Spark,
}

/// History over the last [`HISTORY`] samples. The first series has a wash under its line. Pointing
/// at any graph takes every reading on screen back to that moment, and all of them mark it.
pub fn graph(ui: &Ui, skin: &Skin, key: &'static str, series: &'static [Series], fit: Fit) -> El {
    let mut lines: Vec<Vec<f32>> = ui.frame.iter().flat_map(|f| series.iter().map(|&s| f.line(s, HISTORY))).collect();
    let bounds = scale(series, lines.iter().flatten().copied());
    // Activity Monitor's own graph: the system's share in red, at the foot of the columns.
    let stacked = skin.aqua_look() && series == [Series::Cpu];
    if stacked {
        lines.extend(ui.frame.iter().map(|f| (0..f.samples().min(HISTORY)).rev().map(|back| f.back(back).cpu_system).collect()));
    }
    let name = series.iter().map(|s| s.name()).collect::<Vec<_>>().join(" and ");
    plot(skin, key, lines, bounds, HISTORY, ui.back, fit, stacked)
        .role("img")
        .label(format!("{name} over the last {HISTORY} readings"))
        .on_pointer_move_local(|ui: &mut Ui, at, _: &mut Tx| ui.rewind(Some(points_back(at.x, at.w, HISTORY))))
        .on_hover_change(|ui: &mut Ui, inside, _: &mut Tx| {
            if !inside {
                ui.rewind(None);
            }
        })
}

/// The saved history. Pointing at it picks the minute the page describes.
pub fn day_graph(ui: &Ui, skin: &Skin, series: &[Series], points: &[Option<&Minute>], label: String) -> El {
    // Minutes with no reading stay gaps.
    let lines: Vec<Vec<f32>> =
        series.iter().map(|&s| points.iter().map(|m| m.map_or(f32::NAN, |m| m.read(s))).collect()).collect();
    let bounds = scale(series, lines.iter().flatten().copied());
    let count = points.len();
    plot(skin, "day-graph", lines, bounds, count, ui.day_back, Fit::Page, false)
        .role("img")
        .label(label)
        .on_pointer_move_local(move |ui: &mut Ui, at, _: &mut Tx| ui.rewind_day(Some(points_back(at.x, at.w, count))))
        .on_hover_change(|ui: &mut Ui, inside, _: &mut Tx| {
            if !inside {
                ui.rewind_day(None);
            }
        })
}

/// How many points back from the newest `x` is, on a graph `width` wide that has `count` of them.
fn points_back(x: f32, width: f32, count: usize) -> usize {
    ((1.0 - x / width.max(1.0)).clamp(0.0, 1.0) * (count - 1) as f32).round() as usize
}

#[allow(clippy::too_many_arguments)]
fn plot(skin: &Skin, key: &'static str, lines: Vec<Vec<f32>>, bounds: (f32, f32), span: usize, back: Option<usize>, fit: Fit, stacked: bool) -> El {
    let look = *skin;
    el().key(key).w_full().shape_with(move |size, _| {
        match look.theme {
            Theme::Aqua => aqua::blocks(size, &lines, bounds, span, back, stacked),
            Theme::Classic => stepped(size, &lines, bounds, span, back, fit),
            Theme::Native | Theme::Bondi => smooth(&look, size, &lines, bounds, span, back, fit),
        }
    })
}

/// The macOS theme's graph: a line over a wash that fades towards the floor.
fn smooth(skin: &Skin, [w, h]: [f32; 2], lines: &[Vec<f32>], (low, high): (f32, f32), span: usize, back: Option<usize>, fit: Fit) -> Shape {
    let x = |back: usize| w - back as f32 * w / (span - 1) as f32;
    let y = |v: f32| h - 1.0 - ((v - low) / (high - low)).clamp(0.0, 1.0) * (h - 4.0);
    let mut shape = Shape::new();
    if fit == Fit::Page {
        shape = [0.0, 0.5, 1.0].iter().fold(shape, |shape, at| shape.rect([0.0, (at * (h - 1.0)).round(), w, 1.0], skin.hairline));
    }
    let width = if fit == Fit::Page { 1.75 } else { 1.5 };
    for (n, line) in lines.iter().enumerate().rev() {
        let color = skin.series[n];
        for run in runs(line) {
            let points: Vec<[f32; 2]> = run.iter().map(|&(i, v)| [x(line.len() - 1 - i), y(v)]).collect();
            if n == 0 && points.len() > 1 {
                let mut area = points.clone();
                area.extend([[points[points.len() - 1][0], h], [points[0][0], h]]);
                // From the top of the line, so a low line has as strong a wash as a high one.
                let top = points.iter().map(|p| p[1]).fold(h, f32::min);
                shape = shape.fill_gradient(area, ShapeGradient::linear([0.0, top], [0.0, h], [(0.0, color.alpha(0.3)), (1.0, color.alpha(0.03))]));
            }
            shape = shape.stroke(points, width, color);
        }
    }
    let Some(back) = back else { return shape };
    // The moment on show: a line down every graph, and a bead where each series crosses it.
    let at = x(back).round().clamp(0.0, w - 1.0);
    shape = shape.rect([at, 0.0, 1.0, h], skin.dim);
    let paper = if skin.dark { hex(0x1e1e1e) } else { Color::WHITE };
    for (n, v) in then(lines, back) {
        let top = y(v) - 4.0;
        shape = shape.rounded_rect([at - 3.5, top, 8.0, 8.0], 4.0, paper).rounded_rect([at - 2.0, top + 1.5, 5.0, 5.0], 2.5, skin.series[n]);
    }
    shape
}

/// Classic's graph: whole-point columns in a sunken well, with nothing smoothed.
fn stepped([w, h]: [f32; 2], lines: &[Vec<f32>], (low, high): (f32, f32), span: usize, back: Option<usize>, fit: Fit) -> Shape {
    const INKS: [u32; 3] = [0x333399, 0xcc5500, 0x118888];
    let (wide, tall) = ((w - 4.0).floor().max(1.0), (h - 4.0).floor().max(1.0));
    let mut shape = well(Shape::new(), [0.0, 0.0, w, h]);
    if fit != Fit::Spark {
        shape = (1..4).fold(shape, |shape, i| shape.rect([2.0, 2.0 + (tall * i as f32 / 4.0).round(), wide, 1.0], hex(0xdddddd)));
    }
    let level = |v: f32| ((v - low) / (high - low)).clamp(0.0, 1.0);
    let row = |v: f32| 2.0 + tall - 1.0 - (level(v) * (tall - 3.0)).round();
    // The columns that share a height, as (first, past the last, row). Few rectangles say it all.
    let steps = |line: &[f32]| {
        let mut steps: Vec<(f32, f32, f32)> = Vec::new();
        for column in 0..wide as usize {
            let point = (column as f32 * span as f32 / wide) as usize;
            let v = (point + line.len()).checked_sub(span).and_then(|i| line.get(i)).copied().unwrap_or(f32::NAN);
            if !v.is_finite() {
                continue;
            }
            let (at, y) = (2.0 + column as f32, row(v));
            match steps.last_mut() {
                Some(last) if last.1 == at && last.2 == y => last.1 = at + 1.0,
                _ => steps.push((at, at + 1.0, y)),
            }
        }
        steps
    };
    let floor = 2.0 + tall;
    for (n, line) in lines.iter().enumerate() {
        let (steps, ink) = (steps(line), hex(INKS[n]));
        if n == 0 {
            shape = steps.iter().fold(shape, |shape, &(from, to, y)| shape.rect([from, y, to - from, floor - y], hex(0xccccff)));
        }
        let mut before: Option<(f32, f32)> = None;
        for &(from, to, y) in &steps {
            shape = shape.rect([from, y, to - from, 1.0], ink);
            if let Some((_, was)) = before.filter(|&(end, _)| end == from) {
                shape = shape.rect([from, y.min(was), 1.0, (y - was).abs() + 1.0], ink);
            }
            before = Some((to, y));
        }
    }
    let Some(back) = back else { return shape };
    let at = (2.0 + wide - 1.0 - back as f32 * (wide - 1.0) / (span - 1) as f32).round();
    shape = shape.rect([at, 2.0, 1.0, tall], Color::BLACK);
    then(lines, back).into_iter().fold(shape, |shape, (n, v)| {
        shape.rect([at - 2.0, row(v) - 2.0, 5.0, 5.0], Color::BLACK).rect([at - 1.0, row(v) - 1.0, 3.0, 3.0], hex(INKS[n]))
    })
}

/// Each line's reading `back` points ago, for those that have one.
pub fn then(lines: &[Vec<f32>], back: usize) -> Vec<(usize, f32)> {
    lines.iter().enumerate().filter_map(|(n, line)| Some((n, line[line.len().checked_sub(back + 1)?])).filter(|(_, v)| v.is_finite())).collect()
}

/// Splits a line at its missing readings.
fn runs(line: &[f32]) -> Vec<Vec<(usize, f32)>> {
    let points: Vec<(usize, f32)> = line.iter().copied().enumerate().collect();
    points.split(|(_, v)| !v.is_finite()).filter(|run| !run.is_empty()).map(<[_]>::to_vec).collect()
}

/// A graph with its scale at the right and its times along the foot.
pub fn framed(skin: &Skin, height: f32, graph: El, (low, high): (f32, f32), series: Series, foot: El) -> El {
    // Room for "999 MB/s".
    const GUTTER: f32 = 50.0;
    // A short graph has no room to name its middle.
    let marks: &[f32] = if height > 80.0 { &[0.0, 0.5, 1.0] } else { &[0.0, 1.0] };
    let label = |share: f32| {
        let words = text(series.words(high + (low - high) * share)).key("words").font(skin.font(10.0, 400.0)).color(skin.dim);
        // Centred on its rule.
        row().key(format!("mark{share}")).absolute(0.0, share * (height - 1.0) - 7.0).w(GUTTER).h(14.0).center_y().justify_end().child(words)
    };
    col()
        .key("framed")
        .w_full()
        .gap(5.0)
        .child(
            row()
                .key("plot")
                .w_full()
                .child(row().key("graph-cell").grow(1.0).flex_basis(0.0).min_w(0.0).child(graph.h(height)))
                .child(el().key("scale").w(GUTTER).h(height).a11y_hidden().children(marks.iter().map(|&share| label(share)))),
        )
        .child(row().key("foot-row").w_full().pr(GUTTER).child(foot.grow(1.0).flex_basis(0.0).min_w(0.0)))
}

/// "4 min ago", "2 min ago", "Now".
pub fn minutes_foot(skin: &Skin, secs: u32) -> El {
    let ago = |secs: u32| if secs < 100 { format!("{secs} sec ago") } else { format!("{} min ago", (secs as f32 / 60.0).round()) };
    let label = |key: &'static str, words: String| text(words).key(key).font(skin.font(10.0, 400.0)).color(skin.dim);
    row().key("foot").justify_between().child(label("then", ago(secs))).child(label("half", ago(secs / 2))).child(label("now", "Now".into()))
}

/// The hours or days of the `hours` up to `end`, each under the moment it names.
pub fn hours_foot(skin: &Skin, end: u64, hours: u32) -> El {
    // Few enough to read, and on round hours of the clock on the wall.
    let step = match hours {
        0..=8 => 2,
        9..=36 => 6,
        37..=192 => 24,
        _ => 24 * (hours as u64 / 24).div_ceil(7),
    } * 3600;
    let (start, wall) = (end - u64::from(hours) * 3600, utc_offset(end));
    let first = (start as i64 + wall).div_euclid(step as i64) as u64 + 1;
    let mut foot = el().key("foot").h(13.0);
    for at in (first..).map(|n| (n * step) as i64 - wall).take_while(|&at| at < end as i64) {
        let share = (at as u64 - start) as f32 / (end - start) as f32;
        if share < 0.95 {
            let name = tick_name(at as u64, step >= 24 * 3600);
            foot = foot.child(row().key(format!("tick{at}")).absolute_frac(share, 0.0).w(0.0).justify_center().child(text(name).key("name").font(skin.font(10.0, 400.0)).color(skin.dim)));
        }
    }
    foot
}

/// Parts of a whole round a ring, with a reading in the middle. A dial is a ring open at the bottom,
/// and `limit` marks where on it trouble starts.
pub fn ring(skin: &Skin, key: &'static str, size: f32, dial: bool, parts: Vec<(f32, Color)>, limit: Option<f32>, middle: El) -> El {
    let (track, ink) = (skin.track, skin.text);
    let thick = (size * 0.1).max(4.0);
    let face = col().key(key).size(size, size).center().child(middle);
    // A whole ring's track is the element's own border, which has no seam.
    let face = if dial { face } else { face.radius(size / 2.0).border(thick, track) };
    face.shape_with(move |[w, h], _| {
        let (centre, radius) = ([w / 2.0, h / 2.0], (w.min(h) - thick) / 2.0);
        let (start, sweep) = if dial { (0.75 * PI, 1.5 * PI) } else { (-FRAC_PI_2, TAU) };
        let arc = |r: f32, from: f32, to: f32| arc(centre, r, start + from * sweep, start + to * sweep);
        let band = |shape: Shape, from: f32, to: f32, color: Color| {
            // In halves that overlap a little: a band that closes on itself is no simple outline.
            let middle = (from + to) / 2.0;
            [(from, middle + 0.002), (middle, to)].into_iter().fold(shape, |shape, (from, to)| {
                let outer = arc(radius + thick / 2.0, from, to).into_iter();
                shape.fill(outer.chain(arc(radius - thick / 2.0, from, to).into_iter().rev()).collect::<Vec<_>>(), color)
            })
        };
        let mut shape = if dial { band(Shape::new(), 0.0, 1.0, track) } else { Shape::new() };
        // Neighbours keep a sliver of track between them.
        let gap = if parts.len() > 1 { 1.5 / (radius * sweep) } else { 0.0 };
        let mut from = 0.0;
        for &(share, color) in &parts {
            let to = (from + share.clamp(0.0, 1.0)).min(1.0);
            if to - from > gap + 0.004 {
                shape = band(shape, from, to - gap, color);
            }
            from = to;
        }
        let Some(limit) = limit else { return shape };
        shape.line(arc(radius - thick / 2.0 - 2.0, limit, limit)[0], arc(radius + thick / 2.0 + 1.0, limit, limit)[0], 1.5, LineCap::Butt, ink)
    })
}

/// Points along a circle from one angle to another, in radians clockwise from three o'clock.
pub fn arc(centre: [f32; 2], r: f32, from: f32, to: f32) -> Vec<[f32; 2]> {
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
    let (theme, track, fill) = (skin.theme, skin.track, skin.series[0]);
    let mut groups = row().key("cores").w_full().gap(14.0);
    for cluster in cores.chunk_by(|a, b| a.kind() == b.kind()) {
        let bars = cluster.iter().enumerate().map(|(i, core)| {
            let used = known(core.usage).unwrap_or(0.0).clamp(0.0, 100.0) / 100.0;
            let bar = el().key(format!("core{i}")).grow(1.0).flex_basis(0.0).h(height);
            match theme {
                Theme::Aqua => return bar.shape_with(move |size, _| aqua::column(size, used)),
                Theme::Classic => return bar.shape_with(move |size, _| column(Shape::new(), size, used, fill)),
                Theme::Native | Theme::Bondi => {}
            }
            bar.radius(4.0).clip_rounded(4.0).fill(track).shape_with(move |[w, h], _| {
                let level = (h * used).round();
                Shape::new().rounded_rect_corners([0.0, h - level, w, level], [2.0, 2.0, 0.0, 0.0], fill)
            })
        });
        let clock = cluster.iter().filter_map(|c| known(c.mhz)).reduce(f32::max).unwrap_or(f32::NAN);
        let name = format!("{} {}", cluster.len(), cluster_name(cluster[0].kind(), cores));
        groups = groups.child(
            col()
                .key(name.clone())
                .role("group")
                .label(format!("{name} cores"))
                .grow(cluster.len() as f32)
                .flex_basis(0.0)
                .min_w(0.0)
                .gap(6.0)
                .child(row().key("bars").w_full().gap(3.0).children(bars))
                .child(
                    // One line tall, so a clock with no room beside the name wraps out of sight.
                    row()
                        .key("caption")
                        .w_full()
                        .h(16.0)
                        .flex_wrap()
                        .justify_between()
                        .clip_rounded(0.0)
                        .child(text(name).key("name").font(skin.small()).color(skin.text))
                        .child(text(ghz(clock)).key("clock").font(skin.small()).color(skin.dim)),
                ),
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
