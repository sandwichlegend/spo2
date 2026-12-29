//! The Instrument theme: switcher, window header, incident line, popover and overview.

pub(super) mod display;
pub(super) mod glyphs;

pub use display::{metric_display, offline_display};

use rune::{Color, Cx, El, Icon, LineCap, Shape, Tx, col, el, row, text};

use super::pages::by_cpu;
use super::parts::{Mark, mark};
use super::readout::{self, APP_PAGES, DISK, Leads, Line, Moment, NET, Reach, Seat, Sign, chooses, lets_down, moment, seats, server_history, that_fit, viewed_label};
use super::skin::{Skin, hex};
use super::{Page, Ui, icons};
use crate::engine::{Snapshot, Task};
use crate::frame::{Frame, HISTORY, Series, duration, memory, per_second, scale};
use crate::times::clock_time;
use display::{Trace, cursor, overview_display};
use glyphs::glyph;

const LIVE_RED: u32 = 0xfa4a4b;
/// How far in from the corner the window's own buttons begin.
pub(super) const LIGHTS: f32 = 18.0;

fn live_dot(skin: &Skin) -> Color { hex(if skin.dark { 0x41db91 } else { 0x20af73 }) }
fn ctrl_bg(skin: &Skin) -> Color { if skin.dark { hex(0x39393d) } else { Color::WHITE } }
fn ctrl_stroke(skin: &Skin) -> Color { if skin.dark { Color::WHITE.alpha(0.11) } else { Color::BLACK.alpha(0.11) } }
fn ctrl_shadow(skin: &Skin) -> Color { Color::BLACK.alpha(if skin.dark { 0.16 } else { 0.08 }) }

/// For a server that doesn't answer.
fn faint(skin: &Skin) -> Color { hex(if skin.dark { 0xa1a1ab } else { 0x777881 }) }

/// The blue of links, a little lighter in dark mode than the accent colour.
pub(super) fn link_ink(skin: &Skin) -> Color { hex(if skin.dark { 0x50a5ff } else { 0x0072ed }) }

/// An app's own icon, or a terminal badge for plain programs and everything on a server.
pub fn process_icon(task: &Task, remote: bool, size: f32) -> El {
    if !remote && let Some(icon) = icons::app(task, size) {
        return icon;
    }
    el().key("icon")
        .size(size, size)
        .radius(size * 0.235)
        .fill(hex(0x202124))
        .border(0.5, Color::BLACK.alpha(0.13))
        .a11y_hidden()
        .shape_with(|[w, _], _| {
            let s = w / 20.0;
            Shape::new()
                .line([3.0 * s, 3.0 * s], [17.0 * s, 3.0 * s], s, LineCap::Butt, hex(0x999999))
                .stroke(vec![[4.0 * s, 6.0 * s], [8.0 * s, 10.0 * s], [4.0 * s, 14.0 * s]], 1.45 * s, hex(0xeeeeee))
                .line([9.0 * s, 14.0 * s], [15.0 * s, 14.0 * s], 1.45 * s, LineCap::Butt, hex(0xeeeeee))
        })
}

pub fn server_history_note(ui: &Ui, skin: &Skin, compact: bool) -> El {
    row()
        .key("server-note")
        .w_full()
        .h(if compact { 36.0 } else { 45.0 })
        .px(if compact { 2.0 } else { 9.0 })
        .center_y()
        .gap(if compact { 5.0 } else { 9.0 })
        .child(glyph(&glyphs::CLOCK, if compact { 14.0 } else { 16.0 }, skin.dim))
        .child(text(server_history(ui)).key("words").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.font(if compact { 11.0 } else { 12.0 }, 400.0)).color(skin.dim))
        .children(ui.held.is_some().then(|| back_to_live_button(skin, compact)))
}

fn back_to_live_button(skin: &Skin, compact: bool) -> El {
    row()
        .key("back-to-live")
        .role("button")
        .label("Back to Live")
        .focusable(true)
        .center_y()
        .gap(3.0)
        .px(4.0)
        .h(22.0)
        .radius(6.0)
        .hover(skin.hover)
        .on_press(|ui: &mut Ui, _: &mut Tx| ui.hold(None))
        .child(text(if compact { "Live" } else { "Back to Live" }).key("words").font(skin.font(if compact { 11.0 } else { 12.0 }, 500.0)).color(link_ink(skin)).a11y_hidden())
        .child(glyph(&glyphs::RIGHT, 12.0, link_ink(skin)))
}

/// Segmented computer switcher, or plain "This Mac" when no servers are added.
pub fn switcher(ui: &Ui, skin: &Skin, compact: bool, avail_w: f32) -> El {
    let mac_icon = (!compact).then(|| glyph(&glyphs::MAC, 14.0, if ui.viewed.is_none() { skin.text } else { skin.dim }));
    if ui.config.servers.is_empty() {
        return row()
            .key("computer")
            .center_y()
            .gap(6.0)
            .px(if compact { 2.0 } else { 4.0 })
            .children(mac_icon)
            .child(text("This Mac").key("name").font(skin.font(if compact { 12.5 } else { 14.0 }, 600.0)).color(skin.text));
    }

    let (seg_h, font_sz, pad_x, max_label, dot_sz) = if compact {
        (22.0, 11.5, 8.0, 62.0, 6.0)
    } else {
        (24.0, 12.0, 11.0, 96.0, 7.0)
    };
    let most = match (compact, ui.config.servers.len()) {
        (true, total) if total > 3 => 2,
        (true, total) => total,
        (false, _) => that_fit(ui, avail_w, [92.0, pad_x * 2.0 + dot_sz + 6.0, 6.8, max_label]),
    };
    let (shown, overflow) = seats(ui, most);

    let raised_bg = if skin.dark { hex(0x636368) } else { Color::WHITE };
    let seg_track = hex(0x767680).alpha(if skin.dark { 0.24 } else { 0.12 });
    let style_seg = |made: El, on: bool| {
        if on { made.fill(raised_bg).border(0.5, ctrl_stroke(skin)).shadow(1.0, 2.0, ctrl_shadow(skin)) } else { made.hover(skin.hover) }
    };

    let mac_on = ui.viewed.is_none();
    let mac_btn = style_seg(
        row()
            .key("seg-mac")
            .h(seg_h)
            .px(pad_x)
            .center_y()
            .gap(if compact { 4.0 } else { 6.0 })
            .radius(7.0)
            .children(mac_icon)
            .child(text("This Mac").key("words").font(skin.font(font_sz, if mac_on { 600.0 } else { 500.0 })).color(if mac_on { skin.text } else { skin.dim }).a11y_hidden()),
        mac_on,
    );

    let mut group = row().key("switcher").role("radiogroup").label("Computer").padding(2.0).gap(1.0).radius(9.0).fill(seg_track).child(chooses(mac_btn, None, mac_on, "This Mac".into()));
    for Seat { name, label, help, color, reach, on } in shown {
        let dot = el().key("dot").size(dot_sz, dot_sz).radius(dot_sz / 2.0).a11y_hidden();
        let dot = if reach == Reach::Offline { dot.border(1.5, faint(skin)) } else { dot.fill(color.unwrap_or(skin.dim)).opacity(if reach == Reach::Connecting { 0.45 } else { 1.0 }) };
        let ink = if on { skin.text } else if reach == Reach::Offline { faint(skin) } else { skin.dim };
        let seg = row()
            .key(format!("seg-{name}"))
            .help(help.clone())
            .h(seg_h)
            .px(pad_x)
            .center_y()
            .gap(if compact { 5.0 } else { 6.0 })
            .radius(7.0)
            .child(dot)
            .child(text(label).key("words").max_w(max_label).truncate().font(skin.font(font_sz, if on { 600.0 } else { 500.0 })).color(ink).a11y_hidden());
        group = group.child(chooses(style_seg(seg, on), Some(name), on, help));
    }

    if !overflow.is_empty() {
        let more = row()
            .key("seg-more")
            .h(seg_h)
            .px(if compact { 7.0 } else { 9.0 })
            .center_y()
            .gap(3.0)
            .radius(7.0)
            .hover(skin.hover)
            .child(text("More").key("words").font(skin.font(font_sz, 500.0)).color(skin.dim).a11y_hidden())
            .child(glyph(&glyphs::DOWN, 10.0, skin.dim));
        group = group.child(lets_down(more, overflow));
    }
    group
}

/// Live / Reviewing / Connecting / Offline status indicator in the header.
pub fn status(ui: &Ui, skin: &Skin, compact: bool) -> El {
    let sz = if compact { 11.0 } else { 12.0 };
    let plain = |label: &'static str, words: &'static str| {
        row().key("status").role("status").label(label).center_y().child(text(words).key("words").font(skin.font(sz, 500.0)).color(skin.dim))
    };
    let past = match moment(ui) {
        Moment::Offline => return plain("Offline", "Offline"),
        Moment::Connecting => return plain("Connecting", "Connecting…"),
        Moment::Past(at) => Some(at),
        Moment::Live => None,
    };
    if let Some(at) = past {
        let words = clock_time(at, !compact);
        let mut made = row()
            .key("status")
            .role("status")
            .label(format!("Showing {words}"))
            .center_y()
            .gap(5.0)
            // The popover has no room for the sign.
            .children((!compact).then(|| glyph(&glyphs::CLOCK, 16.0, skin.dim)))
            .child(text(words).key("words").font(skin.font(sz, 500.0)).color(skin.dim));
        if ui.held.is_some() {
            made = made.role("button").focusable(true).px(4.0).h(22.0).radius(6.0).hover(skin.hover).on_press(|ui: &mut Ui, _: &mut Tx| ui.hold(None));
        }
        return made;
    }
    row()
        .key("status")
        .role("status")
        .label("Live")
        .center_y()
        .gap(6.0)
        .child(el().key("dot").size(7.0, 7.0).radius(3.5).fill(live_dot(skin)).a11y_hidden())
        .child(text("Live").key("words").font(skin.font(sz, 500.0)).color(skin.dim))
}

fn measure_pill(ui: &Ui, skin: &Skin, compact: bool) -> El {
    let run = ui.frame.as_ref().and_then(|f| f.record.run.as_ref());
    let on = run.is_some();
    let words = run.map_or_else(|| "Measure".into(), |r| format!("Stop · {}", duration(r.secs)));
    let dot_sz = if compact { 8.0 } else { 9.0 };
    let pill = row()
        .key("measure")
        .role("button")
        .label(if on { "Stop measuring" } else { "Measure" })
        .h(if compact { 25.0 } else { 28.0 })
        .px(if compact { 10.0 } else { 12.0 })
        .center_y()
        .gap(6.0)
        .radius(if compact { 8.0 } else { 14.0 })
        .fill(ctrl_bg(skin))
        .border(0.6, ctrl_stroke(skin))
        .shadow(1.0, 3.0, ctrl_shadow(skin))
        .child(el().key("red").size(dot_sz, dot_sz).radius(dot_sz / 2.0).fill(hex(LIVE_RED)).a11y_hidden())
        .child(text(words).key("words").font(skin.font(12.0, 500.0)).color(skin.text).a11y_hidden());
    if ui.viewed.is_some() {
        pill.opacity(0.4).disabled(true).help("Measure runs on this Mac only")
    } else {
        pill.focusable(true).hover(skin.hover).on_press(move |ui: &mut Ui, _: &mut Tx| ui.measure(!on))
    }
}

fn icon_button(skin: &Skin, key: &'static str, icon: &'static Icon, label: &'static str, compact: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let size = if compact { 25.0 } else { 29.0 };
    row()
        .key(key)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .size(size, size)
        .center()
        .radius(if compact { 8.0 } else { 14.5 })
        .fill(ctrl_bg(skin))
        .border(0.6, ctrl_stroke(skin))
        .shadow(1.0, 3.0, ctrl_shadow(skin))
        .hover(skin.hover)
        .on_press(act)
        .child(glyph(icon, 16.0, skin.text))
}

/// What stands between the display and the lists.
fn incident_line(ui: &Ui, skin: &Skin, frame: &Frame, compact: bool) -> El {
    if ui.viewed.is_some() {
        return server_history_note(ui, skin, compact);
    }
    let Line { sign, what, detail, leads } = readout::line(ui, frame);
    let (h, sz) = if compact { (36.0, 11.0) } else { (45.0, 12.0) };
    let side = if compact { 14.0 } else { 16.0 };
    let label = format!("{} {detail}. Review", what.as_deref().unwrap_or_default());
    let made = row()
        .key("incident")
        .w_full()
        .h(h)
        .px(if compact { 2.0 } else { 9.0 })
        .center_y()
        .gap(if compact { 5.0 } else { 9.0 })
        .child(match sign {
            Sign::Clock => glyph(&glyphs::CLOCK, side, skin.dim),
            Sign::Alert => mark(Mark::Alert, skin.bad),
            Sign::Check => glyph(&glyphs::CHECK, side, skin.good),
        })
        .children(what.map(|words| text(words).key("what").font(skin.font(sz, 550.0)).color(skin.text).a11y_hidden()))
        .child(text(detail).key("detail").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.font(sz, 400.0)).color(skin.dim));
    match leads {
        None => made,
        Some(Leads::Live) => made.child(back_to_live_button(skin, compact)),
        Some(leads) => {
            let link = row()
                .key("link")
                .center_y()
                .gap(3.0)
                .children((!compact).then(|| text("Review").key("words").font(skin.font(sz, 500.0)).color(link_ink(skin)).a11y_hidden()))
                .child(glyph(&glyphs::RIGHT, 12.0, link_ink(skin)));
            made.role("button").label(label).focusable(true).radius(7.0).hover(skin.hover).on_press(move |ui: &mut Ui, _: &mut Tx| leads.go(ui, compact)).child(link)
        }
    }
}

pub fn tracer(ui: &Ui, skin: &Skin, key: &'static str, series: &'static [Series], height: f32) -> El {
    let lines: Vec<Vec<f32>> = ui.source().into_iter().flat_map(|f| series.iter().map(|&s| f.line(s, HISTORY))).collect();
    let bounds = scale(series, lines.iter().flatten().copied());
    let (back, colors) = (ui.back_pos(), [skin.series[0], skin.series[1]]);
    let traces: Vec<Trace> = lines
        .into_iter()
        .zip(colors)
        .enumerate()
        .map(|(i, (line, color))| Trace { line, bounds, color, colors: None, width: 1.35, fill: if i == 0 { 0.08 } else { 0.0 } })
        .collect();
    el().key(key).w_full().h(height).a11y_hidden().shape_with(move |size, _| cursor(traces.iter().rev().fold(Shape::new(), |shape, trace| trace.draw(shape, size)), back, size))
}

pub fn busiest_rows(ui: &Ui, skin: &Skin, s: &Snapshot, compact: bool, max: usize) -> El {
    let by_mem = readout::lead(ui, s).page() == Page::Memory;
    let remote = ui.viewed.is_some();
    let tasks = if by_mem { s.top_memory() } else { s.top_cpu() };
    let (row_h, icon_sz) = if compact { (skin.sized(24.0), 16.0) } else { (32.0, 18.0) };
    let hair = if skin.dark { Color::WHITE.alpha(0.067) } else { hex(0x12122a).alpha(0.063) };

    let mut list = col().key("tasks").role("table").label("Busiest processes").w_full();
    for (i, task) in tasks.iter().take(max).enumerate() {
        let amt = if by_mem { memory(task.memory) } else { by_cpu(task) };
        let mut r = row()
            .key(format!("task{i}"))
            .role("row")
            .label(format!("{}, {amt}", task.name()))
            .w_full()
            .h(row_h)
            .center_y()
            .gap(8.0)
            // They would all be the same on a phone, as every process there is on a server.
            .children((!ui.touch()).then(|| process_icon(task, remote, icon_sz)))
            .child(text(task.name()).key("name").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.text))
            .child(text(amt).key("amt").font(skin.font(skin.sized(13.0), if i == 0 { 550.0 } else { 400.0 })).color(skin.text));
        if !compact && i + 1 < tasks.len().min(max) {
            r = r.border_sides([0.0, 0.0, 1.0, 0.0], hair);
        }
        list = list.child(r);
    }
    if remote && tasks.is_empty() {
        let words = format!("{} doesn’t send its processes", viewed_label(ui));
        let note = row().key("none").w_full().h(row_h * max as f32).center();
        list = list.child(note.child(text(words).key("words").font(skin.font(if compact { 11.0 } else { 12.0 }, 400.0)).color(skin.dim)));
    }

    let col_title = if by_mem { "Memory" } else { "CPU" };
    if compact {
        let head = row().key("head").w_full().h(27.0).center_y().justify_between().child(text("Busiest processes").key("title").font(skin.font(11.0, 600.0)).color(skin.dim)).child(text(col_title).key("col").font(skin.font(11.0, 500.0)).color(skin.dim));
        col().key("processes").w_full().px(3.0).pb(7.0).child(head).child(list)
    } else {
        let head = row().key("head").w_full().h(38.0).center_y().justify_between().border_sides([0.0, 0.0, 1.0, 0.0], skin.hairline).child(text("Busiest processes").key("title").font(skin.font(13.0, 600.0)).color(skin.text)).child(text(col_title).key("col").font(skin.font(12.0, 400.0)).color(skin.dim));
        col().key("processes").w_full().min_h(213.0).px(16.0).py(1.0).radius(13.0).fill(skin.card).border(1.0, skin.hairline).child(head).child(list)
    }
}

/// The Instrument popover (332 wide, radius 18).
pub fn popover(ui: &Ui, skin: &Skin) -> El {
    let head = row().key("pop-header").w_full().h(43.0).px(2.0).center_y().gap(4.0).child(switcher(ui, skin, true, 240.0).ml(-3.0)).child(el().key("space").grow(1.0)).child(status(ui, skin, true));
    let open_btn = row()
        .key("open")
        .role("button")
        .label("Open SpO2")
        .focusable(true)
        .h(25.0)
        .px(10.0)
        .center()
        .radius(8.0)
        .fill(ctrl_bg(skin))
        .border(0.6, ctrl_stroke(skin))
        .shadow(1.0, 3.0, ctrl_shadow(skin))
        .hover(skin.hover)
        .on_press(|ui: &mut Ui, _: &mut Tx| ui.open_in_window(Page::Overview))
        .child(text("Open SpO2").key("words").font(skin.font(12.0, 500.0)).color(skin.text).a11y_hidden());
    let foot = row()
        .key("pop-foot")
        .w_full()
        .h(46.0)
        .center_y()
        .gap(8.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], skin.hairline)
        .child(measure_pill(ui, skin, true))
        .child(el().key("space").grow(1.0))
        .child(icon_button(skin, "settings", &glyphs::GEAR, "Settings", true, |ui: &mut Ui, _: &mut Tx| ui.open_in_window(Page::MenuBar)))
        .child(open_btn);

    let body = col().key("panel").role("dialog").label("SpO2").w_full().px(12.0).child(head);
    if ui.viewed.is_some() && ui.source().is_none() {
        return body.child(offline_display(ui, skin, true, 465.0).mb(10.0)).child(foot);
    }
    let (Some(frame), Some(s)) = (ui.source(), ui.shown()) else {
        return body.child(super::pages::waiting(skin).py(16.0)).child(foot);
    };

    let io_half = |key: &'static str, icon: &'static Icon, page: Page, series: &'static [Series], tags: [&'static str; 2], vals: [f32; 2]| {
        let [a, b] = [per_second(vals[0]), per_second(vals[1])];
        let speed = |k: &'static str, tag: &'static str, v: String, ink: Color| {
            row().key(k).center_y().gap(3.0).child(text(tag).key("tag").font(skin.font(10.5, 550.0)).color(ink).a11y_hidden()).child(text(v).key("val").font(skin.font(10.5, 550.0)).color(skin.text).a11y_hidden())
        };
        col()
            .key(key)
            .role("button")
            .label(format!("{key}: {} {a}, {} {b}", tags[0], tags[1]))
            .focusable(true)
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .gap(4.0)
            .radius(6.0)
            .hover(skin.hover)
            .on_press(move |ui: &mut Ui, _: &mut Tx| ui.open_in_window(page))
            .child(row().key("title").h(17.0).mb(4.0).center_y().gap(6.0).child(glyph(icon, 16.0, skin.dim)).child(text(key).key("words").font(skin.font(12.0, 600.0)).color(skin.text).a11y_hidden()))
            .child(tracer(ui, skin, "tracer", series, 25.0))
            .child(row().key("speeds").w_full().h(14.0).center_y().justify_between().child(speed("a", tags[0], a, skin.series[0])).child(speed("b", tags[1], b, skin.series[1])))
    };
    let io = row()
        .key("io")
        .w_full()
        .gap(16.0)
        .px(2.0)
        .py(9.0)
        .border_sides([1.0, 0.0, 1.0, 0.0], skin.hairline)
        .child(io_half("Network", &glyphs::NETWORK, Page::Network, NET, ["↓", "↑"], [s.net_down, s.net_up]))
        .child(io_half("Disk", &glyphs::DISK, Page::Disk, DISK, ["R", "W"], [s.disk_read, s.disk_write]));

    body.child(overview_display(ui, skin, s, true)).child(incident_line(ui, skin, frame, true)).child(io).child(busiest_rows(ui, skin, s, true, 5)).child(foot)
}

/// The Instrument desktop window header (54 pt tall, no sidebar).
pub fn header(ui: &Ui, skin: &Skin, cx: &Cx<Ui>) -> El {
    let app_page = APP_PAGES.contains(&ui.page);
    let back = (ui.page != Page::Overview).then(|| icon_button(skin, "back", &glyphs::BACK, "Overview", false, |ui: &mut Ui, _: &mut Tx| ui.go(Page::Overview)));
    let avail = (cx.window_size().0 - 410.0 - if back.is_some() { 42.0 } else { 0.0 }).max(160.0);
    let left_control = if app_page { app_pages_switcher(ui, skin) } else { switcher(ui, skin, false, avail) };

    row()
        .key("header")
        .w_full()
        .h(54.0)
        .pl(LIGHTS + 72.0)
        .pr(18.0)
        .center_y()
        .gap(14.0)
        .window_drag()
        .children(cfg!(feature = "snapshots").then(drawn_lights))
        .children(back)
        .child(left_control)
        .child(el().key("drag").grow(1.0).h_full().window_drag())
        .children((!app_page).then(|| status(ui, skin, false).mr(4.0)))
        .child(measure_pill(ui, skin, false))
        .child(icon_button(skin, "settings", &glyphs::GEAR, "Settings", false, |ui: &mut Ui, _: &mut Tx| ui.go(Page::MenuBar)))
}

/// Stands in for the window's own buttons in pictures, which have no real window.
fn drawn_lights() -> El {
    el().key("lights").absolute(LIGHTS, 20.0).size(60.0, 14.0).a11y_hidden().shape_with(|_, _| {
        [0xff5f57, 0xffbd2e, 0x28c840].into_iter().enumerate().fold(Shape::new(), |shape, (i, color)| shape.rounded_rect([i as f32 * 23.0, 0.0, 14.0, 14.0], 7.0, hex(color)))
    })
}

fn app_pages_switcher(ui: &Ui, skin: &Skin) -> El {
    let raised_bg = if skin.dark { hex(0x636368) } else { Color::WHITE };
    let seg_track = hex(0x767680).alpha(if skin.dark { 0.24 } else { 0.12 });
    let mut group = row().key("app-pages").role("tablist").label("App pages").padding(2.0).gap(1.0).radius(9.0).fill(seg_track);
    for page in APP_PAGES {
        let on = ui.page == page;
        let btn = row()
            .key(page.name())
            .role("tab")
            .label(page.name())
            .checked(on)
            .focusable(true)
            .h(24.0)
            .px(11.0)
            .center()
            .radius(7.0)
            .on_press(move |ui: &mut Ui, _: &mut Tx| ui.go(page))
            .child(text(page.name()).key("words").font(skin.font(12.0, if on { 600.0 } else { 500.0 })).color(if on { skin.text } else { skin.dim }).a11y_hidden());
        group = group.child(if on { btn.fill(raised_bg).border(0.5, ctrl_stroke(skin)).shadow(1.0, 2.0, ctrl_shadow(skin)) } else { btn.hover(skin.hover) });
    }
    group
}

/// Overview page in the Instrument desktop window.
pub fn overview(ui: &Ui, skin: &Skin, cx: &Cx<Ui>) -> El {
    if ui.viewed.is_some() && ui.source().is_none() {
        let fill_h = (cx.window_size().1 - 74.0).max(380.0);
        return col().key("overview").w_full().px(16.0).pb(16.0).child(offline_display(ui, skin, false, fill_h));
    }
    let (Some(frame), Some(s)) = (ui.source(), ui.shown()) else {
        return col().key("overview").w_full().px(16.0).child(super::pages::waiting(skin));
    };

    let io_row = |key: &'static str, icon: &'static Icon, page: Page, series: &'static [Series], tags: [&'static str; 2], vals: [f32; 2], top_rule: bool| {
        let [a, b] = [per_second(vals[0]), per_second(vals[1])];
        let speed = |k: &'static str, tag: &'static str, v: String, ink: Color| {
            row().key(k).w_full().center_y().justify_between().child(text(tag).key("tag").font(skin.font(13.0, 550.0)).color(ink).a11y_hidden()).child(text(v).key("val").font(skin.font(13.0, 550.0)).color(skin.text).a11y_hidden())
        };
        let mut block = col()
            .key(key)
            .role("button")
            .label(format!("Open {key} page, {} {a}, {} {b}", tags[0], tags[1]))
            .focusable(true)
            .w_full()
            .pt(4.0)
            .pb(8.0)
            .gap(6.0)
            .radius(6.0)
            .hover(skin.hover)
            .on_press(move |ui: &mut Ui, _: &mut Tx| ui.go(page))
            .child(row().key("title").h(30.0).center_y().gap(6.0).child(glyph(icon, 16.0, skin.dim)).child(text(key).key("words").font(skin.font(13.0, 600.0)).color(skin.text).a11y_hidden()))
            .child(
                row()
                    .key("body")
                    .w_full()
                    .h(53.0)
                    .center_y()
                    .gap(22.0)
                    .child(tracer(ui, skin, "tracer", series, 42.0).grow(1.0).flex_basis(0.0).min_w(0.0))
                    .child(col().key("speeds").w(119.0).gap(7.0).child(speed("a", tags[0], a, skin.series[0])).child(speed("b", tags[1], b, skin.series[1]))),
            );
        if top_rule {
            block = block.pt(5.0).border_sides([1.0, 0.0, 0.0, 0.0], skin.hairline).radius(0.0);
        }
        block
    };

    let io_card = col()
        .key("io-card")
        .w_full()
        .min_h(213.0)
        .px(16.0)
        .py(1.0)
        .radius(13.0)
        .fill(skin.card)
        .border(1.0, skin.hairline)
        .child(io_row("Network", &glyphs::NETWORK, Page::Network, NET, ["↓", "↑"], [s.net_down, s.net_up], false))
        .child(io_row("Disk", &glyphs::DISK, Page::Disk, DISK, ["Read", "Write"], [s.disk_read, s.disk_write], true));

    let part = |key: &'static str, share: f32, card: El| el().key(key).grow(share).flex_basis(0.0).min_w(0.0).child(card);
    let lower = row().key("lower").w_full().items_stretch().gap(14.0).child(part("traffic", 1.08, io_card)).child(part("busiest", 1.0, busiest_rows(ui, skin, s, false, 5)));
    col().key("overview").w_full().px(16.0).pb(16.0).child(overview_display(ui, skin, s, false)).child(incident_line(ui, skin, frame, false)).child(lower)
}
