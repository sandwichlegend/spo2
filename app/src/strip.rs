//! Draws the menu bar's components as one image. It has the ink of the bar, but for the items of
//! servers that have a color, which sit on a pill of it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use crate::config::{Config, Item, Look, MarkerShow, Metric, Naming};
use crate::engine::{Core, Snapshot, known};
use crate::fleet::FleetSnapshot;
use crate::frame::{Frame, Series, rate, scale};
use crate::mac::{self, Font};
use crate::server_list::{Marker, MarkerColor, MarkerIcon};

pub const HEIGHT: f32 = 22.0;
const SCALE: f32 = 2.0;
const GAP: f32 = 8.0;
/// Between two computers. Next to a pill, [`GAP`] is enough.
const GROUP_GAP: f32 = 16.0;
/// The rate whose room is kept. A wider one takes more.
const USUAL_RATE: &str = "8.8 MB";
const MARKER_GAP: f32 = 5.0;
/// The room a pill has at each end, and above and below it.
const PILL_PAD: f32 = 7.0;
const PILL_INSET: f32 = 1.0;
/// The side of an icon, whether a marker's or a metric's.
const ICON: f32 = 14.0;
/// How much of a server's pill, marker and dashes shows while it is offline.
pub const OFFLINE: f32 = 0.45;
const TOP: f32 = 4.0;
const BOTTOM: f32 = 18.0;
const GRAPH_WIDTH: f32 = 32.0;
/// The room between a graph and the outside of its frame.
const FRAME: f32 = 2.0;
/// The radius of round looks, centred on the bar.
const DIAL: f32 = 7.5;
/// Words beside or above a value.
const SMALL: f32 = 0.75;
/// The empty part of a shape.
const TRACK: f32 = 0.25;

thread_local! {
    /// The coverage of each SVG, by where it is in the program. There are only a few.
    static GLYPHS: RefCell<HashMap<*const u8, Rc<[u8]>>> = RefCell::default();
}

/// How much of each pixel an SVG covers, `ICON` points square.
fn glyph(svg: &'static str) -> Rc<[u8]> {
    let draw = || mac::glyph(svg, (ICON * SCALE) as usize).as_chunks::<4>().0.iter().map(|px| px[3]).collect();
    GLYPHS.with_borrow_mut(|drawn| drawn.entry(svg.as_ptr()).or_insert_with(draw).clone())
}

/// Coverage only: one byte per pixel, `HEIGHT` points tall.
#[derive(Clone, PartialEq)]
pub struct Strip {
    pub width: usize,
    pub coverage: Vec<u8>,
    pills: Vec<Pill>,
    /// Where each group ends, with half the gap after it, and the server it is of. `None` is this Mac.
    ends: Vec<(usize, Option<String>)>,
}

/// The color behind one group.
#[derive(Clone, PartialEq)]
struct Pill {
    columns: Range<usize>,
    color: MarkerColor,
    opacity: f32,
}

impl Pill {
    /// How much of a pixel it covers.
    fn cover(&self, x: usize, y: usize) -> f32 {
        let (half, middle) = ((HEIGHT / 2.0 - PILL_INSET) * SCALE, HEIGHT / 2.0 * SCALE);
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        let (left, right) = (self.columns.start as f32 + half, self.columns.end as f32 - half);
        // Never narrower than it is tall, so the ends of its middle line are in order.
        let from_line = (x - x.clamp(left, right.max(left))).hypot(y - middle);
        (half - from_line + 0.5).clamp(0.0, 1.0) * self.opacity
    }
}

impl Strip {
    pub fn points(&self) -> (f32, f32) { (self.width as f32 / SCALE, HEIGHT) }

    pub fn pixels(&self) -> (u32, u32) { (self.width as u32, (HEIGHT * SCALE) as u32) }

    /// The server whose readings are `x` points right of the middle, or else nearest to it. `None` is this Mac.
    pub fn server_at(&self, x: f32) -> Option<&str> {
        let x = x * SCALE + self.width as f32 / 2.0;
        self.ends.iter().find(|(end, _)| x < *end as f32).or(self.ends.last())?.1.as_deref()
    }

    pub fn has_color(&self) -> bool { !self.pills.is_empty() }

    pub fn rgba(&self, ink: [u8; 3]) -> Vec<u8> {
        let pixel = |(at, &a): (usize, &u8)| {
            let (x, y) = (at % self.width, at / self.width);
            let Some(pill) = self.pills.iter().find(|p| p.columns.contains(&x)) else { return [ink[0], ink[1], ink[2], a] };
            // The ink over the pill, and the pill over nothing.
            let above = f32::from(a) / 255.0;
            let below = pill.cover(x, y) * (1.0 - above);
            // A faded pill lets the bar through, so it takes the bar's ink.
            let ink = if pill.opacity < 1.0 { ink } else { pill.color.ink() };
            let color = pill.color.rgb();
            let mixed = |i: usize| ((f32::from(ink[i]) * above + f32::from(color[i]) * below) / (above + below).max(f32::EPSILON)).round() as u8;
            [mixed(0), mixed(1), mixed(2), ((above + below) * 255.0).round() as u8]
        };
        self.coverage.iter().enumerate().flat_map(pixel).collect()
    }
}

/// Items behind one marker.
struct Group<'a> {
    marker: Marker,
    show: MarkerShow,
    pill: Option<MarkerColor>,
    /// `None` while their server is offline.
    frame: Option<&'a Frame>,
    items: Vec<&'a Item>,
}

/// Paints into a strip, or only measures when there is no buffer yet.
struct Pen<'a> {
    strip: Option<&'a mut Strip>,
    x: f32,
    opacity: f32,
    /// The least that text shows, as small faint words are hard to read on a color.
    faintest: f32,
}

pub fn render(config: &Config, mac: &Frame, fleet: &FleetSnapshot) -> Strip {
    let visible = config.items.iter().enumerate().filter(|(_, item)| match fleet.frame_for(item, Some(mac)) {
        Some(frame) => item.metric.present(frame.now()) && (!item.quiet || frame.matters(item)),
        None => !item.quiet || !config.server_of(item).is_some_and(|s| s.hide_when_offline),
    });
    let mut groups = group_items(config, visible);
    let fallback = [Item::new(Metric::Cpu, Look::Bar, None)];
    let mut items = &config.items[..];
    // An empty status item has no width, so nothing could be clicked to get the app back.
    if groups.is_empty() {
        (groups, items) = (vec![vec![0]], &fallback);
    }
    let groups = groups.iter().map(|group| made(config, group.iter().map(|&at| &items[at]).collect(), mac, fleet));
    draw(&groups.collect::<Vec<_>>())
}

/// One item by itself, for the Menu Bar page.
pub fn render_item(config: &Config, item: &Item, mac: &Frame, fleet: &FleetSnapshot) -> Strip {
    draw(&[made(config, vec![item], mac, fleet)])
}

/// Puts each server's items together, where its first one is, and splits them where the marker they
/// choose changes. Items on a pill stay together whatever they choose. Takes and gives positions in `config.items`.
pub fn group_items<'a>(config: &Config, items: impl IntoIterator<Item = (usize, &'a Item)>) -> Vec<Vec<usize>> {
    let mut groups: Vec<(&Option<String>, MarkerShow, Vec<usize>)> = Vec::new();
    for (at, item) in items {
        let mut show = item.marker;
        show.color = config.pill(item).is_some();
        if show.color {
            show = MarkerShow { color: true, ..MarkerShow::default() };
        }
        let last = groups.iter().rposition(|g| *g.0 == item.server);
        match last {
            Some(last) if groups[last].1 == show => groups[last].2.push(at),
            _ => groups.insert(last.map_or(groups.len(), |last| last + 1), (&item.server, show, vec![at])),
        }
    }
    groups.into_iter().map(|g| g.2).collect()
}

/// The parts of the marker that lead a group: all that any of its items chose.
pub fn lead<'a>(items: impl IntoIterator<Item = &'a Item>) -> MarkerShow {
    items.into_iter().fold(MarkerShow::default(), |all, Item { marker, .. }| MarkerShow {
        icon: all.icon || marker.icon,
        label: all.label || marker.label,
        color: all.color || marker.color,
    })
}

fn made<'a>(config: &Config, items: Vec<&'a Item>, mac: &'a Frame, fleet: &'a FleetSnapshot) -> Group<'a> {
    let marker = config.server_of(items[0]).map(|s| s.marker.clone()).unwrap_or_else(|| {
        let icon = if mac.now().battery_present != 0 { MarkerIcon::Laptop } else { MarkerIcon::Desktop };
        Marker { label: "Mac".to_owned(), icon, color: None }
    });
    Group { marker, show: lead(items.iter().copied()), pill: config.pill(items[0]), frame: fleet.frame_for(items[0], Some(mac)), items }
}

fn system(size: f32, bold: bool) -> Font { Font { size, bold } }

fn draw(groups: &[Group]) -> Strip {
    let mut measure = Pen { strip: None, x: 0.0, opacity: 1.0, faintest: 0.0 };
    measure.groups(groups);
    let width = (measure.x * SCALE).ceil().max(2.0) as usize;
    let mut strip = Strip { width, coverage: vec![0; width * (HEIGHT * SCALE) as usize], pills: Vec::new(), ends: Vec::new() };
    Pen { strip: Some(&mut strip), x: 0.0, opacity: 1.0, faintest: 0.0 }.groups(groups);
    strip
}

impl Pen<'_> {
    fn groups(&mut self, groups: &[Group]) {
        for (i, group) in groups.iter().enumerate() {
            if i > 0 {
                let gap = if group.pill.is_some() || groups[i - 1].pill.is_some() { GAP } else { GROUP_GAP };
                self.x += gap;
                if let Some((end, _)) = self.strip.as_mut().and_then(|strip| strip.ends.last_mut()) {
                    *end += (gap * SCALE / 2.0) as usize;
                }
            }
            self.opacity = if group.frame.is_some() { 1.0 } else { OFFLINE };
            self.faintest = if group.pill.is_some() { 0.85 } else { 0.0 };
            let start = (self.x * SCALE).ceil() as usize;
            if group.pill.is_some() {
                self.x = start as f32 / SCALE + PILL_PAD;
            }
            if group.show.icon || group.show.label {
                self.marker(&group.marker, group.show);
            }
            for (i, item) in group.items.iter().enumerate() {
                if i > 0 {
                    self.x += GAP;
                }
                // Shapes start on a whole pixel, or their edges blur.
                self.x = (self.x * SCALE).ceil() / SCALE;
                match group.frame {
                    Some(frame) => self.item(item, frame),
                    None => self.offline(item),
                }
            }
            if let Some(color) = group.pill {
                self.x += PILL_PAD;
                let columns = start..(self.x * SCALE).ceil() as usize;
                if let Some(strip) = &mut self.strip {
                    strip.pills.push(Pill { columns, color, opacity: self.opacity });
                }
            }
            if let Some(strip) = &mut self.strip {
                strip.ends.push(((self.x * SCALE).ceil() as usize, group.items[0].server.clone()));
            }
        }
    }

    fn marker(&mut self, marker: &Marker, show: MarkerShow) {
        self.x = (self.x * SCALE).ceil() / SCALE;
        if show.icon {
            self.icon(marker.icon.glyph());
            self.x += if show.label { 3.0 } else { 0.0 };
        }
        if show.label {
            self.text(system(10.5, true), 14.8, &marker.label, 0.9);
        }
        self.x += MARKER_GAP;
    }

    /// An SVG, from a whole pixel on.
    fn icon(&mut self, svg: &'static str) {
        if let Some(strip) = &mut self.strip {
            let side = (ICON * SCALE) as usize;
            let first = ((HEIGHT - ICON) / 2.0 * SCALE) as usize * strip.width + (self.x * SCALE) as usize;
            for (at, alpha) in glyph(svg).iter().enumerate() {
                strip.coverage[first + at / side * strip.width + at % side] = (f32::from(*alpha) * self.opacity).round() as u8;
            }
        }
        self.x += ICON;
    }

    /// Draws what says which metric an item is, if anything does. The battery's icon shows its state in `s`.
    fn name(&mut self, item: &Item, s: Option<&Snapshot>) -> bool {
        if !item.takes_naming() {
            return false;
        }
        match (item.naming, item.metric.glyph()) {
            (Naming::Nothing, _) => return false,
            // Its arrows say it already.
            (Naming::Icon, _) if (item.metric, item.look) == (Metric::Network, Look::Stacked) => return false,
            (Naming::Icon, Some(svg)) => self.icon(svg),
            (Naming::Icon, None) => self.battery(s.map_or(0.0, |s| item.metric.fraction(s)), s.is_some_and(Snapshot::charging)),
            (Naming::Caption, _) => {
                let font = system(6.5, true);
                let letters = item.metric.letters().split_terminator("").skip(1);
                let width = letters.clone().map(|letter| font.width(letter)).fold(0.0, f32::max);
                for (letter, baseline) in letters.zip([7.4, 13.4, 19.4]) {
                    self.centred(font, baseline, letter, 0.9, width);
                }
                self.x += width;
            }
        }
        self.x = ((self.x + 3.0) * SCALE).ceil() / SCALE;
        true
    }

    /// A battery as macOS draws it, full to `charge`, with a bolt over it while it charges.
    fn battery(&mut self, charge: f32, charging: bool) {
        let (left, width) = (self.x, 22.0);
        self.round([left, 5.0, width, 12.0], 3.5, Some(1.0), 0.6);
        self.round([left + 2.0, 7.0, (width - 4.0) * charge, 8.0], 1.5, None, 1.0);
        self.rect(left + width + 0.5, 9.0, 1.5, 4.0, 0.6);
        if charging {
            self.bolt(left + width / 2.0);
        }
        self.x += width + 2.0;
    }

    /// A bolt around `middle`, with a clear edge so that it shows over a full battery and an empty one.
    fn bolt(&mut self, middle: f32) {
        const CORNERS: [[f32; 2]; 6] = [[1.5, -7.5], [-4.5, 1.0], [-0.5, 1.0], [-1.5, 7.5], [4.5, -1.0], [0.5, -1.0]];
        const EDGE: f32 = 1.25;
        let Some(strip) = &mut self.strip else { return };
        let reach = 6.0;
        for row in 0..(HEIGHT * SCALE) as usize {
            for column in ((middle - reach) * SCALE) as usize..(((middle + reach) * SCALE) as usize).min(strip.width) {
                let (x, y) = ((column as f32 + 0.5) / SCALE - middle, (row as f32 + 0.5) / SCALE - HEIGHT / 2.0);
                let (mut nearest, mut inside) = (f32::MAX, false);
                for (i, [ax, ay]) in CORNERS.into_iter().enumerate() {
                    let [bx, by] = CORNERS[(i + 1) % CORNERS.len()];
                    let (dx, dy) = (bx - ax, by - ay);
                    let along = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    nearest = nearest.min((x - ax - along * dx).hypot(y - ay - along * dy));
                    inside ^= (ay > y) != (by > y) && x < ax + (y - ay) / dy * dx;
                }
                let depth = if inside { nearest } else { -nearest };
                let cover = |depth: f32| (depth * SCALE + 0.5).clamp(0.0, 1.0);
                let pixel = &mut strip.coverage[row * strip.width + column];
                let under = f32::from(*pixel) * (1.0 - cover(depth + EDGE));
                *pixel = (cover(depth) * self.opacity * 255.0).max(under).round() as u8;
            }
        }
    }

    /// Dashes, so that a server that is offline never shows an old reading or a zero.
    fn offline(&mut self, item: &Item) {
        let named = self.name(item, None);
        match item.look {
            _ if named => self.value("–", "–"),
            Look::Value => self.value("–", "–"),
            Look::Labelled => self.labelled(item.metric, "–", "–"),
            Look::Stacked => self.stacked(item.metric, system(10.5, true), "–", "–", 0.0),
            _ => self.stacked(item.metric, system(11.0, false), "–", "–", 18.0),
        }
    }

    fn item(&mut self, item: &Item, frame: &Frame) {
        let (s, &Item { metric, look, naming, .. }) = (frame.now(), item);
        self.name(item, Some(s));
        // Without its icon, a battery that charges has the bolt before its reading.
        if metric == Metric::Battery && s.charging() && !(item.takes_naming() && naming == Naming::Icon) {
            self.bolt(self.x + 4.5);
            self.x += 12.0;
        }
        let (value, usual) = metric.value(s);
        match look {
            Look::Value => match metric {
                Metric::Network => self.rates(["↓", "↑"], [s.net_down, s.net_up]),
                Metric::Disk => self.rates(["R ", "W "], [s.disk_read, s.disk_write]),
                _ => self.value(&value, usual),
            },
            Look::Labelled => self.labelled(metric, &value, usual),
            Look::Stacked => match metric {
                Metric::Network => self.pair(["↑", "↓"], [s.net_up, s.net_down]),
                Metric::Disk => self.pair(["R", "W"], [s.disk_read, s.disk_write]),
                _ => self.stacked(metric, system(10.5, true), &value, usual, 0.0),
            },
            Look::Bar => {
                let small = system(7.5, true);
                let caption = self.caption(metric);
                let width = small.width(&caption).max(26.0);
                self.centred(small, 9.6, &caption, SMALL, width);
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
            Look::Ring => self.ring(metric, naming, s),
            Look::RingValue => {
                self.ring(metric, naming, s);
                self.x += 4.0;
                self.value(&value, usual);
            }
            Look::Gauge => {
                // Three quarters of a turn, from lower left to lower right.
                self.sector([DIAL - 2.5, DIAL], [-0.375, 0.375], TRACK);
                self.sector([DIAL - 2.5, DIAL], [-0.375, 0.75 * metric.fraction(s) - 0.375], 1.0);
                self.initial(metric, naming);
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
                self.value(&value, usual);
            }
            Look::Cores => self.cores(s.cores()),
        }
    }

    fn caption(&self, metric: Metric) -> String {
        metric.short().to_owned()
    }

    fn text(&mut self, font: Font, baseline: f32, text: &str, opacity: f32) {
        self.draw(font, self.x, baseline, text, opacity);
        self.x += font.width(text);
    }

    /// In room for the usual value, so the bar doesn't shuffle as digits change. It keeps to the right,
    /// as room left after it would widen the gap to the next item.
    fn value(&mut self, value: &str, usual: &str) {
        let font = system(12.0, false);
        let (own, usual) = (font.width(value), font.width(usual));
        self.draw(font, self.x + (usual - own).max(0.0), 15.2, value, 1.0);
        self.x += usual.max(own);
    }

    /// Two rates side by side, each after its mark.
    fn rates(&mut self, marks: [&str; 2], rates: [f32; 2]) {
        let font = system(12.0, false);
        for (i, (mark, v)) in marks.into_iter().zip(rates).enumerate() {
            self.x += if i > 0 { font.width(" ") } else { 0.0 };
            self.text(font, 15.2, mark, 1.0);
            self.value(&rate(v), USUAL_RATE);
        }
    }

    fn labelled(&mut self, metric: Metric, value: &str, usual: &str) {
        self.text(system(12.0, false), 15.2, &self.caption(metric), SMALL);
        self.x += 4.0;
        self.value(value, usual);
    }

    /// The caption over the value, at least `room` wide.
    fn stacked(&mut self, metric: Metric, font: Font, value: &str, usual: &str, room: f32) {
        let (small, caption) = (system(7.5, true), self.caption(metric));
        let width = small.width(&caption).max(font.width(usual)).max(font.width(value)).max(room);
        self.centred(small, 8.6, &caption, SMALL, width);
        self.centred(font, 18.4, value, 1.0, width);
        self.x += width;
    }

    fn pair(&mut self, marks: [&str; 2], rates: [f32; 2]) {
        let font = system(9.0, false);
        let mark = font.width(marks[0]).max(font.width(marks[1])) + 3.0;
        let values = rates.map(rate);
        let width = mark + values.iter().map(|value| font.width(value)).fold(font.width(USUAL_RATE), f32::max);
        for ((sign, value), baseline) in marks.into_iter().zip(values).zip([9.4, 18.8]) {
            self.draw(font, self.x, baseline, sign, SMALL);
            self.draw(font, self.x + width - font.width(&value), baseline, &value, 1.0);
        }
        self.x += width;
    }

    fn centred(&mut self, font: Font, baseline: f32, text: &str, opacity: f32, width: f32) {
        self.draw(font, self.x + (width - font.width(text)) / 2.0, baseline, text, opacity);
    }

    fn draw(&mut self, font: Font, x: f32, baseline: f32, text: &str, opacity: f32) {
        if let Some(strip) = &mut self.strip {
            font.draw(&mut strip.coverage, strip.width, SCALE, [x, baseline], text, opacity.max(self.faintest) * self.opacity);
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

    fn ring(&mut self, metric: Metric, naming: Naming, s: &Snapshot) {
        self.sector([DIAL - 2.5, DIAL], [0.0, 1.0], TRACK);
        self.shares(DIAL - 2.5, metric, s);
        self.initial(metric, naming);
        self.x += DIAL * 2.0;
    }

    /// The metric's first letter, inside a ring that nothing else names.
    fn initial(&mut self, metric: Metric, naming: Naming) {
        if naming != Naming::Nothing {
            return;
        }
        let letter = &self.caption(metric)[..1];
        self.centred(system(7.5, true), 13.7, letter, 0.9, DIAL * 2.0);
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

    /// One sample per point, in a frame. The first series is a filled area, the second a line.
    fn graph(&mut self, series: &[Series], frame: &Frame) {
        let columns = GRAPH_WIDTH as usize;
        let lines: Vec<Vec<f32>> = series.iter().map(|&s| frame.line(s, columns)).collect();
        let (low, high) = scale(series, lines.iter().flatten().copied());
        self.round([self.x, TOP - 0.5, GRAPH_WIDTH + FRAME * 2.0, BOTTOM - TOP + 1.0], 3.5, Some(1.0), 0.45);
        let (left, base) = (self.x + FRAME, BOTTOM - FRAME + 0.5);
        for (n, line) in lines.iter().enumerate() {
            let start = left + (columns - line.len()) as f32;
            let mut before = None;
            for (i, v) in line.iter().enumerate() {
                if !v.is_finite() {
                    before = None;
                    continue;
                }
                let height = ((v - low) / (high - low)).clamp(0.0, 1.0) * (base - TOP - FRAME - 0.5);
                let x = start + i as f32;
                let last = before.replace(height).unwrap_or(height);
                if n == 0 {
                    self.rect(x, base - height, 1.0, height, 0.45);
                }
                self.rect(x, base - height.max(last) - 1.0, 1.0, (height - last).abs().max(1.0), 1.0);
            }
        }
        self.x += GRAPH_WIDTH + FRAME * 2.0;
    }

    /// A box in points with round corners, or only the `line` around the inside of its edge.
    fn round(&mut self, [x, y, w, h]: [f32; 4], radius: f32, line: Option<f32>, opacity: f32) {
        let Some(strip) = &mut self.strip else { return };
        let [left, top, w, h] = [x, y, w, h].map(|v| v * SCALE);
        let radius = (radius * SCALE).min(w / 2.0).min(h / 2.0);
        for row in top as usize..(top + h).ceil() as usize {
            for column in left as usize..((left + w).ceil() as usize).min(strip.width) {
                let from_middle = [(column as f32 + 0.5 - left - w / 2.0).abs() - w / 2.0, (row as f32 + 0.5 - top - h / 2.0).abs() - h / 2.0];
                let [dx, dy] = from_middle.map(|d| d + radius);
                // How far inside the edge the pixel's middle is.
                let inside = radius - dx.max(0.0).hypot(dy.max(0.0)) - dx.max(dy).min(0.0);
                let cover = |inside: f32| (inside + 0.5).clamp(0.0, 1.0);
                let cover = (cover(inside) - line.map_or(0.0, |line| cover(inside - line * SCALE))) * opacity * self.opacity;
                let pixel = &mut strip.coverage[row * strip.width + column];
                *pixel = (*pixel).max((cover * 255.0).round() as u8);
            }
        }
    }

    /// A box in points. Edges that fall inside a pixel cover part of it.
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        let Some(strip) = &mut self.strip else { return };
        let [left, top, right, bottom] = [x, y, x + w, y + h].map(|v| v * SCALE);
        let overlap = |pixel: usize, from: f32, to: f32| (to.min(pixel as f32 + 1.0) - from.max(pixel as f32)).max(0.0);
        for row in top as usize..(bottom.ceil() as usize).min((HEIGHT * SCALE) as usize) {
            for column in left as usize..(right.ceil() as usize).min(strip.width) {
                let cover = overlap(column, left, right) * overlap(row, top, bottom) * opacity * self.opacity;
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
    use crate::fleet::{ServerSnapshot, ServerState};
    use crate::recorder::Record;
    use crate::server_list::ServerEntry;

    fn frame() -> Arc<Frame> {
        let now = Snapshot { cpu_usage: 45.0, memory_total: 100, memory_used: 50, ..Snapshot::default() };
        Arc::new(Frame::new(VecDeque::from([Arc::new(now)]), Record::default(), Arc::default(), None))
    }

    /// Two readings of the server `prod`, and between them one of this Mac.
    fn config() -> Config {
        let prod = |metric| Item::new(metric, Look::Value, Some("prod".into()));
        Config {
            servers: vec![ServerEntry::new("prod")],
            items: vec![prod(Metric::Cpu), Item::new(Metric::Cpu, Look::Value, None), prod(Metric::Memory)],
            ..Config::default()
        }
    }

    #[test]
    fn a_servers_color_is_behind_its_items_and_other_readings_follow_the_menu_bars_ink() {
        let mut config = config();
        config.servers[0].marker.color = Some(MarkerColor::Orange);
        let online = ServerSnapshot { state: ServerState::Online, frame: Some(frame()), ..ServerSnapshot::default() };
        let fleet = FleetSnapshot { servers: BTreeMap::from([("prod".into(), online)]), ..FleetSnapshot::default() };
        // With no icon or label, the color alone tells the server apart.
        for item in &mut config.items {
            item.marker = MarkerShow { color: true, ..MarkerShow::default() };
        }
        let strip = render(&config, &frame(), &fleet);
        assert!(strip.has_color());
        for ink in [[255; 3], [0; 3]] {
            let pixels = strip.rgba(ink);
            let shows = |rgb: [u8; 3]| pixels.as_chunks::<4>().0.iter().any(|px| px[3] > 0 && px[..3] == rgb);
            assert!(shows(MarkerColor::Orange.rgb()) && shows(MarkerColor::Orange.ink()) && shows(ink));
        }
    }

    #[test]
    fn no_reading_leaves_room_after_it_and_digits_dont_move_the_bar() {
        let readings = |v: f32| {
            let bytes = v * 1000.0;
            let now = Snapshot {
                cpu_usage: v, gpu_usage: v, memory_total: 100, memory_used: v as u64, memory_pressure_percent: v, cpu_temp: v, system_watts: v,
                battery_present: 1, battery_percent: v, net_down: bytes, net_up: bytes, disk_read: bytes, disk_write: bytes,
                fans: vec![v * 50.0],
                cores: vec![Core { kind: 'P', usage: v, mhz: 3000.0 }],
                ..Snapshot::default()
            };
            Frame::new(VecDeque::from([Arc::new(now)]), Record::default(), Arc::default(), None)
        };
        for metric in Metric::ALL {
            for (&look, naming) in metric.looks().iter().flat_map(|look| [Naming::Nothing, Naming::Icon].map(|naming| (look, naming))) {
                let item = Item { naming, ..Item::new(metric, look, None) };
                let strip = |v| render_item(&config(), &item, &readings(v), &FleetSnapshot::default());
                for v in [0.0, 5.0, 12.0, 44.0, 100.0] {
                    let strip = strip(v);
                    let last = (0..strip.coverage.len()).filter(|&at| strip.coverage[at] > 0).map(|at| at % strip.width).max().unwrap();
                    let room = (strip.width - 1 - last) as f32 / SCALE;
                    // Stacked words are centred, so a short one has some room on both sides.
                    let most = if look == Look::Stacked { 6.0 } else { 2.0 };
                    assert!(room <= most, "{room} points after {metric:?} as {look:?} at {v}");
                }
                // Fans stand still or spin at thousands. Room for both would be a gap whenever they are still.
                if metric != Metric::Fan {
                    assert_eq!(strip(5.0).width, strip(98.0).width, "{metric:?} as {look:?}");
                }
            }
        }
    }

    #[test]
    fn a_charging_battery_shows_it_however_it_looks() {
        let draw = |item: &Item, battery_charging| {
            let s = Snapshot { battery_present: 1, battery_percent: 23.0, battery_charging, ..Snapshot::default() };
            let frame = Frame::new(VecDeque::from([Arc::new(s)]), Record::default(), Arc::default(), None);
            render_item(&config(), item, &frame, &FleetSnapshot::default()).coverage
        };
        for &look in Metric::Battery.looks() {
            for naming in [Naming::Icon, Naming::Caption, Naming::Nothing] {
                let item = Item { naming, ..Item::new(Metric::Battery, look, None) };
                assert!(draw(&item, 1) != draw(&item, 0), "{look:?} named by {naming:?}");
            }
        }
    }

    #[test]
    fn a_press_finds_the_server_whose_readings_it_is_on() {
        let mut config = config();
        // This Mac first, then both of the server's.
        config.items.swap(0, 1);
        for color in [None, Some(MarkerColor::Purple)] {
            config.servers[0].marker.color = color;
            for item in &mut config.items {
                item.marker = MarkerShow::ALL;
            }
            let strip = render(&config, &frame(), &FleetSnapshot::default());
            let half = strip.points().0 / 2.0;
            let mac = render_item(&config, &config.items[0], &frame(), &FleetSnapshot::default()).points().0;
            let found = [-half - 3.0, -half + mac, mac + GROUP_GAP - half, half - 1.0, half + 3.0].map(|x| strip.server_at(x));
            assert_eq!(found, [None, None, Some("prod"), Some("prod"), Some("prod")]);
        }
    }

    #[test]
    fn a_quiet_item_of_an_offline_server_shows_unless_the_server_hides_it() {
        let mut config = config();
        config.items[0].quiet = true;
        let mut width = |hide| {
            config.servers[0].hide_when_offline = hide;
            render(&config, &frame(), &FleetSnapshot::default()).width
        };
        assert!(width(false) > width(true));
    }

    #[test]
    fn an_offline_item_says_what_it_is_even_without_its_arrows() {
        let width = |metric| {
            let item = Item { marker: MarkerShow::default(), ..Item::new(metric, Look::Stacked, Some("prod".into())) };
            render_item(&config(), &item, &frame(), &FleetSnapshot::default()).width as f32
        };
        let dash = system(12.0, false).width("–") * SCALE;
        assert!(width(Metric::Network) > dash.ceil() && width(Metric::Disk) > dash.ceil());
    }

    #[test]
    fn server_items_share_a_marker_until_one_chooses_another() {
        let mut config = config();
        let mut width = |second: MarkerShow| {
            config.items[2].marker = second;
            render(&config, &frame(), &FleetSnapshot::default()).width
        };
        let none = MarkerShow::default();
        let shared = width(MarkerShow::ALL);
        let [bare, icon, label] = [none, MarkerShow { icon: true, ..none }, MarkerShow { label: true, ..none }].map(&mut width);
        assert!(shared < bare && bare < icon && bare < label && icon != label, "{shared} {bare} {icon} {label}");
        // The server has no color, so choosing one doesn't call for a second marker.
        assert_eq!(width(MarkerShow { color: false, ..MarkerShow::ALL }), shared);
    }

    #[test]
    fn items_on_a_pill_share_it_and_one_marker_whatever_parts_they_choose() {
        let mut config = config();
        config.servers[0].marker.color = Some(MarkerColor::Purple);
        let color = MarkerShow { color: true, ..MarkerShow::default() };
        let mut strip = |first, second| {
            (config.items[0].marker, config.items[2].marker) = (first, second);
            render(&config, &frame(), &FleetSnapshot::default())
        };
        let icon = MarkerShow { icon: true, ..color };
        let both = strip(icon, icon);
        assert_eq!(both.pills.len(), 1);
        assert!(strip(icon, color) == both && strip(color, icon) == both);
    }
}
