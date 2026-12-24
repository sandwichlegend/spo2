//! Draws the menu bar's components as one bitmap. Readings stay monochrome so they follow the
//! menu bar's light or dark ink; only server markers may carry color.

use crate::config::{Config, Item, Look, Marker, MarkerShow, Metric, Theme};
use crate::engine::{Core, Snapshot, known};
use crate::fleet::FleetSnapshot;
use crate::frame::{Frame, Series, rate, scale};
use crate::mac::{self, Face, Font};

pub const HEIGHT: f32 = 22.0;
const SCALE: f32 = 2.0;
const GAP: f32 = 9.0;
const GROUP_GAP: f32 = 12.0;
const MARKER_GAP: f32 = 5.0;
const MARKER_ICON_W: f32 = 13.0;
const MARKER_ICON_H: f32 = 13.0;
const OFFLINE_ALPHA: f32 = 0.45;
const TOP: f32 = 4.0;
const BOTTOM: f32 = 18.0;
const GRAPH_WIDTH: f32 = 34.0;
/// The radius of round looks, centred on the bar.
const DIAL: f32 = 7.5;
/// The empty part of a shape.
const TRACK: f32 = 0.25;

/// Monochrome ink coverage plus an optional RGBA layer used only by colored server markers.
#[derive(Clone, PartialEq, Eq)]
pub struct Strip {
    pub width: usize,
    pub coverage: Vec<u8>,
    pub color: Vec<u8>,
    pub has_color: bool,
}

impl Strip {
    pub fn points(&self) -> (f32, f32) { (self.width as f32 / SCALE, HEIGHT) }

    pub fn pixels(&self) -> (u32, u32) { (self.width as u32, (HEIGHT * SCALE) as u32) }

    pub fn rgba(&self, ink: [u8; 3]) -> Vec<u8> {
        if !self.has_color {
            return self.coverage.iter().flat_map(|&a| [ink[0], ink[1], ink[2], a]).collect();
        }
        let mut out = Vec::with_capacity(self.coverage.len() * 4);
        for (i, &ia) in self.coverage.iter().enumerate() {
            let base = i * 4;
            let [cr, cg, cb, ca] = [self.color[base], self.color[base + 1], self.color[base + 2], self.color[base + 3]];
            if ca == 0 {
                out.extend_from_slice(&[ink[0], ink[1], ink[2], ia]);
            } else if ia == 0 {
                out.extend_from_slice(&[cr, cg, cb, ca]);
            } else {
                let (fa, ba) = (f32::from(ca) / 255.0, f32::from(ia) / 255.0);
                let out_a = fa + ba * (1.0 - fa);
                let mix = |fg: u8, bg: u8| {
                    ((f32::from(fg) * fa + f32::from(bg) * ba * (1.0 - fa)) / out_a).round().clamp(0.0, 255.0) as u8
                };
                out.extend_from_slice(&[
                    mix(cr, ink[0]),
                    mix(cg, ink[1]),
                    mix(cb, ink[2]),
                    (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
                ]);
            }
        }
        out
    }
}

/// Items of one server that stand behind the same marker.
struct Group<'a> {
    marker: Marker,
    show: MarkerShow,
    frame: Option<&'a Frame>,
    online: bool,
    items: Vec<&'a Item>,
}

/// Paints into a strip, or only measures when there is no buffer yet.
struct Pen<'a> {
    strip: Option<&'a mut Strip>,
    x: f32,
    theme: Theme,
    alpha: f32,
}

pub fn render_fleet(config: &Config, local: &Frame, fleet: &FleetSnapshot) -> Strip {
    let visible = config.items.iter().enumerate().filter(|(_, item)| item_visible(config, item, local, fleet));
    let mut groups: Vec<Group> = group_items(config, visible)
        .into_iter()
        .map(|at| group(config, at.into_iter().map(|at| &config.items[at]).collect(), local, fleet))
        .collect();
    let fallback = Item::local(Metric::Cpu, Look::Bar);
    // An empty status item has no width, so nothing could be clicked to get the app back.
    if groups.is_empty() {
        groups.push(group(config, vec![&fallback], local, fleet));
    }
    draw_groups(config.theme, &groups)
}

/// Renders one item for the Menu Bar editor preview, optionally showing its server marker.
pub fn render_item_preview(
    config: &Config,
    item: &Item,
    local: &Frame,
    fleet: &FleetSnapshot,
    show_marker: bool,
) -> Strip {
    let mut group = group(config, vec![item], local, fleet);
    if !show_marker {
        group.show = MarkerShow::none();
    }
    draw_groups(config.theme, &[group])
}

/// Puts each server's items together, where its first one is, and splits them where the marker they
/// choose changes. Takes and gives positions in `config.items`.
pub fn group_items<'a>(config: &Config, items: impl IntoIterator<Item = (usize, &'a Item)>) -> Vec<Vec<usize>> {
    let mut groups: Vec<(Option<&str>, MarkerShow, Vec<usize>)> = Vec::new();
    for (at, item) in items {
        let server = item.server.as_deref();
        let mut show = item.marker;
        // Color only shows on a part that is there, for a server that has one.
        show.color &= (show.icon || show.label)
            && server.and_then(|name| config.server(name)).is_some_and(|s| s.marker.color.is_some());
        let last = groups.iter().rposition(|g| g.0 == server);
        match last {
            Some(last) if groups[last].1 == show => groups[last].2.push(at),
            _ => groups.insert(last.map_or(groups.len(), |last| last + 1), (server, show, vec![at])),
        }
    }
    groups.into_iter().map(|g| g.2).collect()
}

fn item_visible(config: &Config, item: &Item, local: &Frame, fleet: &FleetSnapshot) -> bool {
    match item.server.as_deref() {
        None => item.metric.present(local.now()) && (!item.quiet || local.matters(item.metric)),
        Some(name) => {
            if let Some(remote) = fleet.online_frame(name) {
                item.metric.present(remote.now()) && (!item.quiet || remote.matters(item.metric))
            } else {
                let hide = config.server(name).is_some_and(|s| s.hide_when_offline);
                !item.quiet || !hide
            }
        }
    }
}

fn resolve_source<'a>(
    config: &Config,
    server: Option<&str>,
    local: &'a Frame,
    fleet: &'a FleetSnapshot,
) -> (Option<&'a Frame>, bool, Marker) {
    match server {
        None => (Some(local), true, Marker::local(local.now().battery_present != 0)),
        Some(name) => {
            let marker = config
                .server(name)
                .map(|s| s.marker.clone())
                .unwrap_or_else(|| Marker::default_for(name));
            let frame = fleet.online_frame(name);
            (frame, frame.is_some(), marker)
        }
    }
}

fn group<'a>(config: &Config, items: Vec<&'a Item>, local: &'a Frame, fleet: &'a FleetSnapshot) -> Group<'a> {
    let (frame, online, marker) = resolve_source(config, items[0].server.as_deref(), local, fleet);
    Group { marker, show: items[0].marker, frame, online, items }
}

fn draw_groups(theme: Theme, groups: &[Group<'_>]) -> Strip {
    let mut measure = Pen { strip: None, x: 0.0, theme, alpha: 1.0 };
    measure.groups(groups);
    let width = (measure.x * SCALE).ceil().max(2.0) as usize;
    let pixels = width * (HEIGHT * SCALE) as usize;
    let has_color = groups
        .iter()
        .any(|g| g.show.color && g.marker.color.is_some() && g.show.shows_any(&g.marker.label));
    let mut strip = Strip {
        width,
        coverage: vec![0; pixels],
        color: if has_color { vec![0; pixels * 4] } else { Vec::new() },
        has_color,
    };
    Pen { strip: Some(&mut strip), x: 0.0, theme, alpha: 1.0 }.groups(groups);
    strip
}

impl Pen<'_> {
    fn groups(&mut self, groups: &[Group<'_>]) {
        for (gi, group) in groups.iter().enumerate() {
            if gi > 0 {
                self.x += GROUP_GAP;
            }
            self.alpha = if group.online { 1.0 } else { OFFLINE_ALPHA };
            if group.show.shows_any(&group.marker.label) {
                let rgb = group.show.color.then_some(group.marker.color).flatten().map(|c| c.rgb());
                self.marker(&group.marker, group.show, rgb);
                self.x += MARKER_GAP;
            }
            for (i, item) in group.items.iter().enumerate() {
                if i > 0 {
                    self.x += GAP;
                }
                match group.frame {
                    Some(frame) if group.online => self.item(item, frame),
                    _ => self.offline_item(item),
                }
            }
        }
        self.alpha = 1.0;
    }

    fn marker(&mut self, marker: &Marker, show: MarkerShow, rgb: Option<[u8; 3]>) {
        self.x = (self.x * SCALE).ceil() / SCALE;
        let mut drew_icon = false;
        if show.icon {
            let [pw, ph] = [(MARKER_ICON_W * SCALE) as usize, (MARKER_ICON_H * SCALE) as usize];
            if self.strip.is_some() {
                let mask = mac::symbol_coverage(marker.icon.symbol(), 10.5, [pw, ph], SCALE);
                let top = ((HEIGHT - MARKER_ICON_H) / 2.0 * SCALE).round() as usize;
                let left = (self.x * SCALE).round() as usize;
                self.blit_mask(&mask, [pw, ph], [left, top], rgb, self.alpha);
            }
            self.x += MARKER_ICON_W;
            drew_icon = true;
        }
        if show.label && !marker.label.trim().is_empty() {
            if drew_icon {
                self.x += 2.5;
            }
            let font = self.font(10.5, true);
            let label = marker.label.trim();
            if let Some(rgb) = rgb {
                self.draw_colored_text(font, self.x, 14.8, label, rgb, self.alpha);
            } else {
                self.draw(font, self.x, 14.8, label, 0.9);
            }
            self.x += font.width(label);
        }
    }

    fn draw_colored_text(&mut self, font: Font, x: f32, baseline: f32, text: &str, rgb: [u8; 3], opacity: f32) {
        let Some(strip) = &mut self.strip else { return };
        let mut temp = vec![0u8; strip.coverage.len()];
        font.draw(&mut temp, strip.width, SCALE, [x, baseline], text, opacity);
        for (i, &a) in temp.iter().enumerate() {
            if a > 0 {
                let base = i * 4;
                if a >= strip.color[base + 3] {
                    strip.color[base..base + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
                }
            }
        }
    }

    fn blit_mask(&mut self, mask: &[u8], [w, h]: [usize; 2], [left, top]: [usize; 2], rgb: Option<[u8; 3]>, opacity: f32) {
        let Some(strip) = &mut self.strip else { return };
        let max_h = (HEIGHT * SCALE) as usize;
        for row in 0..h {
            let dy = top + row;
            if dy >= max_h {
                continue;
            }
            for col in 0..w {
                let dx = left + col;
                if dx >= strip.width {
                    continue;
                }
                let a = (f32::from(mask[row * w + col]) * opacity).round().clamp(0.0, 255.0) as u8;
                if a == 0 {
                    continue;
                }
                let idx = dy * strip.width + dx;
                if let Some(rgb) = rgb {
                    let base = idx * 4;
                    if a >= strip.color[base + 3] {
                        strip.color[base..base + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
                    }
                } else {
                    strip.coverage[idx] = strip.coverage[idx].max(a);
                }
            }
        }
    }

    /// Dimmed dash for an offline server so no old reading or fake zero is ever shown.
    fn offline_item(&mut self, item: &Item) {
        self.x = (self.x * SCALE).ceil() / SCALE;
        let metric = item.metric;
        match item.look {
            Look::Value => self.value("–", "–"),
            Look::Labelled => {
                let caption = self.caption(metric);
                self.text(self.font(12.0, false), 15.2, &caption, 0.6);
                self.x += 4.0;
                self.value("–", "–");
            }
            Look::Stacked => {
                let (small, large) = (self.font(7.5, true), self.font(10.5, true));
                let caption = self.caption(metric);
                let width = small.width(&caption).max(large.width("–"));
                self.centred(small, 8.6, &caption, 0.6, width);
                self.centred(large, 18.4, "–", 1.0, width);
                self.x += width;
            }
            _ => {
                let small = self.font(7.5, true);
                let large = self.font(11.0, false);
                let caption = self.caption(metric);
                let width = small.width(&caption).max(large.width("–")).max(18.0);
                self.centred(small, 8.6, &caption, 0.6, width);
                self.centred(large, 18.4, "–", 1.0, width);
                self.x += width;
            }
        }
    }

    fn item(&mut self, item: &Item, frame: &Frame) {
        let (metric, look) = (item.metric, item.look);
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
            Theme::Native | Theme::Bondi => Face::System,
            Theme::Aqua => Face::LucidaGrande,
            Theme::Classic => Face::Geneva,
        }
    }

    fn caption(&self, metric: Metric) -> String { metric.short().to_owned() }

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
        let alpha = opacity * self.alpha;
        if let Some(strip) = &mut self.strip {
            font.draw(&mut strip.coverage, strip.width, SCALE, [x, baseline], text, alpha);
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
        let opacity = opacity * self.alpha;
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
                    self.rect(x, BOTTOM - height, 1.0, height, 0.45);
                }
                self.rect(x, BOTTOM - height.max(last) - 1.0, 1.0, (height - last).abs().max(1.0), 1.0);
            }
        }
        self.x += GRAPH_WIDTH;
    }

    /// A box in points. Edges that fall inside a pixel cover part of it.
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        let opacity = opacity * self.alpha;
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

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Arc;

    use super::*;
    use crate::config::{MarkerColor, ServerConfig};
    use crate::fleet::{ServerSnapshot, ServerState};
    use crate::recorder::Record;

    fn frame_with_cpu(cpu: f32) -> Arc<Frame> {
        Arc::new(Frame::new(
            VecDeque::from([Arc::new(Snapshot { cpu_usage: cpu, memory_total: 100, memory_used: 50, ..Snapshot::default() })]),
            Record::default(),
            Arc::default(),
            None,
        ))
    }

    #[test]
    fn colored_marker_sets_has_color_and_readings_follow_menu_bar_ink() {
        let local = frame_with_cpu(20.0);
        let remote = frame_with_cpu(45.0);
        let mut srv = ServerConfig::new("prod");
        srv.marker.color = Some(MarkerColor::Orange);
        let config = Config {
            servers: vec![srv],
            items: vec![Item::for_server(Metric::Cpu, Look::Value, Some("prod".into()))],
            ..Config::default()
        };
        let fleet = FleetSnapshot {
            servers: BTreeMap::from([(
                "prod".into(),
                ServerSnapshot {
                    state: ServerState::Online,
                    frame: Some(remote),
                    power_step: None,
                    note: None,
                },
            )]),
            suggestions: Vec::new(),
        };
        let strip = render_fleet(&config, &local, &fleet);
        assert!(strip.has_color);
        let orange = MarkerColor::Orange.rgb();
        let dark_bar = strip.rgba([255, 255, 255]);
        let light_bar = strip.rgba([0, 0, 0]);
        assert!(dark_bar.as_chunks::<4>().0.iter().any(|px| px[3] > 0 && px[0..3] == orange));
        assert!(dark_bar.as_chunks::<4>().0.iter().any(|px| px[3] > 0 && px[0..3] == [255, 255, 255]));
        assert!(light_bar.as_chunks::<4>().0.iter().any(|px| px[3] > 0 && px[0..3] == [0, 0, 0]));
    }

    #[test]
    fn offline_server_dims_and_shows_quiet_unless_hide_when_offline() {
        let local = frame_with_cpu(20.0);
        let mut srv = ServerConfig::new("box");
        let mut quiet_item = Item::for_server(Metric::Cpu, Look::Value, Some("box".into()));
        quiet_item.quiet = true;
        let fleet = FleetSnapshot {
            servers: BTreeMap::from([(
                "box".into(),
                ServerSnapshot {
                    state: ServerState::Offline { reason: "down".into() },
                    frame: None,
                    power_step: None,
                    note: None,
                },
            )]),
            suggestions: Vec::new(),
        };

        let cfg_show = Config {
            servers: vec![srv.clone()],
            items: vec![Item::local(Metric::Cpu, Look::Value), quiet_item.clone()],
            ..Config::default()
        };
        let shown = render_fleet(&cfg_show, &local, &fleet);

        srv.hide_when_offline = true;
        let cfg_hide = Config {
            servers: vec![srv],
            items: vec![Item::local(Metric::Cpu, Look::Value), quiet_item],
            ..Config::default()
        };
        let hidden = render_fleet(&cfg_hide, &local, &fleet);
        assert!(shown.width > hidden.width);
    }

    #[test]
    fn server_items_share_a_marker_until_one_chooses_another() {
        let local = frame_with_cpu(20.0);
        let fleet = FleetSnapshot::default();
        let mut config = Config {
            servers: vec![ServerConfig::new("prod")],
            items: vec![
                Item::for_server(Metric::Cpu, Look::Value, Some("prod".into())),
                Item::local(Metric::Cpu, Look::Value),
                Item::for_server(Metric::Memory, Look::Value, Some("prod".into())),
            ],
            ..Config::default()
        };
        let mut width = |second: MarkerShow| {
            config.items[2].marker = second;
            render_fleet(&config, &local, &fleet).width
        };
        let all = MarkerShow::remote_default();
        let shared = width(all);
        let bare = width(MarkerShow::none());
        let icon = width(MarkerShow { icon: true, ..MarkerShow::none() });
        let label = width(MarkerShow { label: true, ..MarkerShow::none() });
        assert!(shared < bare && bare < icon && bare < label && icon != label, "{shared} {bare} {icon} {label}");
        // The server has no color, so choosing one doesn't call for a second marker.
        assert_eq!(width(MarkerShow { color: false, ..all }), shared);
    }
}
