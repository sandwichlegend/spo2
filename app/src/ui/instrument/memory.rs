//! The Instrument theme's Memory page: Display map, Color blocks, and Process tiles.

use rune::{Color, El, Shape, ShapeGradient, Tx, col, el, row, text};

use super::display::{SCREEN_INK, SCREEN_MUT, Trace, cursor, figure, mono, over, scope_panel, scope_panel_colored, screen_box, screen_header};
use super::{link_ink, process_icon, server_history_note};
use crate::config::{MemoryGraph, MemoryView};
use crate::engine::{Snapshot, Task, known};
use crate::frame::{Frame, HISTORY, Series, hours, memory, memory_percent, percent, scale};
use crate::ui::pages::{self, by_cpu};
use crate::ui::parts::{card, choice, choices, keyed, meter, note};
use crate::ui::readout::{self, viewed_label};
use crate::ui::skin::{Skin, hex};
use crate::ui::{Channel, Page, Ui};

const SWAP_GAP: f32 = 16.0;
const GAP: f32 = 4.0;
const TILE_GAP: f32 = 3.0;
const MAP_A_H: f32 = 290.0;
const MAP_B_H: f32 = 330.0;
const MAP_C_H: f32 = 300.0;

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Boxes keep a gap of `gap` between them, so the layout runs that much past the right and bottom edges.
fn past_edges(w: f32, h: f32, gap: f32) -> Rect {
    Rect { x: 0.0, y: 0.0, w: w + gap, h: h + gap }
}

/// Squarified treemap layout: returns each positive item placed inside `(x, y, w, h)`.
fn squarify<T>(items: Vec<(T, f64)>, bounds: Rect) -> Vec<(T, Rect)> {
    if bounds.w <= 0.0 || bounds.h <= 0.0 {
        return Vec::new();
    }
    let filtered: Vec<(T, f64)> = items.into_iter().filter(|(_, a)| a.is_finite() && *a > 0.0).collect();
    let sum: f64 = filtered.iter().map(|(_, a)| *a).sum();
    if filtered.is_empty() || sum <= 0.0 {
        return Vec::new();
    }
    let scale_k = f64::from(bounds.w) * f64::from(bounds.h) / sum;
    let mut queue: Vec<(T, f64)> = filtered.into_iter().map(|(item, a)| (item, a * scale_k)).collect();
    let mut out = Vec::with_capacity(queue.len());
    let (mut x, mut y, mut w, mut h) = (f64::from(bounds.x), f64::from(bounds.y), f64::from(bounds.w), f64::from(bounds.h));
    let (max_x, max_y) = (x + w, y + h);

    while !queue.is_empty() && w > 0.0 && h > 0.0 {
        let side = w.min(h);
        let mut take = 0usize;
        let mut row_sum = 0.0f64;
        let mut best = f64::INFINITY;
        while take < queue.len() {
            let next_sum = row_sum + queue[take].1;
            let d = next_sum / side;
            if d <= 0.0 {
                break;
            }
            let worst = queue[..=take].iter().fold(0.0f64, |acc, (_, s)| {
                let l = *s / d;
                acc.max((l / d).max(d / l))
            });
            if take > 0 && worst > best {
                break;
            }
            best = worst;
            row_sum = next_sum;
            take += 1;
        }
        if take == 0 {
            break;
        }
        let row_items: Vec<(T, f64)> = queue.drain(..take).collect();
        let last_row = queue.is_empty();
        let horizontal_split = w >= h;
        let d = if last_row {
            if horizontal_split { w } else { h }
        } else {
            (row_sum / side).min(if horizontal_split { w } else { h })
        };
        let mut offset = 0.0f64;
        let count = row_items.len();
        for (idx, (item, s)) in row_items.into_iter().enumerate() {
            let span = if idx + 1 == count {
                (side - offset).max(0.0)
            } else if row_sum > 0.0 {
                (s / row_sum * side).min((side - offset).max(0.0))
            } else {
                0.0
            };
            let rect = if horizontal_split {
                Rect {
                    x: x as f32,
                    y: (y + offset).min(max_y) as f32,
                    w: d.min(max_x - x).max(0.0) as f32,
                    h: span.min(max_y - (y + offset)).max(0.0) as f32,
                }
            } else {
                Rect {
                    x: (x + offset).min(max_x) as f32,
                    y: y as f32,
                    w: span.min(max_x - (x + offset)).max(0.0) as f32,
                    h: d.min(max_y - y).max(0.0) as f32,
                }
            };
            out.push((item, rect));
            offset += span;
        }
        if horizontal_split {
            x = (x + d).min(max_x);
            w = (max_x - x).max(0.0);
        } else {
            y = (y + d).min(max_y);
            h = (max_y - y).max(0.0);
        }
    }
    out
}

/// Coarse half-octave bucket so tiles hold still under normal memory jitter.
fn memory_bucket(bytes: u64) -> i32 {
    if bytes == 0 {
        return i32::MIN;
    }
    ((bytes as f64).log2() * 2.0).floor() as i32
}

/// Orders up to 12 tasks stably: coarse memory bucket descending, ties by pid ascending.
fn stable_tasks(tasks: &[Task]) -> Vec<&Task> {
    let mut list: Vec<&Task> = tasks.iter().take(12).filter(|t| t.memory > 0).collect();
    list.sort_by(|a, b| memory_bucket(b.memory).cmp(&memory_bucket(a.memory)).then_with(|| a.pid.cmp(&b.pid)));
    list
}

struct Breakdown {
    total: u64,
    held: u64,
    wired: u64,
    compressed: u64,
    cached: u64,
    free: u64,
    swap: u64,
    has_swap: bool,
    swap_cap: f64,
}

impl Breakdown {
    fn of(s: &Snapshot) -> Self {
        let total = s.memory_total.max(1);
        let mut held = s.memory_app.saturating_add(s.memory_compressed);
        let wired = s.memory_wired;
        if held == 0 && wired == 0 && s.memory_used > 0 {
            held = s.memory_used;
        }
        let used = held.saturating_add(wired);
        let cached = s.memory_cached;
        let free = total.saturating_sub(used.saturating_add(cached));
        let base_cap = total as f64 * 3.0 / 16.0;
        let swap_cap = (s.swap_used as f64).max(base_cap);
        Self {
            total,
            held,
            wired,
            compressed: s.memory_compressed,
            cached,
            free,
            swap: s.swap_used,
            has_swap: s.swap_used > 0 || s.swap_total > 0,
            swap_cap,
        }
    }

    fn non_free(&self) -> u64 {
        self.held.saturating_add(self.wired).saturating_add(self.cached)
    }
}

#[derive(Clone, Copy)]
enum TileKind<'a> {
    Task(&'a Task),
    Rest,
}

struct PlacedTile<'a> {
    kind: TileKind<'a>,
    bytes: u64,
    share_bytes: f64,
    rect: Rect,
}

/// Packs the top 12 tasks + muted "Everything else" slab inside `bounds`.
fn pack_tasks<'a>(s: &'a Snapshot, held: u64, bounds: Rect) -> Vec<PlacedTile<'a>> {
    if s.task_memory == 0 || held == 0 || bounds.w <= 0.0 || bounds.h <= 0.0 {
        return Vec::new();
    }
    let tasks = stable_tasks(s.top_memory());
    if tasks.is_empty() {
        return Vec::new();
    }
    let top_sum: u64 = tasks.iter().fold(0u64, |acc, t| acc.saturating_add(t.memory));
    let denom = s.task_memory.max(held).max(top_sum);
    if denom == 0 {
        return Vec::new();
    }
    let rest_mem = denom.saturating_sub(top_sum);
    let rest_share = rest_mem as f64 / denom as f64;
    let items: Vec<(&Task, f64)> = tasks.iter().map(|&t| (t, t.memory as f64 / denom as f64 * held as f64)).collect();

    let (task_bounds, rest_rect) = if rest_mem == 0 || rest_share <= 0.001 {
        (bounds, None)
    } else {
        let k = rest_share as f32;
        if bounds.w * (1.0 - k) > bounds.h * 0.8 || bounds.w > bounds.h {
            let tw = bounds.w * (1.0 - k);
            (
                Rect { x: bounds.x, y: bounds.y, w: tw, h: bounds.h },
                Some(Rect { x: bounds.x + tw, y: bounds.y, w: (bounds.w - tw).max(0.0), h: bounds.h }),
            )
        } else {
            let th = bounds.h * (1.0 - k);
            (
                Rect { x: bounds.x, y: bounds.y, w: bounds.w, h: th },
                Some(Rect { x: bounds.x, y: bounds.y + th, w: bounds.w, h: (bounds.h - th).max(0.0) }),
            )
        }
    };

    let mut out: Vec<PlacedTile<'a>> = squarify(items, task_bounds)
        .into_iter()
        .map(|(t, rect)| PlacedTile {
            kind: TileKind::Task(t),
            bytes: t.memory,
            share_bytes: t.memory as f64 / denom as f64 * held as f64,
            rect,
        })
        .collect();
    if let Some(rect) = rest_rect {
        out.push(PlacedTile {
            kind: TileKind::Rest,
            bytes: rest_mem,
            share_bytes: rest_share * held as f64,
            rect,
        });
    }
    out
}

fn pct_words(bytes: f64, total: u64) -> String {
    let pct = bytes / total.max(1) as f64 * 100.0;
    if pct < 1.0 { "<1%".into() } else { format!("{}%", pct.round() as u32) }
}

/// The size a percentage is drawn at, or none when it can't fit in `width`.
fn pct_size(pct: &str, wanted: f32, max: f32, width: f32) -> Option<f32> {
    let size = wanted.clamp(11.0, max).min(width / ((pct.len() + 1) as f32 * 0.6));
    (size >= 11.0).then_some(size)
}

fn swap_color(skin: &Skin) -> Color {
    hex(if skin.dark { 0xb9a3ff } else { 0x7a5bc7 })
}

/// Alpha-over in encoded sRGB, matching screen blending rather than linear interpolation.
fn srgb_over(top: Color, alpha: f32, under: Color) -> Color {
    let [tr, tg, tb, _] = top.premul_srgb(1.0);
    let [ur, ug, ub, _] = under.premul_srgb(1.0);
    let chan = |t: f32, u: f32| ((t * alpha + u * (1.0 - alpha)).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::srgb_u8(chan(tr, ur), chan(tg, ug), chan(tb, ub))
}

/// Colour for a memory pressure level on dark glass / dark cards, or on a white light-mode card.
fn pressure_color(level: u32, dark_bg: bool) -> Color {
    match (level, dark_bg) {
        (2, true) => hex(0xffb256),
        (4, true) => hex(0xf0605f),
        (_, true) => hex(0x46c39a),
        (2, false) => hex(0xc97a12),
        (4, false) => hex(0xd63b3a),
        (_, false) => hex(0x1f9d76),
    }
}

fn pressure_meter(skin: &Skin, pressure: u32, pct: f32) -> Option<El> {
    let (word, lit) = match pressure {
        1 => ("Normal", 1usize),
        2 => ("High", 2usize),
        4 => ("Critical", 3usize),
        _ => return None,
    };
    let color = pressure_color(pressure, true);
    let (title, label) = match known(pct) {
        Some(v) => {
            let p = percent(v);
            (format!("Pressure {p}"), format!("Memory pressure {p}, {word}"))
        }
        None => ("Pressure".to_owned(), format!("Memory pressure {word}")),
    };
    let unlit = Color::WHITE.alpha(31.0 / 255.0);
    let bars = (0..3).map(|i| {
        el().key(format!("seg{i}")).size(46.0, 8.0).radius(3.0).fill(if i < lit { color } else { unlit }).a11y_hidden()
    });
    Some(
        col()
            .key("pressure")
            .role("img")
            .label(label)
            .w(144.0)
            .gap(6.0)
            .child(
                row()
                    .key("head")
                    .w_full()
                    .justify_between()
                    .child(text(title).key("lbl").font(skin.font(12.0, 400.0)).color(hex(SCREEN_MUT)))
                    .child(text(word).key("level").font(skin.font(12.0, 600.0)).color(color)),
            )
            .child(row().key("bars").gap(3.0).children(bars)),
    )
}

fn memory_glass(ui: &Ui, skin: &Skin, s: &Snapshot, right_extra: Option<El>, body: El) -> El {
    let color = Channel::Memory.color();
    let (num, unit) = readout::split(percent(memory_percent(s)));
    let about = format!("{} of {}", memory(s.memory_used), memory(s.memory_total));
    let pressure = pressure_meter(skin, s.memory_pressure, s.memory_pressure_percent);

    let mut right = row().key("right").items_end().gap(14.0);
    if let Some(p) = pressure {
        right = right.child(p);
    }
    if let Some(extra) = right_extra {
        right = right.child(extra);
    }

    let headline = row()
        .key("metric-headline")
        .w_full()
        .items_end()
        .gap(12.0)
        .pb(12.0)
        .child(
            col()
                .key("reading")
                .grow(1.0)
                .flex_basis(0.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text("MEMORY").key("caption").font(mono(11.5, 550.0).tracking(1.3)).color(color))
                .child(
                    row()
                        .key("val-row")
                        .items_baseline()
                        .gap(10.0)
                        .child(figure(skin, (num, &unit), [46.0, 1.04, -1.5, 3.0], color))
                        .child(text(about).key("about").truncate().font(skin.font(12.5, 400.0)).color(hex(SCREEN_MUT))),
                ),
        )
        .child(right);

    screen_box(
        skin,
        "screen",
        15.0,
        col().w_full().px(21.0).child(screen_header(ui, color, true)).child(headline).child(body),
    )
}

struct SwitchOption {
    key: &'static str,
    words: &'static str,
    on: bool,
    press: fn(&mut Ui, &mut Tx),
}

fn glass_switch(skin: &Skin, label: &'static str, options: &[SwitchOption]) -> El {
    let pad_x = if options.len() > 2 { 9.0 } else { 11.0 };
    let mut group = row()
        .key("view-switch")
        .role("radiogroup")
        .label(label)
        .padding(2.0)
        .gap(1.0)
        .radius(9.0)
        .fill(hex(0x767680).alpha(0.24));
    for opt in options {
        let base = row()
            .key(opt.key)
            .role("radio")
            .label(opt.words)
            .checked(opt.on)
            .focusable(true)
            .h(24.0)
            .px(pad_x)
            .center()
            .radius(7.0)
            .on_press(opt.press)
            .child(
                text(opt.words)
                    .key("words")
                    .font(skin.font(12.0, if opt.on { 600.0 } else { 500.0 }))
                    .color(hex(if opt.on { SCREEN_INK } else { SCREEN_MUT }))
                    .a11y_hidden(),
            );
        group = group.child(if opt.on { base.fill(Color::WHITE.alpha(0.18)) } else { base.hover(Color::WHITE.alpha(0.08)) });
    }
    group
}

fn sparkline(ui: &Ui, show_pressure: bool, width: f32) -> El {
    let (series, color, colors) = if show_pressure {
        let palette = ui
            .source()
            .map(|f| f.pressure_levels(HISTORY).into_iter().map(|l| pressure_color(l, true)).collect());
        (Series::Pressure, pressure_color(1, true), palette)
    } else {
        (Series::Memory, Channel::Memory.color(), None)
    };
    let line: Vec<f32> = ui.source().map(|f| f.line(series, HISTORY)).unwrap_or_default();
    let bounds = scale(&[series], line.iter().copied());
    let trace = Trace { line, bounds, color, colors, width: 2.0, fill: 0.095 };
    let end = trace.clone();
    let back = ui.back_pos();
    el().key("sparkline")
        .size(width, 34.0)
        .a11y_hidden()
        .shape_with(move |size, _| cursor(trace.draw(Shape::new(), size), back, size))
        .child(over("dot").shape_with(move |size, _| end.dot(back.unwrap_or(0), size, 3.5)))
}

fn memory_scope(ui: &Ui, show_pressure: bool, height: f32) -> El {
    if show_pressure {
        let point_colors = ui
            .source()
            .map(|f| f.pressure_levels(HISTORY).into_iter().map(|l| pressure_color(l, true)).collect());
        scope_panel_colored(ui, &[Series::Pressure], vec![pressure_color(1, true)], point_colors, false, height, None).pb(14.0)
    } else {
        scope_panel(ui, &[Series::Memory], vec![Channel::Memory.color()], false, height, None).pb(14.0)
    }
}

/// Splits width into RAM map width and swap slot width so both share the same px² per GB.
fn split_swap_width(total_w: f32, ram_ref: f64, b: &Breakdown) -> (f32, Option<(f32, f32)>) {
    if !b.has_swap || ram_ref <= 0.0 {
        return (total_w, None);
    }
    let avail = (total_w - SWAP_GAP).max(0.0);
    let ratio = b.swap_cap / ram_ref;
    let ram_w = (avail / (1.0 + ratio) as f32).floor();
    let swap_w = (avail - ram_w).max(0.0);
    let fill_frac = (b.swap as f64 / b.swap_cap.max(1.0)) as f32;
    (ram_w, Some((swap_w, fill_frac)))
}

/// Dashed rounded rectangle border + 14 px background grid for the Free block in View A.
fn free_grid_shape([w, h]: [f32; 2], border_color: Color) -> Shape {
    let mut shape = Shape::new();
    let grid = Color::WHITE.alpha(0.043);
    let mut y = 14.0;
    while y < h - 1.0 {
        shape = shape.rect([1.0, y, (w - 2.0).max(0.0), 1.0], grid);
        y += 14.0;
    }
    let mut x = 14.0;
    while x < w - 1.0 {
        shape = shape.rect([x, 1.0, 1.0, (h - 2.0).max(0.0)], grid);
        x += 14.0;
    }
    // Sample the rounded perimeter and emit dash segments (4 px on, 3 px off).
    let r = 6.5f32.min((w - 1.0) * 0.5).min((h - 1.0) * 0.5).max(0.0);
    let (x0, y0, x1, y1) = (0.5, 0.5, (w - 0.5).max(0.5), (h - 0.5).max(0.5));
    let mut pts = Vec::with_capacity(48);
    let arc = |pts: &mut Vec<[f32; 2]>, cx: f32, cy: f32, start: f32, end: f32| {
        const STEPS: usize = 5;
        for i in 0..=STEPS {
            let a = start + (end - start) * i as f32 / STEPS as f32;
            pts.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    };
    let frac = std::f32::consts::FRAC_PI_2;
    arc(&mut pts, x1 - r, y0 + r, -frac, 0.0);
    arc(&mut pts, x1 - r, y1 - r, 0.0, frac);
    arc(&mut pts, x0 + r, y1 - r, frac, std::f32::consts::PI);
    arc(&mut pts, x0 + r, y0 + r, std::f32::consts::PI, 3.0 * frac);
    if let Some(&first) = pts.first() {
        pts.push(first);
    }
    let (dash_on, dash_off) = (4.0f32, 3.0f32);
    let period = dash_on + dash_off;
    let mut dist = 0.0f32;
    for seg in pts.windows(2) {
        let ([ax, ay], [bx, by]) = (seg[0], seg[1]);
        let len = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt();
        if len <= 1e-4 {
            continue;
        }
        let mut t = 0.0f32;
        while t < len {
            let phase = (dist + t) % period;
            if phase < dash_on {
                let step = (dash_on - phase).min(len - t);
                let (u0, u1) = (t / len, (t + step) / len);
                shape = shape.stroke(
                    vec![[ax + (bx - ax) * u0, ay + (by - ay) * u0], [ax + (bx - ax) * u1, ay + (by - ay) * u1]],
                    1.0,
                    border_color,
                );
                t += step;
            } else {
                t += (period - phase).min(len - t);
            }
        }
        dist += len;
    }
    shape
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GroupKind {
    Proc,
    Cached,
    Wired,
    Free,
}

struct Group {
    kind: GroupKind,
    name: &'static str,
    bytes: u64,
    note: String,
    glass: u32,
    frame: u32,
    inner: u32,
}

fn memory_groups(b: &Breakdown, include_free: bool) -> Vec<Group> {
    let proc_note = if b.compressed > 0 { format!("{} of it compressed", memory(b.compressed)) } else { String::new() };
    let mut list = vec![
        Group { kind: GroupKind::Proc, name: "Apps and processes", bytes: b.held, note: proc_note, glass: 0x72c0ff, frame: 0x1a56a3, inner: 0x336eb8 },
        Group { kind: GroupKind::Cached, name: "Cached files", bytes: b.cached, note: "given back when apps need it".into(), glass: 0xa2b6bf, frame: 0x4b4d57, inner: 0x666873 },
        Group { kind: GroupKind::Wired, name: "Wired", bytes: b.wired, note: "the system itself".into(), glass: 0xffc27a, frame: 0x7c3d10, inner: 0x9c582a },
    ];
    if include_free {
        list.push(Group { kind: GroupKind::Free, name: "Free", bytes: b.free, note: String::new(), glass: 0x7f939c, frame: 0, inner: 0 });
    }
    list
}

/// Lays out "Apps and processes" on the left and squarifies the remaining non-zero groups on the right.
fn layout_groups(groups: Vec<Group>, Rect { w, h, .. }: Rect) -> Vec<(Group, Rect)> {
    let active: Vec<Group> = groups.into_iter().filter(|g| g.bytes > 0).collect();
    let sum: f64 = active.iter().map(|g| g.bytes as f64).sum();
    if active.is_empty() || sum <= 0.0 || w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let mut iter = active.into_iter();
    let first = iter.next().expect("active is non-empty");
    let mut rest: Vec<Group> = iter.collect();
    rest.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    if first.kind != GroupKind::Proc {
        rest.insert(0, first);
        return squarify(rest.into_iter().map(|g| { let a = g.bytes as f64; (g, a) }).collect(), Rect { x: 0.0, y: 0.0, w, h });
    }
    if rest.is_empty() {
        return vec![(first, Rect { x: 0.0, y: 0.0, w, h })];
    }
    let pw = (f64::from(w) * first.bytes as f64 / sum) as f32;
    let mut out = vec![(first, Rect { x: 0.0, y: 0.0, w: pw, h })];
    let rest_items: Vec<(Group, f64)> = rest.into_iter().map(|g| { let a = g.bytes as f64; (g, a) }).collect();
    out.extend(squarify(rest_items, Rect { x: pw, y: 0.0, w: (w - pw).max(0.0), h }));
    out
}

/// One process tile inside "Apps and processes", shared by View A and View B.
fn process_tile(skin: &Skin, tile: &PlacedTile<'_>, total: u64, remote: bool, glass: bool) -> El {
    let inset = 1.0f32;
    let tw = (tile.rect.w - inset * 2.0).max(0.0);
    let th = (tile.rect.h - inset * 2.0).max(0.0);
    let sm = tw < 74.0 || th < 44.0;
    let one = th < 40.0;
    let big = if glass { 28.0f32 } else { 34.0f32 };
    let pct = pct_words(tile.share_bytes, total);
    let fs = pct_size(&pct, (tw * th).sqrt() / 5.2, big, tw);

    let (key, name, help, icon) = match tile.kind {
        TileKind::Task(t) => {
            let name = t.name();
            let help = format!("{name} — {} (~{pct} of RAM)", memory(t.memory));
            let icon = (tw > 95.0 && !sm).then(|| process_icon(t, remote, 14.0));
            (format!("tile-{}", t.pid), name, help, icon)
        }
        TileKind::Rest => {
            let name = "Everything else".to_owned();
            let help = format!("Everything else — {} (~{pct} of RAM)", memory(tile.bytes));
            ("tile-rest".to_owned(), name, help, None)
        }
    };

    let (bg, hover_bg, text_col, pct_col, radius) = if glass {
        let c = hex(0x72c0ff);
        (c.alpha(0.17), c.alpha(0.36), hex(SCREEN_INK), c, 3.0)
    } else {
        let c = hex(0x336eb8);
        (c, c.brightness(1.18), Color::WHITE, Color::WHITE, 4.0)
    };

    let mut box_el = el()
        .key(key)
        .absolute(tile.rect.x + inset, tile.rect.y + inset)
        .size(tw, th)
        .radius(radius)
        .clip_rounded(radius)
        .fill(bg)
        .hover(hover_bg)
        .help(help);

    if matches!(tile.kind, TileKind::Rest) {
        box_el = box_el.opacity(0.8);
    }

    if tw > 34.0 && th > 17.0 {
        let (lx, ty, nsz) = if sm { (5.0, 4.0, 10.0) } else { (8.0, 6.0, 11.5) };
        box_el = box_el.child(
            row()
                .key("name")
                .pin(Some(lx), Some(ty), Some(5.0), None)
                .center_y()
                .gap(5.0)
                .children(icon)
                .child(text(name).key("words").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.font(nsz, 400.0)).color(text_col)),
        );
    }
    if !one && let Some(fs) = fs {
        let mut val = text(pct).key("pct").font(skin.font(fs, 600.0)).color(pct_col);
        if glass {
            val = val.text_shadow(0.0, 0.0, 12.0, pct_col.alpha(0.5));
        }
        box_el = box_el.child(
            row()
                .key("val")
                .pin(Some(0.0), Some(if th < 62.0 { 14.0 } else { 8.0 }), Some(0.0), Some(0.0))
                .center()
                .child(val),
        );
    }
    box_el
}

fn map_a(ui: &Ui, skin: &Skin, s: &Snapshot, b: &Breakdown, total_w: f32) -> El {
    let remote = ui.viewed.is_some();
    let ram_ref = b.held.saturating_add(b.wired).saturating_add(b.cached).saturating_add(b.free).max(1) as f64;
    let (ram_w, swap_info) = split_swap_width(total_w, ram_ref, b);
    let placed = layout_groups(memory_groups(b, true), past_edges(ram_w, MAP_A_H, GAP));

    let mut ram = el().key("ram-map").size(ram_w, MAP_A_H);
    for (g, r) in placed {
        let gw = (r.w - GAP).max(0.0);
        let gh = (r.h - GAP).max(0.0);
        let c = hex(g.glass);
        let pct = pct_words(g.bytes as f64, b.total);
        let help = if g.note.is_empty() {
            format!("{} — {} ({pct})", g.name, memory(g.bytes))
        } else {
            format!("{} — {} ({pct}) · {}", g.name, memory(g.bytes), g.note)
        };

        let mut box_el = el()
            .key(g.name)
            .absolute(r.x, r.y)
            .size(gw, gh)
            .radius(7.0)
            .clip_rounded(7.0)
            .help(help);

        if g.kind == GroupKind::Free {
            let bc = c.alpha(0.38);
            box_el = box_el.shape_with(move |size, _| free_grid_shape(size, bc));
        } else {
            box_el = box_el.fill(c.alpha(0.06)).border(1.0, c.alpha(0.38));
        }

        if gw > 40.0 && gh > 20.0 {
            let label = if gw > 75.0 { g.name.to_ascii_uppercase() } else { g.name.to_owned() };
            let show_size = g.kind == GroupKind::Proc || gw > 145.0;
            let px = if gw > 56.0 { 9.0 } else { 4.0 };
            let mut hdr = row()
                .key("hdr")
                .pin(Some(px), Some(6.0), Some(px), None)
                .center_y()
                .gap(8.0)
                .child(text(label).key("title").truncate().font(mono(10.5, 500.0).tracking(if gw > 75.0 { 0.8 } else { 0.0 })).color(c));
            if show_size && gw > 95.0 {
                hdr = hdr.child(text(memory(g.bytes)).key("size").truncate().font(mono(10.5, 400.0)).color(hex(SCREEN_MUT)));
            }
            box_el = box_el.child(hdr);
        }

        if g.kind == GroupKind::Proc && s.task_memory > 0 && !s.top_memory().is_empty() {
            let inner = Rect { x: 5.0, y: 23.0, w: (gw - 10.0).max(0.0), h: (gh - 28.0).max(0.0) };
            for tile in pack_tasks(s, b.held, inner) {
                box_el = box_el.child(process_tile(skin, &tile, b.total, remote, true));
            }
        } else if gh > 44.0 && let Some(fs) = pct_size(&pct, (gw * gh).sqrt() / 6.0, 28.0, gw) {
            box_el = box_el.child(
                row()
                    .key("solo")
                    .pin(Some(0.0), Some(18.0), Some(0.0), Some(0.0))
                    .center()
                    .child(text(pct).key("pct").font(skin.font(fs, 600.0)).color(c)),
            );
        }
        ram = ram.child(box_el);
    }

    let mut strip = row().key("display-map").w_full().gap(SWAP_GAP).pb(16.0).child(ram);
    if let Some((swap_w, fill_frac)) = swap_info {
        let c = hex(0xb9a3ff);
        let fill_h = (fill_frac * MAP_A_H).round();
        let swap_box = el()
            .key("swap-slot")
            .size(swap_w, MAP_A_H)
            .radius(7.0)
            .clip_rounded(7.0)
            .fill(c.alpha(0.06))
            .border(1.0, c.alpha(0.38))
            .help(format!("Swap — {}", memory(b.swap)))
            .child(
                el().key("fill")
                    .pin(Some(0.0), None, Some(0.0), Some(0.0))
                    .h(fill_h)
                    .fill(c.alpha(0.30))
                    .a11y_hidden(),
            )
            .child(
                row()
                    .key("lbl")
                    .pin(Some(9.0), Some(6.0), Some(6.0), None)
                    .center_y()
                    .gap(6.0)
                    .child(text("SWAP").key("title").font(mono(10.5, 500.0).tracking(0.8)).color(c))
                    .child(text(memory(b.swap)).key("val").truncate().font(mono(10.5, 400.0)).color(c.alpha(0.85))),
            );
        strip = strip.child(swap_box);
    }
    strip
}

fn map_b(ui: &Ui, skin: &Skin, s: &Snapshot, b: &Breakdown, total_w: f32) -> El {
    let remote = ui.viewed.is_some();
    let zoom = ui.memory_alt && s.task_memory > 0 && !s.top_memory().is_empty();
    let (ram_w, swap_info) = if zoom {
        (total_w, None)
    } else {
        split_swap_width(total_w, b.non_free().max(1) as f64, b)
    };
    let placed = if zoom {
        let mut all = memory_groups(b, false);
        all.truncate(1);
        vec![(all.remove(0), past_edges(ram_w, MAP_B_H, GAP))]
    } else {
        layout_groups(memory_groups(b, false), past_edges(ram_w, MAP_B_H, GAP))
    };

    let mut ram = el().key("ram-map").size(ram_w, MAP_B_H);
    for (g, r) in placed {
        let gw = (r.w - GAP).max(0.0);
        let gh = (r.h - GAP).max(0.0);
        let pct = pct_words(g.bytes as f64, b.total);
        let help = if g.note.is_empty() {
            format!("{} — {} ({pct})", g.name, memory(g.bytes))
        } else {
            format!("{} — {} ({pct}) · {}", g.name, memory(g.bytes), g.note)
        };

        let mut box_el = el()
            .key(g.name)
            .absolute(r.x, r.y)
            .size(gw, gh)
            .radius(8.0)
            .clip_rounded(8.0)
            .fill(hex(g.frame))
            .help(help);

        if gw > 64.0 && gh > 26.0 {
            let mut hdr = row()
                .key("hdr")
                .pin(Some(12.0), Some(8.0), Some(10.0), None)
                .items_baseline()
                .gap(8.0);
            if g.kind == GroupKind::Proc {
                let title = format!("{}  {pct}", g.name);
                let sub = if g.note.is_empty() || gw < 360.0 { memory(g.bytes) } else { format!("{}, {}", memory(g.bytes), g.note) };
                hdr = hdr
                    .child(text(title).key("title").truncate().font(skin.font(14.0, 600.0)).color(Color::WHITE))
                    .child(text(sub).key("sub").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.font(11.0, 400.0)).color(Color::WHITE.alpha(0.85)));
            } else {
                let title = if gw > 150.0 { format!("{}  {}", g.name, memory(g.bytes)) } else { g.name.to_owned() };
                hdr = hdr.child(text(title).key("title").truncate().font(skin.font(14.0, 600.0)).color(Color::WHITE));
            }
            box_el = box_el.child(hdr);
        }

        if g.kind == GroupKind::Proc && s.task_memory > 0 && !s.top_memory().is_empty() {
            let inner = Rect { x: 9.0, y: 34.0, w: (gw - 18.0).max(0.0), h: (gh - 43.0).max(0.0) };
            for tile in pack_tasks(s, b.held, inner) {
                box_el = box_el.child(process_tile(skin, &tile, b.total, remote, false));
            }
        } else {
            let iw = (gw - 20.0).max(0.0);
            let ih = (gh - 45.0).max(0.0);
            if iw > 8.0 && ih > 8.0 {
                let mut inner = el()
                    .key("inner")
                    .absolute(10.0, 35.0)
                    .size(iw, ih)
                    .radius(4.0)
                    .fill(hex(g.inner));
                if let Some(fs) = pct_size(&pct, ih / 2.4, 34.0, iw) {
                    inner = inner.child(row().key("val").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().child(text(pct).key("pct").font(skin.font(fs, 600.0)).color(Color::WHITE)));
                }
                box_el = box_el.child(inner);
            }
        }
        ram = ram.child(box_el);
    }

    let mut strip = row().key("color-blocks").w_full().gap(SWAP_GAP).child(ram);
    if let Some((swap_w, fill_frac)) = swap_info {
        let fill_h = (fill_frac * MAP_B_H).round();
        let ink = if fill_h > MAP_B_H - 8.0 { Color::WHITE } else { skin.text };
        let swap_box = el()
            .key("swap-slot")
            .size(swap_w, MAP_B_H)
            .radius(8.0)
            .clip_rounded(8.0)
            .fill(skin.track)
            .border(1.0, skin.hairline)
            .help(format!("Swap — {}", memory(b.swap)))
            .child(
                el().key("fill")
                    .pin(Some(0.0), None, Some(0.0), Some(0.0))
                    .h(fill_h)
                    .fill(hex(0x755bb3))
                    .a11y_hidden(),
            )
            .child(
                row()
                    .key("lbl")
                    .pin(Some(12.0), Some(8.0), Some(8.0), None)
                    .items_baseline()
                    .gap(6.0)
                    .child(text("Swap").key("title").font(skin.font(14.0, 600.0)).color(ink))
                    .child(text(memory(b.swap)).key("val").truncate().font(skin.font(14.0, 400.0)).color(ink.alpha(0.85))),
            );
        strip = strip.child(swap_box);
    }
    strip
}

fn holds_c(skin: &Skin, s: &Snapshot, b: &Breakdown) -> El {
    let swap_c = swap_color(skin);
    let mut bars = row()
        .key("bars")
        .w_full()
        .gap(SWAP_GAP)
        .child(el().key("ram-bar").grow(b.total as f32).flex_basis(0.0).min_w(0.0).child(meter(skin, "parts", pages::memory_parts(skin, s))));
    if b.has_swap {
        let fill = (b.swap as f64 / b.swap_cap.max(1.0)).min(1.0) as f32;
        let swap_bar = el()
            .key("swap-bar")
            .w_full()
            .h(10.0)
            .radius(5.0)
            .clip_rounded(5.0)
            .fill(skin.track)
            .a11y_hidden()
            .child(el().key("fill").h_full().w_frac(fill).fill(swap_c));
        bars = bars.child(
            el().key("swap-bar-wrap")
                .grow(b.swap_cap as f32)
                .flex_basis(0.0)
                .min_w(0.0)
                .child(swap_bar),
        );
    }
    let parts = [("App", s.memory_app), ("Wired", s.memory_wired), ("Compressed", s.memory_compressed)];
    let legend_top = parts.iter().zip(skin.series).map(|(&(name, bytes), color)| {
        el().key(name).grow(1.0).flex_basis(0.0).min_w(0.0).child(keyed(skin, "part", Some(color), name, memory(bytes)))
    });
    let legend_bot = row()
        .key("legend-bot")
        .w_full()
        .gap(32.0)
        .child(el().key("cached").grow(1.0).flex_basis(0.0).min_w(0.0).child(keyed(skin, "part", None, "Cached files", memory(s.memory_cached))))
        .child(el().key("swap").grow(1.0).flex_basis(0.0).min_w(0.0).child(keyed(skin, "part", Some(swap_c), "Swap", memory(s.swap_used))));

    let block = col()
        .key("details")
        .role("group")
        .label("What it holds")
        .w_full()
        .gap(8.0)
        .px(16.0)
        .pt(12.0)
        .pb(14.0)
        .child(text("What it holds").key("title").font(skin.strong()).color(skin.text))
        .child(bars)
        .child(row().key("legend").w_full().gap(32.0).children(legend_top))
        .child(legend_bot);
    card(skin, block)
}

fn processes_c(ui: &Ui, skin: &Skin, s: &Snapshot, card_inner_w: f32) -> El {
    let remote = ui.viewed.is_some();
    let list_on = ui.memory_alt;
    let switch = choices(skin, "proc-mode", "View")
        .child(choice(skin, "map", "Map", !list_on, |ui: &mut Ui, _: &mut Tx| ui.memory_alt = false))
        .child(choice(skin, "list", "List", list_on, |ui: &mut Ui, _: &mut Tx| ui.memory_alt = true));
    let head = row()
        .key("head")
        .w_full()
        .px(16.0)
        .pt(12.0)
        .pb(if list_on { 8.0 } else { 0.0 })
        .center_y()
        .gap(12.0)
        .child(text("Biggest processes").key("title").font(skin.strong()).color(skin.text))
        .child(el().key("space").grow(1.0))
        .child(switch);

    if list_on {
        let content = if s.top_memory().is_empty() && remote {
            note(skin, "none", format!("{} doesn’t send its processes", viewed_label(ui))).px(16.0).pb(14.0)
        } else {
            pages::process_table(ui, skin, s, 12, "")
        };
        let block = col().key("biggest-processes").role("group").label("Biggest processes").w_full().clip_rounded(skin.corner()).child(head).child(content);
        return card(skin, block);
    }

    let tasks = stable_tasks(s.top_memory());
    let body = if tasks.is_empty() {
        let msg = if remote { format!("{} doesn’t send its processes", viewed_label(ui)) } else { "No process readings yet.".into() };
        vec![note(skin, "empty", msg).px(16.0).pb(14.0)]
    } else {
        let tile_base = hex(if skin.dark { 0x2b2b2f } else { 0xf1f2f5 });
        let heat = skin.series[0];
        let items: Vec<(&Task, f64)> = tasks.into_iter().map(|t| (t, t.memory as f64)).collect();
        let placed = squarify(items, past_edges(card_inner_w, MAP_C_H, TILE_GAP));

        let mut map = el().key("process-tiles").w_full().h(MAP_C_H);
        for (task, r) in placed {
            let tw = (r.w - TILE_GAP).max(0.0);
            let th = (r.h - TILE_GAP).max(0.0);
            let cpu = known(task.cpu).unwrap_or(0.0).max(0.0);
            let alpha = 0.03 + 0.47 * (cpu / 100.0).sqrt().min(1.0);
            let fill = srgb_over(heat, alpha, tile_base);
            let name = task.name();
            let size_str = memory(task.memory);
            let help = format!("{name} — {size_str} · {} CPU", by_cpu(task));
            let icon_sz = ((r.w * r.h).sqrt() / 6.0).clamp(15.0, 34.0);

            let mut tile = el()
                .key(format!("tile-{}", task.pid))
                .absolute(r.x, r.y)
                .size(tw, th)
                .radius(7.0)
                .clip_rounded(7.0)
                .fill(fill)
                .border(1.0, skin.hairline)
                .hover_border(skin.dim)
                .help(help);

            if r.h < 66.0 && r.w > 74.0 {
                tile = tile.child(
                    row()
                        .key("compact")
                        .pin(Some(9.0), Some(0.0), Some(6.0), Some(0.0))
                        .center_y()
                        .gap(5.0)
                        .child(process_icon(task, remote, 15.0))
                        .child(text(name).key("name").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.font(11.5, 600.0)).color(skin.text)),
                );
            } else if r.h > 22.0 && tw > 22.0 {
                let s_fit = icon_sz.min((tw - 8.0).max(14.0)).min((th - 8.0).max(14.0));
                let narrow = tw < 72.0;
                let left = if tw < 42.0 { ((tw - s_fit) * 0.5).max(4.0) } else if narrow { 6.0 } else { 10.0 };
                let top = if th < 36.0 { ((th - s_fit) * 0.5).max(3.0) } else { 9.0 };
                let right = if narrow { 4.0 } else { 6.0 };
                let mut stack = col().key("content").pin(Some(left), Some(top), Some(right), None);
                stack = stack.child(process_icon(task, remote, s_fit));
                if r.h > s_fit + 36.0 && r.w > 48.0 {
                    stack = stack.child(
                        text(name)
                            .key("name")
                            .w_full()
                            .truncate()
                            .mt(5.0)
                            .font(skin.font(if r.w > 150.0 { 14.0 } else { 11.5 }, 600.0))
                            .color(skin.text),
                    );
                }
                if r.h > s_fit + 52.0 && r.w > 66.0 {
                    stack = stack.child(text(size_str).key("mem").w_full().truncate().mt(1.0).font(skin.font(12.0, 400.0)).color(skin.text));
                }
                tile = tile.child(stack);
            }
            map = map.child(tile);
        }

        let ramp_low = srgb_over(heat, 0.03, tile_base);
        let ramp_mid = srgb_over(heat, 0.265, tile_base);
        let ramp_high = srgb_over(heat, 0.50, tile_base);
        let ramp = el()
            .key("ramp")
            .size(90.0, 8.0)
            .radius(4.0)
            .clip_rounded(4.0)
            .a11y_hidden()
            .shape_with(move |[w, h], _| {
                Shape::new().fill_gradient(
                    vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]],
                    ShapeGradient::linear([0.0, 0.0], [w, 0.0], [(0.0, ramp_low), (0.5, ramp_mid), (1.0, ramp_high)]),
                )
            });
        let foot = row()
            .key("foot")
            .w_full()
            .center_y()
            .gap(8.0)
            .child(text("Size is memory. Tint is CPU:").key("lbl").font(skin.font(11.5, 400.0)).color(skin.dim))
            .child(text("idle").key("idle").font(skin.font(11.5, 400.0)).color(skin.dim))
            .child(ramp)
            .child(text("busy").key("busy").font(skin.font(11.5, 400.0)).color(skin.dim));

        vec![col().key("map-wrap").w_full().px(16.0).pb(14.0).gap(9.0).child(map).child(foot)]
    };

    let block = col().key("biggest-processes").role("group").label("Biggest processes").w_full().gap(8.0).child(head).children(body);
    card(skin, block)
}

/// The Instrument theme's Memory drill-down page.
pub fn page(ui: &Ui, skin: &Skin, frame: &Frame, s: &Snapshot) -> El {
    let remote = ui.viewed.is_some();
    let b = Breakdown::of(s);
    let page_w = (ui.size.get().0 - 32.0).max(200.0);
    let glass_inner_w = (page_w - 42.0).max(200.0);
    let card_inner_w = (page_w - 32.0).max(200.0);

    let has_pressure = frame.has_pressure_percent();
    let show_pressure = has_pressure && ui.config.memory_graph == MemoryGraph::Pressure;

    let history = if remote {
        server_history_note(ui, skin, false)
    } else if show_pressure {
        let title = format!("Memory pressure, last {}", hours(ui.config.history_hours));
        pages::day_for(
            ui,
            skin,
            Page::Memory,
            frame,
            pages::DaySpec {
                plotted: &[Series::Pressure],
                label: title.clone(),
                title,
                point_color: Some(|skin, m| pressure_color(m.pressure_level.unwrap_or(0), skin.dark)),
            },
        )
    } else {
        let title = format!("Memory used, last {}", hours(ui.config.history_hours));
        pages::day_for(
            ui,
            skin,
            Page::Memory,
            frame,
            pages::DaySpec { plotted: &[Series::Memory], label: title.clone(), title, point_color: None },
        )
    };
    let proc_table = || (!s.top_memory().is_empty() || !remote).then(|| pages::processes(ui, skin, s, 12));
    let normal_glass = || {
        let switch = has_pressure.then(|| {
            glass_switch(
                skin,
                "Graph",
                &[
                    SwitchOption {
                        key: "pressure",
                        words: "Pressure",
                        on: show_pressure,
                        press: |ui, _| ui.set_memory_graph(MemoryGraph::Pressure),
                    },
                    SwitchOption {
                        key: "memory",
                        words: "Memory",
                        on: !show_pressure,
                        press: |ui, _| ui.set_memory_graph(MemoryGraph::Memory),
                    },
                ],
            )
        });
        memory_glass(ui, skin, s, switch, memory_scope(ui, show_pressure, 118.0))
    };

    let mut body = Vec::new();
    match ui.config.memory_view {
        MemoryView::DisplayMap => {
            let graph_on = ui.memory_alt;
            let mut controls = row().key("a-controls").center_y().gap(if has_pressure { 12.0 } else { 16.0 });
            if !graph_on {
                controls = controls.child(sparkline(ui, show_pressure, if has_pressure { 96.0 } else { 120.0 }));
            }
            let switch = if has_pressure {
                glass_switch(
                    skin,
                    "Display mode",
                    &[
                        SwitchOption { key: "map", words: "Map", on: !graph_on, press: |ui, _| ui.memory_alt = false },
                        SwitchOption {
                            key: "pressure",
                            words: "Pressure",
                            on: graph_on && show_pressure,
                            press: |ui, _| {
                                ui.memory_alt = true;
                                ui.set_memory_graph(MemoryGraph::Pressure);
                            },
                        },
                        SwitchOption {
                            key: "memory",
                            words: "Memory",
                            on: graph_on && !show_pressure,
                            press: |ui, _| {
                                ui.memory_alt = true;
                                ui.set_memory_graph(MemoryGraph::Memory);
                            },
                        },
                    ],
                )
            } else {
                glass_switch(
                    skin,
                    "Display mode",
                    &[
                        SwitchOption { key: "map", words: "Map", on: !graph_on, press: |ui, _| ui.memory_alt = false },
                        SwitchOption { key: "graph", words: "Graph", on: graph_on, press: |ui, _| ui.memory_alt = true },
                    ],
                )
            };
            controls = controls.child(switch);
            let glass_body = if graph_on { memory_scope(ui, show_pressure, 266.0) } else { map_a(ui, skin, s, &b, glass_inner_w) };
            body.push(memory_glass(ui, skin, s, Some(controls), glass_body));
            body.push(history);
            body.extend(proc_table());
        }
        MemoryView::ColorBlocks => {
            body.push(normal_glass());
            let can_zoom = s.task_memory > 0 && !s.top_memory().is_empty();
            let zoom = ui.memory_alt && can_zoom;
            let toggle_btn = can_zoom.then(|| {
                let words = if zoom { "‹ All memory" } else { "Open processes" };
                row()
                    .key("zoom-toggle")
                    .role("button")
                    .label(words)
                    .focusable(true)
                    .px(6.0)
                    .h(22.0)
                    .center()
                    .radius(6.0)
                    .hover(skin.hover)
                    .on_press(move |ui: &mut Ui, _: &mut Tx| ui.memory_alt = !zoom)
                    .child(text(words).key("words").font(skin.font(12.5, 500.0)).color(link_ink(skin)).a11y_hidden())
            });
            let head = row()
                .key("head")
                .w_full()
                .center_y()
                .gap(12.0)
                .child(text("What it holds").key("title").font(skin.strong()).color(skin.text))
                .child(el().key("space").grow(1.0))
                .children(toggle_btn);
            let mut foot = row()
                .key("foot")
                .w_full()
                .center_y()
                .gap(8.0)
                .child(text(format!("Free {}", memory(b.free))).key("free").font(skin.font(11.5, 400.0)).color(skin.dim));
            if zoom && b.has_swap {
                foot = foot
                    .child(text("·").key("dot").font(skin.font(11.5, 400.0)).color(skin.dim))
                    .child(text(format!("Swap {}", memory(b.swap))).key("swap").font(skin.font(11.5, 400.0)).color(skin.dim));
            }
            foot = foot
                .child(el().key("space").grow(1.0))
                .child(
                    text(format!("Percent of all {}. Process shares are estimates.", memory(b.total)))
                        .key("est")
                        .truncate()
                        .font(skin.font(11.5, 400.0))
                        .color(skin.dim),
                );
            let holds_card = card(
                skin,
                col()
                    .key("details")
                    .role("group")
                    .label("What it holds")
                    .w_full()
                    .gap(8.0)
                    .px(16.0)
                    .pt(12.0)
                    .pb(14.0)
                    .child(head)
                    .child(map_b(ui, skin, s, &b, card_inner_w))
                    .child(foot),
            );
            body.push(holds_card);
            body.push(history);
            body.extend(proc_table());
        }
        MemoryView::ProcessTiles => {
            body.push(normal_glass());
            body.push(holds_c(skin, s, &b));
            body.push(processes_c(ui, skin, s, card_inner_w));
            body.push(history);
        }
    }

    col().key(Page::Memory.name()).w_full().gap(skin.gap()).children(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squarify_places_proportional_non_overlapping_rects_inside_bounds() {
        let bounds = Rect { x: 10.0, y: 20.0, w: 400.0, h: 200.0 };
        let weights = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0];
        let total: f64 = weights.iter().sum();
        let placed = squarify(weights.iter().enumerate().map(|(i, &w)| (i, w)).collect(), bounds);
        assert_eq!(placed.len(), weights.len());

        let total_area = f64::from(bounds.w) * f64::from(bounds.h);
        let mut area_sum = 0.0;
        for &(i, r) in &placed {
            assert!(r.w > 0.0 && r.h > 0.0);
            assert!(r.x >= bounds.x - 1e-3 && r.y >= bounds.y - 1e-3);
            assert!(r.x + r.w <= bounds.x + bounds.w + 1e-3);
            assert!(r.y + r.h <= bounds.y + bounds.h + 1e-3);
            let area = f64::from(r.w) * f64::from(r.h);
            let expected = weights[i] / total * total_area;
            assert!((area - expected).abs() < 1e-1, "item {i}: got {area}, expected {expected}");
            area_sum += area;
        }
        assert!((area_sum - total_area).abs() < 1.0);

        for a in 0..placed.len() {
            for b in a + 1..placed.len() {
                let (ra, rb) = (placed[a].1, placed[b].1);
                let overlap_x = (ra.x + ra.w).min(rb.x + rb.w) - ra.x.max(rb.x);
                let overlap_y = (ra.y + ra.h).min(rb.y + rb.h) - ra.y.max(rb.y);
                assert!(overlap_x <= 1e-3 || overlap_y <= 1e-3, "overlap between {a} ({ra:?}) and {b} ({rb:?})");
            }
        }
    }

    #[test]
    fn squarify_handles_empty_zero_and_degenerate_inputs() {
        let bounds = Rect { x: 0.0, y: 0.0, w: 300.0, h: 150.0 };
        assert!(squarify::<usize>(vec![], bounds).is_empty());
        assert!(squarify(vec![(0, 0.0), (1, -5.0), (2, f64::NAN)], bounds).is_empty());
        assert!(squarify(vec![(0, 10.0)], Rect { x: 0.0, y: 0.0, w: 0.0, h: 100.0 }).is_empty());

        // Zero entries are skipped while positive entries fill the full box.
        let placed = squarify(vec![(0, 0.0), (1, 3.0), (2, 0.0), (3, 1.0)], bounds);
        assert_eq!(placed.len(), 2);
        let sum: f32 = placed.iter().map(|(_, r)| r.w * r.h).sum();
        assert!((sum - 300.0 * 150.0).abs() < 1.0);
    }

    #[test]
    fn stable_tasks_holds_order_within_a_coarse_bucket_and_ties_by_pid() {
        let task = |pid, mem_mb: u64| Task {
            pid,
            cpu: 0.0,
            memory: mem_mb << 20,
            disk_read: f32::NAN,
            disk_write: f32::NAN,
            net_down: f32::NAN,
            net_up: f32::NAN,
            name: format!("p{pid}"),
        };
        // 1050 MB and 1150 MB fall in the same half-octave bucket, so pid 10 precedes pid 20.
        let list = [task(20, 1150), task(10, 1050), task(30, 3000)];
        let pids: Vec<i32> = stable_tasks(&list).into_iter().map(|t| t.pid).collect();
        assert_eq!(pids, [30, 10, 20]);
    }
}
