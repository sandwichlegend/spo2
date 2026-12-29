//! Readings as pictures: graphs of the last minutes and of the day, and columns of cores.

use rune::{Color, El, Phase, Shape, ShapeGradient, Tx, col, el, row, text};

use super::{Ui, aqua, aqua_lcd};
use super::memory::srgb_over;
use super::platinum::{column, well};
use super::skin::{Skin, hex};
use crate::config::Theme;
use crate::engine::{Core, known};
use crate::frame::{HISTORY, Series, ghz, scale};
use crate::history::Minute;
use crate::times::{tick_name, utc_offset};

/// How a graph sits on its page.
#[derive(Clone, Copy, PartialEq)]
pub enum Fit {
    /// Out to the edges of its card, with no rules.
    Tile,
    /// Beside its scale, with rules across it.
    Page,
}

/// History over the last [`HISTORY`] samples. The first series has a wash under its line. Pointing
/// at any graph takes every reading on screen back to that moment, and all of them mark it.
pub fn graph(ui: &Ui, skin: &Skin, key: &'static str, series: &'static [Series], fit: Fit) -> El {
    let source = ui.source();
    let lines: Vec<Vec<f32>> = source.iter().flat_map(|f| series.iter().map(|&s| f.line(s, HISTORY))).collect();
    let bounds = scale(series, lines.iter().flatten().copied());
    let back = ui.back_pos();
    let name = series.iter().map(|s| s.name()).collect::<Vec<_>>().join(" and ");
    let data = PlotData { lines, colors: None, bounds, span: HISTORY };
    let plot = plot(skin, key, data, back, fit).role("img").label(format!("{name} over the last {HISTORY} readings"));
    pointing(ui, plot, HISTORY, move |ui, back| ui.point(series, back))
}

/// Tells `act` how many of `count` points back the pointer is, and when it leaves. A finger says so by moving
/// sideways, as up and down scrolls the page.
pub fn pointing(ui: &Ui, plot: El, count: usize, act: impl Fn(&mut Ui, Option<usize>) + Clone + 'static) -> El {
    if ui.touch() {
        return plot
            .on_drag(move |ui: &mut Ui, drag, _: &mut Tx| {
                #[cfg(target_os = "ios")]
                let before = (ui.back, ui.day_back);
                act(ui, (drag.phase != Phase::Up).then(|| points_back(drag.x, drag.w, count)));
                #[cfg(target_os = "ios")]
                if drag.phase != Phase::Up && before != (ui.back, ui.day_back) {
                    crate::mac::tick();
                }
            })
            .touch_drag_axis(true);
    }
    let left = act.clone();
    plot.on_pointer_move_local(move |ui: &mut Ui, at, _: &mut Tx| act(ui, Some(points_back(at.x, at.w, count)))).on_hover_change(move |ui: &mut Ui, inside, _: &mut Tx| {
        if !inside {
            left(ui, None);
        }
    })
}

/// The saved history. Pointing at it picks the minute the page describes.
pub fn day_graph(
    ui: &Ui,
    skin: &Skin,
    series: &[Series],
    points: &[Option<&Minute>],
    label: String,
    colors: Option<Vec<Color>>,
) -> El {
    // Minutes with no reading stay gaps.
    let lines: Vec<Vec<f32>> =
        series.iter().map(|&s| points.iter().map(|m| m.map_or(f32::NAN, |m| m.read(s))).collect()).collect();
    let bounds = scale(series, lines.iter().flatten().copied());
    let count = points.len();
    let data = PlotData { lines, colors, bounds, span: count };
    pointing(ui, plot(skin, "day-graph", data, ui.day_back, Fit::Page).role("img").label(label), count, Ui::rewind_day)
}

struct PlotData {
    lines: Vec<Vec<f32>>,
    colors: Option<Vec<Color>>,
    bounds: (f32, f32),
    span: usize,
}

/// How many points back from the newest `x` is, on a graph `width` wide that has `count` of them.
fn points_back(x: f32, width: f32, count: usize) -> usize {
    ((1.0 - x / width.max(1.0)).clamp(0.0, 1.0) * (count - 1) as f32).round() as usize
}

fn plot(skin: &Skin, key: &'static str, data: PlotData, back: Option<usize>, fit: Fit) -> El {
    let look = *skin;
    let drawn = move |[w, h]: [f32; 2], _: _| match look.theme {
        Theme::Classic => stepped(
            well(Shape::new(), [0.0, 0.0, w, h]),
            [2.0, 2.0, w - 4.0, h - 4.0],
            &data.lines,
            data.colors.as_deref(),
            data.bounds,
            data.span,
            back,
        ),
        _ => smooth(&look, [w, h], &data, back, fit),
    };
    if skin.aqua_look() {
        return aqua::pane(el().key("lines").shape_with(drawn)).key(key).w_full();
    }
    el().key(key).w_full().shape_with(drawn)
}

/// Splits a contiguous run of colored points into same-color polylines sharing boundary vertices,
/// so color changes leave no gap.
pub(crate) fn color_runs(points: &[([f32; 2], Color)]) -> Vec<(Color, Vec<[f32; 2]>)> {
    let mut out: Vec<(Color, Vec<[f32; 2]>)> = Vec::new();
    for pair in points.windows(2) {
        let (a, (b, color)) = (pair[0].0, pair[1]);
        match out.last_mut() {
            Some((c, seg)) if *c == color => seg.push(b),
            _ => out.push((color, vec![a, b])),
        }
    }
    out
}

/// Instrument's graph, and Aqua's: a line over a wash that fades towards the floor.
fn smooth(skin: &Skin, [w, h]: [f32; 2], data: &PlotData, back: Option<usize>, fit: Fit) -> Shape {
    let (lines, colors, (low, high), span) = (&data.lines, data.colors.as_deref(), data.bounds, data.span);
    let x = |back: usize| w - back as f32 * w / (span - 1) as f32;
    let y = |v: f32| h - 1.0 - ((v - low) / (high - low)).clamp(0.0, 1.0) * (h - 4.0);
    let mut shape = Shape::new();
    if fit == Fit::Page {
        shape = [0.0, 0.5, 1.0].iter().fold(shape, |shape, at| shape.rect([0.0, (at * (h - 1.0)).round(), w, 1.0], skin.hairline));
    }
    let width = if fit == Fit::Page { 1.75 } else { 1.5 };
    for (n, line) in lines.iter().enumerate().rev() {
        let point_colors = (n == 0).then_some(colors).flatten();
        let fallback = skin.series[n];
        for run in runs(line) {
            let colored: Vec<([f32; 2], Color)> = run
                .iter()
                .map(|&(i, v)| ([x(line.len() - 1 - i), y(v)], point_colors.and_then(|c| c.get(i).copied()).unwrap_or(fallback)))
                .collect();
            // From the top of the line, so a low line has as strong a wash as a high one.
            let top = colored.iter().map(|(p, _)| p[1]).fold(h, f32::min);
            for (color, points) in color_runs(&colored) {
                if n == 0 && points.len() > 1 {
                    let mut area = points.clone();
                    area.extend([[points[points.len() - 1][0], h], [points[0][0], h]]);
                    shape = shape.fill_gradient(
                        area,
                        ShapeGradient::linear([0.0, top], [0.0, h], [(0.0, color.alpha(0.3)), (1.0, color.alpha(0.03))]),
                    );
                }
                shape = shape.stroke(points, width, color);
            }
        }
    }
    let Some(back) = back else { return shape };
    // The moment on show: a line down every graph, and a bead where each series crosses it.
    let at = x(back).round().clamp(0.0, w - 1.0);
    shape = shape.rect([at, 0.0, 1.0, h], skin.dim);
    let paper = if skin.dark { hex(0x1e1e1e) } else { Color::WHITE };
    for (n, v) in then(lines, back) {
        let top = y(v) - 4.0;
        let color = if n == 0 {
            colors.and_then(|c| lines[0].len().checked_sub(back + 1).and_then(|i| c.get(i).copied())).unwrap_or(skin.series[0])
        } else {
            skin.series[n]
        };
        shape = shape.rounded_rect([at - 3.5, top, 8.0, 8.0], 4.0, paper).rounded_rect([at - 2.0, top + 1.5, 5.0, 5.0], 2.5, color);
    }
    shape
}

/// Classic's graph: whole-point columns on white, with nothing smoothed. `colors` are the first line's, a reading each.
pub fn stepped(shape: Shape, [left, top, w, h]: [f32; 4], lines: &[Vec<f32>], colors: Option<&[Color]>, (low, high): (f32, f32), span: usize, back: Option<usize>) -> Shape {
    const INKS: [u32; 3] = [0x333399, 0xcc5500, 0x118888];
    let (wide, tall) = (w.floor().max(1.0), h.floor().max(1.0));
    let mut shape = (1..4).fold(shape, |shape, i| shape.rect([left, top + (tall * i as f32 / 4.0).round(), wide, 1.0], hex(0xdddddd)));
    let level = |v: f32| ((v - low) / (high - low)).clamp(0.0, 1.0);
    let row = |v: f32| top + tall - 1.0 - (level(v) * (tall - 3.0)).round();
    let ink = |n: usize, i: usize| colors.filter(|_| n == 0).and_then(|c| c.get(i).copied()).unwrap_or(hex(INKS[n]));
    // The columns that share a height and a colour, as (first, past the last, row, colour). Few rectangles say it all.
    let steps = |n: usize, line: &[f32]| {
        let mut steps: Vec<(f32, f32, f32, Color)> = Vec::new();
        for column in 0..wide as usize {
            let point = (column as f32 * span as f32 / wide) as usize;
            let Some(i) = (point + line.len()).checked_sub(span).filter(|&i| line.get(i).is_some_and(|v| v.is_finite())) else { continue };
            let (at, y, ink) = (left + column as f32, row(line[i]), ink(n, i));
            match steps.last_mut() {
                Some(last) if last.1 == at && last.2 == y && last.3 == ink => last.1 = at + 1.0,
                _ => steps.push((at, at + 1.0, y, ink)),
            }
        }
        steps
    };
    let floor = top + tall;
    for (n, line) in lines.iter().enumerate() {
        let steps = steps(n, line);
        if n == 0 {
            shape = steps.iter().fold(shape, |shape, &(from, to, y, ink)| {
                shape.rect([from, y, to - from, floor - y], if colors.is_some() { srgb_over(ink, 0.25, Color::WHITE) } else { hex(0xccccff) })
            });
        }
        let mut before: Option<(f32, f32)> = None;
        for &(from, to, y, ink) in &steps {
            shape = shape.rect([from, y, to - from, 1.0], ink);
            if let Some((_, was)) = before.filter(|&(end, _)| end == from) {
                shape = shape.rect([from, y.min(was), 1.0, (y - was).abs() + 1.0], ink);
            }
            before = Some((to, y));
        }
    }
    let Some(back) = back else { return shape };
    let at = (left + wide - 1.0 - back as f32 * (wide - 1.0) / (span - 1) as f32).round();
    shape = shape.rect([at, top, 1.0, tall], Color::BLACK);
    then(lines, back).into_iter().fold(shape, |shape, (n, v)| {
        let i = lines[n].len() - 1 - back;
        shape.rect([at - 2.0, row(v) - 2.0, 5.0, 5.0], Color::BLACK).rect([at - 1.0, row(v) - 1.0, 3.0, 3.0], ink(n, i))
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

/// One column per core, grouped by cluster, with each cluster's name and clock.
pub fn cores(skin: &Skin, cores: &[Core], height: f32) -> El {
    let (theme, track, fill) = (skin.theme, skin.track, skin.series[0]);
    let mut groups = row().key("cores").w_full().gap(14.0);
    for cluster in cores.chunk_by(|a, b| a.kind() == b.kind()) {
        let bars = cluster.iter().enumerate().map(|(i, core)| {
            let used = known(core.usage).unwrap_or(0.0).clamp(0.0, 100.0) / 100.0;
            let bar = el().key(format!("core{i}")).grow(1.0).flex_basis(0.0).h(height);
            match theme {
                Theme::Aqua => return bar.shape_with(move |size, _| aqua_lcd::level(Shape::new(), size, used)),
                Theme::Classic => return bar.shape_with(move |size, _| column(Shape::new(), size, used, fill)),
                Theme::Instrument => {}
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
                        .h(if skin.framed() { 13.0 } else { 16.0 })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_runs_shares_boundary_points_without_gaps() {
        let (g, a, r) = (hex(0x46c39a), hex(0xffb256), hex(0xf0605f));
        let pts = [([0.0, 10.0], g), ([1.0, 11.0], g), ([2.0, 20.0], a), ([3.0, 30.0], r), ([4.0, 12.0], g)];
        let segs = color_runs(&pts);
        assert_eq!(segs.len(), 4);
        assert_eq!(segs[0], (g, vec![[0.0, 10.0], [1.0, 11.0]]));
        assert_eq!(segs[1], (a, vec![[1.0, 11.0], [2.0, 20.0]]));
        assert_eq!(segs[2], (r, vec![[2.0, 20.0], [3.0, 30.0]]));
        assert_eq!(segs[3], (g, vec![[3.0, 30.0], [4.0, 12.0]]));
        for pair in segs.windows(2) {
            assert_eq!(pair[0].1.last(), pair[1].1.first());
        }
    }
}
