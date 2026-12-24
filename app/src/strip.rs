//! Draws the menu bar's components as one template image, which macOS tints to suit the bar.

use crate::config::{Config, Item, Look, Metric, Theme};
use crate::engine::{Core, known};
use crate::frame::{Frame, Series, rate, recent, scale};
use crate::mac::Font;

pub const HEIGHT: f32 = 22.0;
const SCALE: f32 = 2.0;
const GAP: f32 = 9.0;
const TOP: f32 = 4.0;
const BOTTOM: f32 = 18.0;
const GRAPH_WIDTH: f32 = 34.0;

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
    mono: bool,
}

pub fn render(config: &Config, frame: &Frame) -> Strip {
    let mono = config.theme == Theme::Mono;
    let mut items: Vec<Item> = config.items.iter().copied().filter(|i| i.metric.present(&frame.now)).collect();
    // An empty status item has no width, so nothing could be clicked to get the app back.
    if items.is_empty() {
        items.push(Item { metric: Metric::Cpu, look: Look::Bar });
    }
    let mut measure = Pen { strip: None, x: 0.0, mono };
    measure.items(&items, frame);
    let width = (measure.x * SCALE).ceil() as usize;
    let mut strip = Strip { width, coverage: vec![0; width * (HEIGHT * SCALE) as usize] };
    Pen { strip: Some(&mut strip), x: 0.0, mono }.items(&items, frame);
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

    fn item(&mut self, Item { metric, look }: Item, frame: &Frame) {
        // Shapes start on a whole pixel, or their edges blur.
        self.x = (self.x * SCALE).ceil() / SCALE;
        let s = &*frame.now;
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
                self.rect(self.x, 13.0, width, 4.0, 0.25);
                self.rect(self.x, 13.0, width * metric.fraction(s), 4.0, 1.0);
                self.x += width;
            }
            Look::Graph => self.graph(metric.series(), frame),
            Look::GraphValue => {
                self.graph(metric.series(), frame);
                self.x += 4.0;
                self.value(&value, widest);
            }
            Look::Cores => self.cores(s.cores()),
        }
    }

    fn font(&self, size: f32, bold: bool) -> Font { Font { size, bold, mono: self.mono } }

    fn caption(&self, metric: Metric) -> String {
        if self.mono { metric.short().to_lowercase() } else { metric.short().to_owned() }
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
            self.rect(self.x, TOP, 3.0, height, 0.25);
            self.rect(self.x, BOTTOM - fill, 3.0, fill, 1.0);
            self.x += 3.0;
        }
    }

    /// One sample per point. The first series is a filled area, the second a line.
    fn graph(&mut self, series: &[Series], frame: &Frame) {
        let columns = GRAPH_WIDTH as usize;
        let lines: Vec<Vec<f32>> = series.iter().map(|&s| recent(frame.history.get(s), columns)).collect();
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
                    self.rect(x, BOTTOM - height, 1.0, height, if self.mono { 0.3 } else { 0.45 });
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
