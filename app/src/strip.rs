//! Draws the menu bar's components as one template image, which macOS tints to suit the bar.

use crate::config::{Config, Item, Look, Metric, Theme};
use crate::engine::{Core, Snapshot, known};
use crate::frame::{Frame, Series, rate, scale};
use crate::mac::{Face, Font};

pub const HEIGHT: f32 = 22.0;
const SCALE: f32 = 2.0;
const GAP: f32 = 9.0;
const TOP: f32 = 4.0;
const BOTTOM: f32 = 18.0;
const GRAPH_WIDTH: f32 = 34.0;
/// The radius of round looks, centred on the bar.
const DIAL: f32 = 7.5;
/// The empty part of a shape.
const TRACK: f32 = 0.25;

/// Coverage only: one byte per pixel, `HEIGHT` points tall.
#[derive(Clone, PartialEq, Eq)]
pub struct Strip {
    pub width: usize,
    pub coverage: Vec<u8>,
}

impl Strip {
    pub fn points(&self) -> (f32, f32) { (self.width as f32 / SCALE, HEIGHT) }

    pub fn pixels(&self) -> (u32, u32) { (self.width as u32, (HEIGHT * SCALE) as u32) }

    pub fn rgba(&self, ink: [u8; 3]) -> Vec<u8> {
        self.coverage.iter().flat_map(|&a| [ink[0], ink[1], ink[2], a]).collect()
    }
}

/// Paints into a strip, or only measures when there is no buffer yet.
struct Pen<'a> {
    strip: Option<&'a mut Strip>,
    x: f32,
    theme: Theme,
}

pub fn render(config: &Config, frame: &Frame) -> Strip {
    let theme = config.theme;
    let mut items: Vec<Item> = config.items.iter().copied().filter(|i| i.metric.present(frame.now()) && (!i.quiet || frame.matters(i.metric))).collect();
    // An empty status item has no width, so nothing could be clicked to get the app back.
    if items.is_empty() {
        items.push(Item { metric: Metric::Cpu, look: Look::Bar, quiet: false });
    }
    let mut measure = Pen { strip: None, x: 0.0, theme };
    measure.items(&items, frame);
    let width = (measure.x * SCALE).ceil() as usize;
    let mut strip = Strip { width, coverage: vec![0; width * (HEIGHT * SCALE) as usize] };
    Pen { strip: Some(&mut strip), x: 0.0, theme }.items(&items, frame);
    strip
}

impl Pen<'_> {
    fn items(&mut self, items: &[Item], frame: &Frame) {
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                self.x += GAP;
            }
            self.item(*item, frame);
        }
    }

    fn item(&mut self, Item { metric, look, .. }: Item, frame: &Frame) {
        // Shapes start on a whole pixel, or their edges blur.
        self.x = (self.x * SCALE).ceil() / SCALE;
        let s = frame.now();
        let (value, widest) = metric.value(s);
        match look {
            Look::Value => self.value(&value, widest),
            Look::Labelled => {
                let caption = self.caption(metric);
                self.text(self.font(12.0, false), 15.2, &caption, 0.6);
                self.x += 4.0;
                self.value(&value, widest);
            }
            Look::Stacked => match metric {
                Metric::Network => self.pair(["↑", "↓"], [s.net_up, s.net_down]),
                Metric::Disk => self.pair(["R", "W"], [s.disk_read, s.disk_write]),
                _ => {
                    let (small, large) = (self.font(7.5, true), self.font(10.5, true));
                    let caption = self.caption(metric);
                    let width = small.width(&caption).max(large.width(widest));
                    self.centred(small, 8.6, &caption, 0.6, width);
                    self.centred(large, 18.4, &value, 1.0, width);
                    self.x += width;
                }
            },
            Look::Bar => {
                let small = self.font(7.5, true);
                let caption = self.caption(metric);
                let width = small.width(&caption).max(26.0);
                self.centred(small, 9.6, &caption, 0.6, width);
                self.rect(self.x, 13.0, width, 4.0, TRACK);
                self.rect(self.x, 13.0, width * metric.fraction(s), 4.0, 1.0);
                self.x += width;
            }
            Look::Column => {
                let (height, fill) = (BOTTOM - TOP, (BOTTOM - TOP) * metric.fraction(s));
                self.rect(self.x, TOP, 6.0, height, TRACK);
                self.rect(self.x, BOTTOM - fill, 6.0, fill, 1.0);
                self.x += 6.0;
            }
            Look::Ring => self.ring(metric, s),
            Look::RingValue => {
                self.ring(metric, s);
                self.x += 4.0;
                self.value(&value, widest);
            }
            Look::Gauge => {
                // Three quarters of a turn, from lower left to lower right.
                self.sector([DIAL - 2.5, DIAL], [-0.375, 0.375], TRACK);
                self.sector([DIAL - 2.5, DIAL], [-0.375, 0.75 * metric.fraction(s) - 0.375], 1.0);
                self.initial(metric);
                self.x += DIAL * 2.0;
            }
            Look::Pie => {
                self.sector([0.0, DIAL], [0.0, 1.0], TRACK);
                self.shares(0.0, metric, s);
                self.x += DIAL * 2.0;
            }
            Look::Disc => {
                self.sector([DIAL - 0.75, DIAL], [0.0, 1.0], 0.5);
                // The area grows with the reading, not the width.
                self.sector([0.0, (DIAL - 1.75) * metric.fraction(s).sqrt()], [0.0, 1.0], 1.0);
                self.x += DIAL * 2.0;
            }
            Look::Bars => self.bars(metric.series(), frame),
            Look::Graph => self.graph(metric.series(), frame),
            Look::GraphValue => {
                self.graph(metric.series(), frame);
                self.x += 4.0;
                self.value(&value, widest);
            }
            Look::Cores => self.cores(s.cores()),
        }
    }

    fn font(&self, size: f32, bold: bool) -> Font { Font { size, bold, face: self.face() } }

    fn face(&self) -> Face {
        match self.theme {
            Theme::Native | Theme::Glass => Face::System,
            Theme::Classic => Face::Geneva,
            Theme::Mono => Face::OpenMono,
        }
    }

    fn caption(&self, metric: Metric) -> String {
        if self.theme == Theme::Mono { metric.short().to_lowercase() } else { metric.short().to_owned() }
    }

    fn text(&mut self, font: Font, baseline: f32, text: &str, opacity: f32) {
        self.draw(font, self.x, baseline, text, opacity);
        self.x += font.width(text);
    }

    /// Right-aligned in room for the widest value, so the bar doesn't shuffle as digits change.
    fn value(&mut self, value: &str, widest: &str) {
        let font = self.font(12.0, false);
        let width = font.width(widest).max(font.width(value));
        self.draw(font, self.x + width - font.width(value), 15.2, value, 1.0);
        self.x += width;
    }

    fn pair(&mut self, marks: [&str; 2], rates: [f32; 2]) {
        let font = self.font(9.0, false);
        let mark = font.width(marks[0]).max(font.width(marks[1])) + 3.0;
        let width = mark + font.width("888 MB");
        for ((sign, v), baseline) in marks.into_iter().zip(rates).zip([9.4, 18.8]) {
            let value = rate(v);
            self.draw(font, self.x, baseline, sign, 0.6);
            self.draw(font, self.x + width - font.width(&value), baseline, &value, 1.0);
        }
        self.x += width;
    }

    fn centred(&mut self, font: Font, baseline: f32, text: &str, opacity: f32, width: f32) {
        self.draw(font, self.x + (width - font.width(text)) / 2.0, baseline, text, opacity);
    }

    fn draw(&mut self, font: Font, x: f32, baseline: f32, text: &str, opacity: f32) {
        if let Some(strip) = &mut self.strip {
            font.draw(&mut strip.coverage, strip.width, SCALE, [x, baseline], text, opacity);
        }
    }

    fn cores(&mut self, cores: &[Core]) {
        for (i, core) in cores.iter().enumerate() {
            // A wider gap where one cluster ends and the next begins.
            if i > 0 {
                self.x += if cores[i - 1].kind() == core.kind() { 1.0 } else { 3.0 };
            }
            let height = BOTTOM - TOP;
            let fill = height * known(core.usage).unwrap_or(0.0).clamp(0.0, 100.0) / 100.0;
            self.rect(self.x, TOP, 3.0, height, TRACK);
            self.rect(self.x, BOTTOM - fill, 3.0, fill, 1.0);
            self.x += 3.0;
        }
    }

    fn ring(&mut self, metric: Metric, s: &Snapshot) {
        self.sector([DIAL - 2.5, DIAL], [0.0, 1.0], TRACK);
        self.shares(DIAL - 2.5, metric, s);
        self.initial(metric);
        self.x += DIAL * 2.0;
    }

    /// The metric's first letter, inside a ring.
    fn initial(&mut self, metric: Metric) {
        let letter = &self.caption(metric)[..1];
        self.centred(self.font(7.5, true), 13.7, letter, 0.9, DIAL * 2.0);
    }

    /// The used part of a ring or pie. Memory shows what it is made of: apps, wired, compressed.
    fn shares(&mut self, inner: f32, metric: Metric, s: &Snapshot) {
        let parts = [s.memory_app, s.memory_wired, s.memory_compressed];
        let total = s.memory_total.max(1) as f32;
        let shares = if metric == Metric::Memory { parts.map(|v| v as f32 / total) } else { [metric.fraction(s), 0.0, 0.0] };
        let mut from = 0.0;
        for (share, opacity) in shares.into_iter().zip([1.0, 0.72, 0.5]) {
            self.sector([inner, DIAL], [from, from + share], opacity);
            from += share;
        }
    }

    /// Part of a ring between two radii, centred `DIAL` to the right of the pen. Angles are in turns,
    /// clockwise from the top.
    fn sector(&mut self, [inner, outer]: [f32; 2], [from, to]: [f32; 2], opacity: f32) {
        const FINE: usize = 4;
        let Some(strip) = &mut self.strip else { return };
        let (cx, cy) = ((self.x + DIAL) * SCALE, HEIGHT / 2.0 * SCALE);
        let reach = (DIAL * SCALE) as usize + 1;
        for row in (cy as usize - reach)..(cy as usize + reach) {
            for column in (cx as usize).saturating_sub(reach)..(cx as usize + reach).min(strip.width) {
                let inside = (0..FINE * FINE).filter(|i| {
                    let at = |pixel: usize, step: usize| pixel as f32 + (step as f32 + 0.5) / FINE as f32;
                    let (x, y) = (at(column, i % FINE) - cx, at(row, i / FINE) - cy);
                    let radius = x.hypot(y) / SCALE;
                    let turn = (x.atan2(-y) / std::f32::consts::TAU - from).rem_euclid(1.0);
                    (inner..outer).contains(&radius) && turn < to - from
                });
                let cover = inside.count() as f32 / (FINE * FINE) as f32 * opacity;
                let pixel = &mut strip.coverage[row * strip.width + column];
                *pixel = (*pixel).max((cover * 255.0).round() as u8);
            }
        }
    }

    /// The newest samples as separate bars. Two series grow apart from a shared middle.
    fn bars(&mut self, series: &[Series], frame: &Frame) {
        const COUNT: usize = 9;
        let lines: Vec<Vec<f32>> = series.iter().map(|&s| frame.line(s, COUNT)).collect();
        let (low, high) = scale(series, lines.iter().flatten().copied());
        let mirrored = lines.len() > 1;
        let (base, room) = if mirrored { (HEIGHT / 2.0, 7.0) } else { (BOTTOM, BOTTOM - TOP) };
        for (n, line) in lines.iter().enumerate() {
            for (i, v) in line.iter().enumerate().filter(|(_, v)| v.is_finite()) {
                let height = (((v - low) / (high - low)).clamp(0.0, 1.0) * room).max(0.5);
                let x = self.x + ((COUNT - line.len() + i) * 4) as f32;
                // The first series is what comes in: down, or read.
                let (y, opacity) = if mirrored && n == 0 { (base + 0.5, 1.0) } else { (base - height, if mirrored { 0.6 } else { 1.0 }) };
                self.rect(x, y, 3.0, height, opacity);
            }
        }
        self.x += (COUNT * 4 - 1) as f32;
    }

    /// One sample per point. The first series is a filled area, the second a line.
    fn graph(&mut self, series: &[Series], frame: &Frame) {
        let columns = GRAPH_WIDTH as usize;
        let lines: Vec<Vec<f32>> = series.iter().map(|&s| frame.line(s, columns)).collect();
        let (low, high) = scale(series, lines.iter().flatten().copied());
        self.rect(self.x, BOTTOM - 0.5, GRAPH_WIDTH, 0.5, 0.4);
        for (n, line) in lines.iter().enumerate() {
            let start = self.x + (columns - line.len()) as f32;
            let mut before = None;
            for (i, v) in line.iter().enumerate() {
                if !v.is_finite() {
                    before = None;
                    continue;
                }
                let height = ((v - low) / (high - low)).clamp(0.0, 1.0) * (BOTTOM - TOP - 1.0);
                let x = start + i as f32;
                let last = before.replace(height).unwrap_or(height);
                if n == 0 {
                    self.rect(x, BOTTOM - height, 1.0, height, if self.theme == Theme::Mono { 0.3 } else { 0.45 });
                }
                self.rect(x, BOTTOM - height.max(last) - 1.0, 1.0, (height - last).abs().max(1.0), 1.0);
            }
        }
        self.x += GRAPH_WIDTH;
    }

    /// A box in points. Edges that fall inside a pixel cover part of it.
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        let Some(strip) = &mut self.strip else { return };
        let [left, top, right, bottom] = [x, y, x + w, y + h].map(|v| v * SCALE);
        let overlap = |pixel: usize, from: f32, to: f32| (to.min(pixel as f32 + 1.0) - from.max(pixel as f32)).max(0.0);
        for row in top as usize..(bottom.ceil() as usize).min((HEIGHT * SCALE) as usize) {
            for column in left as usize..(right.ceil() as usize).min(strip.width) {
                let cover = overlap(column, left, right) * overlap(row, top, bottom) * opacity;
                let pixel = &mut strip.coverage[row * strip.width + column];
                *pixel = (*pixel).max((cover * 255.0).round() as u8);
            }
        }
    }
}
