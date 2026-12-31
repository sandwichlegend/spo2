//! The dark Instrument oscilloscope display: channels, waveforms, gauge, sensor strip, offline and metric displays.

use rune::{Align, Color, El, Shadow, Shape, TextStyle, Tx, col, el, row, text};

use super::glyphs::{self, glyph};
use crate::config::MemoryGraph;
use crate::engine::{Snapshot, known};
use crate::frame::{HISTORY, Series, scale};
use crate::times::clock_time;
use crate::ui::charts::color_runs;
use crate::ui::memory::pressure_color;
use crate::ui::pages::{self, heat_ink};
use crate::ui::readout::{self, DISK, Kind, NET, Silence, sample_time, silence, TOUCH, part, tracked};
use crate::ui::skin::{Skin, hex};
use crate::ui::{Channel, Page, Ui};

const SCREEN_TOP: u32 = 0x122329;
const SCREEN_BOT: u32 = 0x081217;
pub(in crate::ui) const SCREEN_INK: u32 = 0xeef9ff;
const SCREEN_BRAND: u32 = 0xd9ebef;
pub(in crate::ui) const SCREEN_MUT: u32 = 0xa2b6bf;

struct ChannelSpec {
    caption: &'static str,
    name: &'static str,
    series: &'static [Series],
    page: Page,
    color: u32,
}

impl Channel {
    fn spec(self) -> ChannelSpec {
        match self {
            Channel::Cpu => ChannelSpec { caption: "CPU", name: "CPU", series: &[Series::Cpu], page: Page::Cpu, color: 0x55efd0 },
            Channel::Memory => ChannelSpec { caption: "MEMORY", name: "Memory", series: &[Series::Memory], page: Page::Memory, color: 0x72c0ff },
            Channel::Pressure => ChannelSpec { caption: "PRESSURE", name: "Pressure", series: &[Series::Pressure], page: Page::Memory, color: 0x46c39a },
            Channel::Gpu => ChannelSpec { caption: "GPU", name: "GPU", series: &[Series::Gpu], page: Page::Gpu, color: 0xe3acff },
            Channel::Heat => ChannelSpec { caption: "HEAT", name: "Heat", series: &[Series::Temperature], page: Page::Sensors, color: 0xffc27a },
        }
    }

    pub fn name(self) -> &'static str { self.spec().name }
    pub fn series(self) -> Series { self.spec().series[0] }
    pub fn plotted(self) -> &'static [Series] { self.spec().series }
    pub fn page(self) -> Page { self.spec().page }
    pub fn color(self) -> Color { hex(self.spec().color) }

    /// Its colour for this sample. Pressure has one for each level.
    fn ink(self, s: &Snapshot) -> Color { if self == Channel::Pressure { pressure_color(s.memory_pressure, true) } else { self.color() } }

    /// A colour for each reading on its graph, where they differ.
    fn inks(self, ui: &Ui) -> Option<Vec<Color>> { (self == Channel::Pressure).then(|| pressure_inks(ui)) }

    /// The channels available for this sample: CPU, Memory, plus GPU, else Heat, else just two.
    pub fn available(ui: &Ui, s: &Snapshot) -> Vec<Channel> {
        // Servers tell no share, only a level at most.
        let pressed = ui.config.memory_glance == MemoryGraph::Pressure && ui.source().is_some_and(|f| f.has_pressure_percent());
        let mut list = vec![Channel::Cpu, if pressed { Channel::Pressure } else { Channel::Memory }];
        if known(s.gpu_usage).is_some() {
            list.push(Channel::Gpu);
        } else if known(s.cpu_temp).is_some() {
            list.push(Channel::Heat);
        }
        list
    }

    /// The reading and its unit.
    pub fn parts(self, s: &Snapshot) -> (String, &'static str) {
        match known(self.series().read(s)) {
            Some(n) if self == Channel::Heat => (format!("{n:.0}"), "°"),
            Some(n) => (format!("{n:.0}"), "%"),
            None => ("–".into(), ""),
        }
    }

    pub fn value(self, s: &Snapshot) -> String {
        let (n, u) = self.parts(s);
        format!("{n}{u}")
    }

    pub fn fraction(self, s: &Snapshot) -> f32 {
        match known(self.series().read(s)) {
            Some(n) if self == Channel::Heat => (n - 20.0) / 80.0,
            Some(n) => n / 100.0,
            None => 0.0,
        }
        .clamp(0.0, 1.0)
    }
}

/// The colour of each of the last minutes' pressure levels, on the glass.
pub(in crate::ui) fn pressure_inks(ui: &Ui) -> Vec<Color> {
    ui.source().map(|f| f.pressure_levels(HISTORY).into_iter().map(|level| pressure_color(level, true)).collect()).unwrap_or_default()
}

fn grid_ink() -> Color { hex(0x96bac3).alpha(0.08) }
fn inner_rule() -> Color { hex(0xb0d4dc).alpha(0.14) }
fn gauge_bg() -> Color { hex(0xc1dce5).alpha(0.14) }
pub(in crate::ui) fn mono(size: f32, weight: f32) -> TextStyle { TextStyle::new(size, weight).mono().lh(size * 1.3).features("'tnum' 1") }
/// Laid over the whole of its parent.
pub(in crate::ui) fn over(key: &'static str) -> El { el().key(key).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).a11y_hidden() }

/// The glass: sunk into the window by a dark rim and an inner shadow, with light on its lower edge.
pub(in crate::ui) fn screen_box(skin: &Skin, key: &'static str, radius: f32, inner: El) -> El {
    let rim = if skin.dark { Color::WHITE.alpha(0.11) } else { Color::BLACK.alpha(0.11) };
    let shadow = |y: f32, blur: f32, spread: f32, inset: bool, color: Color| Shadow { x: 0.0, y, blur, spread, color, inset };
    inner
        .key(key)
        .w_full()
        .radius(radius)
        .fill(hex(SCREEN_BOT))
        .linear_gradient(145f32.to_radians(), [(0.0, hex(SCREEN_TOP)), (0.7, hex(SCREEN_BOT)), (1.0, hex(SCREEN_BOT))])
        .box_shadow(shadow(0.0, 0.0, 1.0, true, Color::BLACK.alpha(0.6)))
        .box_shadow(shadow(1.0, 6.0, 0.0, true, Color::BLACK.alpha(0.6)))
        .box_shadow(shadow(1.0, 1.0, 0.0, false, Color::WHITE.alpha(0.2)))
        .box_shadow(shadow(0.0, 0.0, 0.75, false, rim))
}

/// One line of readings, filled down to the foot of its box.
#[derive(Clone)]
pub(in crate::ui) struct Trace {
    pub line: Vec<f32>,
    pub bounds: (f32, f32),
    pub color: Color,
    pub colors: Option<Vec<Color>>,
    pub width: f32,
    pub fill: f32,
}

impl Trace {
    /// Where a reading `back` samples ago stands in a box of `w` by `h`.
    fn point(&self, back: usize, [w, h]: [f32; 2]) -> Option<[f32; 2]> {
        let v = self.line.len().checked_sub(back + 1).and_then(|i| self.line.get(i)).copied().filter(|v| v.is_finite())?;
        let (low, high) = self.bounds;
        Some([x_at(back, w), h * (1.0 - ((v - low) / (high - low).max(1e-6)).clamp(0.0, 1.0))])
    }

    pub(in crate::ui) fn color_at(&self, back: usize) -> Color {
        self.colors
            .as_deref()
            .and_then(|c| self.line.len().checked_sub(back + 1).and_then(|i| c.get(i).copied()))
            .unwrap_or(self.color)
    }

    pub fn draw(&self, shape: Shape, size: [f32; 2]) -> Shape { self.draw_only(shape, size, None) }

    pub(in crate::ui) fn draw_only(&self, mut shape: Shape, size: [f32; 2], only: Option<Color>) -> Shape {
        let points: Vec<_> = (0..self.line.len())
            .rev()
            .map(|back| self.point(back, size).map(|p| (p, self.color_at(back))))
            .collect();
        for run in points.split(Option::is_none).filter(|run| run.len() > 1) {
            let run: Vec<([f32; 2], Color)> = run.iter().copied().flatten().collect();
            for (color, seg) in color_runs(&run) {
                if only.is_some_and(|want| want != color) {
                    continue;
                }
                if self.fill > 0.0 {
                    let mut area = seg.clone();
                    area.extend([[seg[seg.len() - 1][0], size[1]], [seg[0][0], size[1]]]);
                    shape = shape.fill(area, color.alpha(self.fill));
                }
                shape = shape.stroke(seg, self.width, color);
            }
        }
        shape
    }

    pub(in crate::ui) fn dot(&self, back: usize, size: [f32; 2], r: f32) -> Shape {
        match self.point(back, size) {
            Some([x, y]) => Shape::new().rounded_rect([x - r, y - r, r * 2.0, r * 2.0], r, self.color_at(back)),
            None => Shape::new(),
        }
    }
}

fn x_at(back: usize, w: f32) -> f32 { w - back as f32 * w / (HISTORY - 1) as f32 }

/// The upright line at the moment on show.
pub(in crate::ui) fn cursor(shape: Shape, back: Option<usize>, [w, h]: [f32; 2]) -> Shape {
    match back {
        Some(back) => shape.rect([x_at(back, w).round().clamp(0.0, w - 1.0), 0.0, 1.0, h], hex(SCREEN_MUT).alpha(0.45)),
        None => shape,
    }
}

pub fn graticule([w, h]: [f32; 2]) -> Shape {
    let mut shape = Shape::new();
    for i in 0..8 {
        shape = shape.rect([0.0, h * i as f32 / 8.0, w, 1.0], grid_ink());
    }
    for i in 0..12 {
        shape = shape.rect([w * i as f32 / 12.0, 0.0, 1.0, h], grid_ink());
    }
    shape.rect([0.0, h - 1.0, w, 1.0], inner_rule()).rect([w - 1.0, 0.0, 1.0, h], inner_rule())
}

/// A bar of fine teeth, lit up to `fraction` of its width.
fn gauge(fraction: f32, color: Color, height: f32) -> El {
    el().key("gauge").w_full().h(height).a11y_hidden().shape_with(move |[w, h], _| {
        let lit = fraction.clamp(0.0, 1.0) * w;
        (0..(w / 5.0).ceil() as usize).fold(Shape::new(), |shape, i| {
            let x = i as f32 * 5.0;
            let wide = (w - x).min(3.0);
            let shape = shape.rect([x, 0.0, wide, h], gauge_bg());
            if lit > x { shape.rect([x, 0.0, (lit - x).min(wide), h], color) } else { shape }
        })
    })
}

/// A reading in large figures, glowing a little.
pub(in crate::ui) fn figure(skin: &Skin, (num, unit): (String, &str), [size, tight, tracking, gap]: [f32; 4], color: Color) -> El {
    let lit = |words: El| words.color(color).text_shadow(0.0, 0.0, 26.0, color.alpha(0.18)).a11y_hidden();
    row()
        .key("value")
        .items_baseline()
        .child(lit(text(num).key("num").font(skin.font(size, 490.0).lh(size * tight).tracking(tracking))))
        .children((!unit.is_empty()).then(|| lit(text(unit.to_owned()).key("unit").pl(gap).font(skin.font(size * if unit == "°" { 0.9 } else { 0.47 }, 450.0).tracking(-1.0)))))
}

/// A channel's name. The arrow shows while the pointer is on the part that opens its page.
fn caption(words: &'static str, size: f32, tracking: f32, color: Color) -> El {
    row()
        .key("caption")
        .center_y()
        .gap(2.0)
        .child(text(words).key("words").font(mono(size, 550.0).tracking(tracking)).color(color).a11y_hidden())
        .child(glyph(&glyphs::RIGHT, size, color).group_opacity(0.0, 0.8))
}

pub(in crate::ui) fn screen_header(ui: &Ui, color: Color, show_meta: bool) -> El {
    let meta = |key: &'static str, words: String| text(words).key(key).font(mono(11.0, 400.0)).color(hex(SCREEN_MUT));
    row()
        .key("screen-head")
        .w_full()
        .h(36.0)
        .center_y()
        .gap(7.0)
        .child(glyph(&glyphs::PULSE, 20.0, color))
        .child(text("SpO₂").key("brand").font(mono(14.0, 600.0).tracking(0.2)).color(hex(SCREEN_BRAND)))
        .child(el().key("space").grow(1.0))
        .children(show_meta.then(|| meta("rate", format!("{} s / sample", ui.interval_secs())).mr(11.0)))
        .children(show_meta.then(|| meta("time", clock_time(sample_time(ui, ui.back_pos().unwrap_or(0)), true))))
}

pub(in crate::ui) fn scope_panel(ui: &Ui, series: &'static [Series], colors: Vec<Color>, compact: bool, height: f32, open_on_press: Option<Page>) -> El {
    scope_panel_colored(ui, series, colors, None, compact, height, open_on_press)
}

pub(in crate::ui) fn scope_panel_colored(
    ui: &Ui,
    series: &'static [Series],
    colors: Vec<Color>,
    point_colors: Option<Vec<Color>>,
    compact: bool,
    height: f32,
    open_on_press: Option<Page>,
) -> El {
    let lines: Vec<Vec<f32>> = ui.source().into_iter().flat_map(|f| series.iter().map(|&s| f.line(s, HISTORY))).collect();
    let bounds = scale(series, lines.iter().flatten().copied());
    let back = ui.back_pos();
    let tiny = if compact { 9.0 } else { 10.0 };
    let units = readout::times(ui, compact).into_iter().enumerate().map(|(i, label)| text(label).key(format!("t{i}")).font(mono(tiny, 400.0)).color(hex(SCREEN_MUT)));

    let pct_like = matches!(series[0], Series::Cpu | Series::Gpu | Series::Memory | Series::Pressure);
    let (gutter, gap) = match (pct_like, compact) {
        (true, true) => (21.0, 3.0),
        (true, false) => (34.0, 7.0),
        (false, true) => (46.0, 3.0),
        (false, false) => (62.0, 7.0),
    };
    // Each number is centred on its line, so the first and last reach past the plot.
    let y_scale = col()
        .key("scale")
        .pin(Some(-gutter - 9.0), Some(-7.0), None, Some(-7.0))
        .w(gutter + 9.0 - gap)
        .justify_between()
        .items_end()
        .a11y_hidden()
        .children(readout::marks(series[0], bounds).into_iter().enumerate().map(|(i, s)| text(s).key(format!("y{i}")).font(mono(tiny, 400.0)).color(hex(SCREEN_MUT))));

    let (width, dot) = if compact { (1.65, 3.0) } else { (2.15, 4.0) };
    let mut point_colors = point_colors;
    let traces: Vec<Trace> = lines
        .into_iter()
        .zip(&colors)
        .enumerate()
        .map(|(i, (line, &color))| Trace {
            line,
            bounds,
            color,
            colors: if i == 0 { point_colors.take() } else { None },
            width,
            fill: if i == 0 { 0.055 } else { 0.0 },
        })
        .collect();
    let mut waves = Vec::new();
    for (i, trace) in traces.iter().enumerate().rev() {
        if let Some(palette) = &trace.colors {
            let mut distinct = Vec::new();
            for &c in palette {
                if !distinct.contains(&c) {
                    distinct.push(c);
                }
            }
            for (j, color) in distinct.into_iter().enumerate() {
                let trace = trace.clone();
                waves.push(
                    over("wave")
                        .key(format!("wave{i}-{j}"))
                        .drop_shadow(0.0, 0.0, 5.0, color.alpha(0.3))
                        .shape_with(move |size, _| trace.draw_only(Shape::new(), size, Some(color))),
                );
            }
        } else {
            let color = trace.color;
            let trace = trace.clone();
            waves.push(
                over("wave")
                    .key(format!("wave{i}"))
                    .drop_shadow(0.0, 0.0, 5.0, color.alpha(0.3))
                    .shape_with(move |size, _| trace.draw(Shape::new(), size)),
            );
        }
    }
    let dots = traces.iter().cloned().enumerate().rev().map(|(i, trace)| {
        let color = trace.color_at(back.unwrap_or(0));
        over("dot").key(format!("dot{i}")).drop_shadow(0.0, 0.0, 10.0, color).shape_with(move |size, _| trace.dot(back.unwrap_or(0), size, dot))
    });
    let plot = el()
        .key("scope")
        .w_full()
        .h(height)
        .shape_with(move |size, _| cursor(graticule(size), back, size))
        .child(y_scale)
        .children(waves)
        .children(dots);

    col()
        .key("scope-panel")
        .grow(1.0)
        .flex_basis(0.0)
        .min_w(0.0)
        .pl(gutter)
        .pr(if compact { 0.0 } else { 9.0 })
        .pt(if compact { 6.0 } else { 0.0 })
        .pb(if compact { 0.0 } else { 3.0 })
        .gap(7.0)
        .child(tracked(ui, plot, series, open_on_press))
        .child(row().key("units").w_full().justify_between().children(units))
}

/// The offline, connecting, or user-blocked dark display.
pub fn offline_display(ui: &Ui, skin: &Skin, compact: bool, fill_height: f32) -> El {
    let Silence { title, reason, action, last } = silence(ui);
    let mut center = col()
        .key("offline-center")
        .w_full()
        .grow(1.0)
        .center()
        .gap(5.0)
        .child(el().key("flatline").w_full().h(1.5).mb(if compact { 16.0 } else { 26.0 }).fill(inner_rule()))
        .child(text(title).key("title").font(skin.font(if compact { 17.0 } else { 23.0 }, 550.0)).color(hex(SCREEN_INK)))
        .children(reason.map(|r| text(r).key("reason").max_w(if compact { 260.0 } else { 420.0 }).wrap().align(Align::Center).font(skin.font(if compact { 12.0 } else { 13.0 }, 400.0)).color(hex(SCREEN_MUT))));

    if let Some(remedy) = action {
        let words = remedy.words();
        center = center.child(
            row()
                .key("offline-action")
                .role("button")
                .label(words)
                .focusable(true)
                .mt(13.0)
                .h(if ui.touch() { TOUCH } else { 27.0 })
                .px(if ui.touch() { 20.0 } else { 14.0 })
                .center()
                .radius(if ui.touch() { TOUCH / 2.0 } else { 13.5 })
                .fill(Color::WHITE.alpha(0.11))
                .hover(Color::WHITE.alpha(0.18))
                .on_press(move |ui: &mut Ui, _: &mut Tx| remedy.act(ui, compact))
                .child(text(words).key("words").font(skin.font(12.0, 500.0)).color(hex(SCREEN_INK)).a11y_hidden()),
        );
    }
    if let Some(last) = last {
        center = center.child(text(last).key("last-reading").mt(14.0).font(skin.font(11.0, 400.0)).color(hex(SCREEN_MUT)));
    }

    let inner = col()
        .w_full()
        .min_h(fill_height)
        .px(if compact { 12.0 } else { 21.0 })
        .children((!compact).then(|| screen_header(ui, hex(SCREEN_MUT), false)))
        .child(center);
    screen_box(skin, "screen", if compact { 12.0 } else { 15.0 }, inner)
}

/// Overview dark display: primary wave + readout, secondary channels, sensor strip.
pub fn overview_display(ui: &Ui, skin: &Skin, s: &Snapshot, compact: bool) -> El {
    let available = Channel::available(ui, s);
    let lead = readout::lead(ui, s);
    let lead_color = readout::lead_busy(ui, s).unwrap_or_else(|| lead.ink(s));
    let long = lead.parts(s).0.len() >= 3;
    let (big, tracking) = match (compact, long) {
        (true, true) => (34.0, -1.5),
        (true, false) => (46.0, -1.5),
        (false, true) => (78.0, -3.5),
        (false, false) => (99.0, -4.0),
    };
    let open_page = move |page: Page| move |ui: &mut Ui, _: &mut Tx| if compact { ui.open_in_window(page) } else { ui.go(page) };

    let lead_page = lead.page();
    let big_figure = col()
        .key("lead-figure")
        .label(format!("Open {} page, {} {}", lead.page().name(), lead.name(), lead.value(s)))
        .hover_group()
        .w(if compact { 79.0 } else { 202.0 })
        .radius(6.0)
        .child(if compact { caption(lead.spec().caption, 10.0, 0.8, lead_color) } else { caption(lead.spec().caption, 12.0, 1.3, lead_color) })
        .child(figure(skin, lead.parts(s), [big, 1.01, tracking, if compact { 2.0 } else { 5.0 }], lead_color))
        .child(gauge(lead.fraction(s), lead_color, if compact { 7.0 } else { 12.0 }).mt(if compact { 4.0 } else { 7.0 }));

    let primary = row()
        .key("primary")
        .w_full()
        .h(if compact { 96.0 } else { 154.0 })
        .pt(if compact { 4.0 } else { 0.0 })
        .center_y()
        .gap(if compact { 12.0 } else { 34.0 })
        .child(scope_panel_colored(ui, lead.plotted(), vec![lead_color], lead.inks(ui), compact, if compact { 63.0 } else { 117.0 }, compact.then_some(lead_page)))
        .child(readout::lead_part(ui, big_figure, s, open_page(lead_page)));

    let others: Vec<Channel> = available.iter().copied().filter(|&c| c != lead).collect();
    let back = ui.back_pos();
    // One on its own lines up with the graph and the figure above it.
    let alone = others.len() == 1;
    let mut secondary_row = row()
        .key("secondary")
        .w_full()
        .pt(if compact { 7.0 } else { 11.0 })
        .pb(if compact { 6.0 } else { 11.0 })
        .mt(if compact { 0.0 } else { 10.0 })
        .gap(if compact { 10.0 } else { 20.0 })
        .border_sides([1.0, 0.0, 0.0, 0.0], inner_rule());

    for (idx, ch) in others.iter().copied().enumerate() {
        let color = ch.ink(s);
        let line: Vec<f32> = ui.source().map(|f| f.line(ch.series(), HISTORY)).unwrap_or_default();
        let bounds = scale(&[ch.series()], line.iter().copied());
        let trace = Trace { line, bounds, color, colors: ch.inks(ui), width: if compact { 1.2 } else { 1.65 }, fill: 0.04 };
        let end = trace.clone();
        let spark = el()
            .key("spark")
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .h(if compact { 33.0 } else { 49.0 })
            .a11y_hidden()
            .shape_with(move |size, _| cursor(trace.draw(Shape::new(), size), back, size))
            .child(over("end").shape_with(move |size, _| end.dot(back.unwrap_or(0), size, 2.5)));

        let opens = row()
            .key("open-channel")
            .label(format!("Open {} page", ch.page().name()))
            .self_start()
            .hover_group()
            .radius(4.0)
            .child(if compact { caption(ch.spec().caption, 10.0, 0.0, color) } else { caption(ch.spec().caption, 11.0, 1.3, color) });
        let size = match (compact, ch.parts(s).0.len() >= 3) {
            (true, true) => 20.0,
            (true, false) => 25.0,
            (false, true) => 36.0,
            (false, false) => 40.0,
        };
        let readout = col().key("readout").w(match (compact, alone) {
            (true, true) => 79.0,
            (true, false) => 52.0,
            (false, true) => 202.0,
            (false, false) => 110.0,
        }).child(part(ui, opens, open_page(ch.page()))).child(figure(skin, ch.parts(s), [size, 1.08, -1.0, 2.0], color));

        let mut tile = row()
            .key(format!("channel-{}", ch.name()))
            .role("button")
            .label(format!("Enlarge {}, {}", ch.name(), ch.value(s)))
            .help(format!("Enlarge {}", ch.name()))
            .focusable(true)
            .w_full()
            .h(if compact { 54.0 } else { 66.0 })
            .pl(if compact || idx > 0 { 0.0 } else { 8.0 })
            .pr(if compact || alone { 0.0 } else { 8.0 })
            .center_y()
            .gap(match (compact, alone) {
                (true, true) => 12.0,
                (true, false) => 10.0,
                (false, true) => 34.0,
                (false, false) => 24.0,
            })
            .radius(6.0)
            .hover(Color::WHITE.alpha(0.04))
            .on_press(move |ui: &mut Ui, _: &mut Tx| ui.set_lead(ch))
            .child(spark)
            .child(readout);

        if idx == 0 && others.len() > 1 {
            tile = tile.pr(if compact { 7.0 } else { 22.0 }).radius(0.0).border_sides([0.0, 1.0, 0.0, 0.0], inner_rule());
        }
        // Both halves are as wide as each other, whatever room each leaves inside.
        secondary_row = secondary_row.child(el().key(format!("half{idx}")).grow(1.0).flex_basis(0.0).min_w(0.0).child(tile));
    }

    let inner = col()
        .w_full()
        .px(if compact { 12.0 } else { 21.0 })
        .children((!compact).then(|| screen_header(ui, lead_color, true)))
        .child(primary)
        .child(secondary_row)
        .children(sensor_strip(ui, skin, s, compact));
    screen_box(skin, "screen", if compact { 12.0 } else { 15.0 }, inner)
}

fn sensor_strip(ui: &Ui, skin: &Skin, s: &Snapshot, compact: bool) -> Option<El> {
    let items = readout::sensors(ui, s, compact);
    if items.is_empty() {
        return None;
    }

    let (font_sz, sym_sz, many) = (if compact { 11.5 } else { 13.0 }, if compact { 14.0 } else { 16.0 }, items.len() > 3);
    let cells = items.into_iter().map(|it| {
        let show_label = !compact || (!many && it.kind != Kind::Memory);
        let page = it.page;
        let symbol = match it.kind {
            Kind::Heat => &glyphs::HEAT,
            Kind::Power => &glyphs::BOLT,
            Kind::Fan => &glyphs::FAN,
            Kind::Battery { charging: false } => &glyphs::BATTERY,
            Kind::Battery { charging: true } => &glyphs::CHARGING,
            Kind::Memory => &glyphs::MEMORY,
            Kind::Load => &glyphs::PULSE,
            Kind::Up => &glyphs::CLOCK,
        };
        let ink = if it.kind == Kind::Heat { heat_ink(skin, s.cpu_temp, hex(SCREEN_INK)) } else { hex(SCREEN_INK) };
        let cell = row()
            .key(if it.kind == Kind::Heat { "temp" } else { it.label })
            .label(it.spoken())
            .center_y()
            .gap(if compact { 4.0 } else { 7.0 })
            .px(3.0)
            .mx(-3.0)
            .h(if compact { 26.0 } else { 30.0 })
            .radius(5.0)
            .hover(Color::WHITE.alpha(0.06))
            .child(glyph(symbol, sym_sz, hex(SCREEN_MUT)))
            .children(show_label.then(|| text(it.label).key("lbl").font(skin.font(font_sz, 400.0)).color(hex(SCREEN_MUT)).a11y_hidden()))
            .child(text(it.value).key("val").font(skin.font(font_sz, 550.0)).color(ink).a11y_hidden());
        part(ui, cell, move |ui: &mut Ui, _: &mut Tx| if compact { ui.open_in_window(page) } else { ui.go(page) })
    });

    let strip = readout::whole_strip(ui, row().key("sensors-strip"));
    Some(strip.w_full().h(if ui.touch() { TOUCH } else if compact { 35.0 } else { 42.0 }).center_y().justify_between().border_sides([1.0, 0.0, 0.0, 0.0], inner_rule()).children(cells))
}

/// Dark display at the top of a metric page (CPU, GPU, Memory, Sensors, Network, Disk, Battery).
pub fn metric_display(ui: &Ui, skin: &Skin, page: Page, s: &Snapshot) -> El {
    let (caption, color, series, legend): (&str, Color, &'static [Series], &[(&str, Color)]) = match page {
        Page::Cpu => ("CPU", Channel::Cpu.color(), &[Series::Cpu], &[]),
        Page::Memory => ("MEMORY", Channel::Memory.color(), &[Series::Memory], &[]),
        Page::Gpu => ("GPU", Channel::Gpu.color(), &[Series::Gpu], &[]),
        Page::Sensors => ("HEAT", Channel::Heat.color(), &[Series::Temperature], &[]),
        Page::Network => ("NETWORK", hex(0x51a5ff), NET, &[("Down", hex(0x51a5ff)), ("Up", hex(0xefaa68))]),
        Page::Disk => ("DISK", hex(0x51a5ff), DISK, &[("Read", hex(0x51a5ff)), ("Write", hex(0xefaa68))]),
        Page::Battery => ("BATTERY", Channel::Cpu.color(), &[], &[]),
        _ => ("", Channel::Cpu.color(), &[], &[]),
    };
    let (num, unit) = readout::split(pages::glance(page, s).0);
    let about = readout::about(page, s).into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" · ");

    let legend_row = (!legend.is_empty()).then(|| {
        row().key("legend").center_y().gap(14.0).children(legend.iter().map(|&(name, c)| {
            row().key(name).center_y().gap(5.0).child(el().key("sw").size(8.0, 8.0).radius(2.5).fill(c).a11y_hidden()).child(text(name).key("lbl").font(mono(10.5, 500.0)).color(hex(SCREEN_MUT)))
        }))
    });

    let headline = row()
        .key("metric-headline")
        .w_full()
        .items_end()
        .gap(16.0)
        .pb(10.0)
        .child(
            col()
                .key("reading")
                .grow(1.0)
                .flex_basis(0.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(caption).key("caption").font(mono(11.5, 550.0).tracking(1.3)).color(color))
                .child(
                    row()
                        .key("val-row")
                        .items_baseline()
                        .gap(10.0)
                        .child(
                            figure(skin, (num, &unit), [46.0, 1.04, -1.5, 3.0], color),
                        )
                        .child(text(about).key("about").truncate().font(skin.font(12.5, 400.0)).color(hex(SCREEN_MUT))),
                ),
        )
        .children(legend_row);

    let body = if series.is_empty() {
        gauge(known(s.battery_percent).unwrap_or(0.0) / 100.0, color, 14.0).pb(16.0)
    } else {
        let colors: Vec<Color> = if legend.is_empty() { vec![color] } else { legend.iter().map(|&(_, c)| c).collect() };
        scope_panel(ui, series, colors, false, 118.0, None).pb(14.0)
    };
    screen_box(skin, "screen", 15.0, col().w_full().px(21.0).child(screen_header(ui, color, true)).child(headline).child(body))
}
