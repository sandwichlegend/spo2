//! The popover under the menu bar: everything at a glance, with nothing to scroll.

use rune::{Color, Cx, El, Shape, SystemMaterial, Tx, col, el, row, text};

use super::charts::{Fit, graph, ring};
use super::pages::{by_cpu, glance, heat, memory_parts, process_name, verdict};
use super::parts::{Mark, button, main_button, mark, meter};
use super::platinum::{sunken, windoid};
use super::recorder::measure_button;
use super::skin::{Skin, hex};
use super::{Page, Ui, aqua, icons, pages};
use crate::engine::{Snapshot, known};
use crate::frame::{Series, duration, percent, rate, watts};

const WIDTH: f32 = 332.0;
/// Clear space at its sides and foot, for its shadow to fall on.
pub const ROOM: f32 = 32.0;
/// The whole width, with that space.
pub const OUTER: f32 = WIDTH + 2.0 * ROOM;
/// The most processes it lists.
const BUSIEST: usize = 5;

const NET: &[Series] = &[Series::NetDown, Series::NetUp];
const DISK: &[Series] = &[Series::DiskRead, Series::DiskWrite];

pub fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    let skin = ui.skin(cx).floating();
    // Aqua's hangs from the menu bar as a menu does. The others float a little under it.
    let gap = if skin.aqua_look() { 0.0 } else { 6.0 };
    // Only the popover itself takes clicks. The space round it lets them through.
    el().key("room").w_full().px(ROOM).pt(gap).pb(ROOM).child(surface(ui, &skin, cx).hit())
}

fn surface(ui: &Ui, skin: &Skin, cx: &mut Cx<Ui>) -> El {
    cx.focus_ring(2.0, 1.0, skin.accent);
    let body = col().key("panel").role("dialog").label("SpO2").w_full();
    let body = match ui.shown() {
        None => body.padding(14.0).child(pages::waiting(skin)),
        Some(s) if skin.framed() => framed(ui, skin, body, s),
        Some(s) => native(ui, skin, body, s),
    };
    if skin.framed() {
        return if skin.aqua_look() { aqua::panel(body) } else { windoid(skin, body) };
    }
    if let Some(plastic) = skin.plastic {
        return plastic.behind(body.clip_rounded(16.0), 16.0, ui.load(), cx.system_reduced_transparency());
    }
    body.radius(16.0).clip_rounded(16.0).fill(if skin.dark { Color::srgb(0x2a2a2d) } else { Color::srgb(0xf6f6f8) }).system_material(SystemMaterial::Popover)
}

/// Makes `el` a button that opens a page in the window.
fn opens(el: El, page: Page, label: String) -> El {
    el.role("button").label(label).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| (ui.open_window)(page))
}

/// The verdict, and the moment on show when it isn't now.
fn head(ui: &Ui, skin: &Skin, sign: impl Fn(bool) -> El) -> El {
    let Some(frame) = &ui.frame else { return row() };
    let (calm, words, detail) = verdict(frame);
    let label = format!("{words}, {detail}. Open the recorder");
    let title = text(words).key("words").truncate().font(skin.display(if skin.framed() { 12.0 } else { 14.0 }, 600.0)).color(skin.text).a11y_hidden();
    let said = col().key("said").grow(1.0).flex_basis(0.0).min_w(0.0).gap(1.0).child(title).child(text(detail).key("detail").truncate().font(skin.small()).color(skin.dim).a11y_hidden());
    let ago = ui.ago_secs().map(|secs| {
        let chip = row().key("moment").role("status").h(22.0).px(9.0).center().gap(5.0).fill(skin.accent).radius(if skin.classic_look() { 0.0 } else { 11.0 });
        chip.child(mark(Mark::Rewind, skin.on_accent)).child(text(format!("{} ago", duration(secs as f32))).key("words").font(skin.small()).color(skin.on_accent))
    });
    opens(row().key("head").w_full().h(34.0).center_y().gap(9.0), Page::Recorder, label).child(sign(calm)).child(said).children(ago)
}

fn arrows([up, down]: [&str; 2], [a, b]: [f32; 2]) -> [String; 2] { [format!("{up} {}/s", rate(a)), format!("{down} {}/s", rate(b))] }

fn native(ui: &Ui, skin: &Skin, body: El, s: &Snapshot) -> El {
    let rule = |key: &'static str| el().key(key).w_full().h(17.0).px(14.0).shape_with({
        let line = skin.hairline;
        move |[w, _], _| Shape::new().rect([14.0, 8.0, w - 28.0, 0.5], line)
    });
    let used = |v: f32| vec![(known(v).unwrap_or(0.0) / 100.0, skin.series[0])];
    let dial = |page: Page, name: &'static str, open: bool, parts, limit| {
        let value = glance(page, s).0;
        let middle = text(value.clone()).key("value").font(skin.font(14.0, 600.0)).color(skin.text);
        let made = col().key(name).grow(1.0).flex_basis(0.0).items_center().gap(5.0).radius(8.0);
        opens(made, page, format!("{name}: {value}"))
            .child(ring(skin, "ring", 58.0, open, parts, limit, middle))
            .child(text(name).key("name").font(skin.small()).color(skin.dim).a11y_hidden())
    };
    let (level, color, limit) = heat(skin, s);
    let dials = row()
        .key("dials")
        .w_full()
        .px(8.0)
        .child(dial(Page::Cpu, "CPU", false, used(s.cpu_usage), None))
        .child(dial(Page::Memory, "Memory", false, memory_parts(skin, s), None))
        .child(dial(Page::Gpu, "GPU", false, used(s.gpu_usage), None))
        .child(dial(Page::Sensors, "Heat", true, vec![(level, color)], Some(limit)));
    let line = |page: Page, symbol: &'static str, name: &'static str, series: &'static [Series], [first, second]: [String; 2]| {
        let value = |key: &'static str, words: String, ink, weight| text(words).key(key).font(skin.font(12.0, weight).lh(15.0)).color(ink);
        let strong = value("first", first.clone(), skin.text, 500.0);
        let soft = (!second.is_empty()).then(|| value("second", second.clone(), skin.dim, 400.0));
        opens(row().key(name).w_full().h(36.0).px(8.0).center_y().gap(6.0).radius(8.0).hover(skin.hover), page, format!("{name}: {first} {second}"))
            .child(icons::symbol(symbol, 13.0, skin.dim))
            .child(text(name).key("name").w(56.0).font(skin.font(13.0, 500.0)).color(skin.text))
            .child(el().key("spark-cell").grow(1.0).flex_basis(0.0).min_w(0.0).child(graph(ui, skin, name, series, Fit::Spark).h(24.0)))
            .child(col().key("value").w(92.0).items_end().child(strong).children(soft))
    };
    let mut lines = vec![
        line(Page::Cpu, "cpu", "CPU", &[Series::Cpu], [percent(s.cpu_usage), String::new()]),
        line(Page::Sensors, "bolt.fill", "Power", &[Series::Power], [watts(s.system_watts), String::new()]),
        line(Page::Network, "network", "Network", NET, arrows(["↓", "↑"], [s.net_down, s.net_up])),
        line(Page::Disk, "internaldrive", "Disk", DISK, arrows(["R", "W"], [s.disk_read, s.disk_write])),
    ];
    if s.battery_present != 0 {
        let (value, [state, _]) = glance(Page::Battery, s);
        lines.push(line(Page::Battery, "battery.75percent", "Battery", &[], [value, state]));
    }
    let tasks = s.top_cpu().iter().take(BUSIEST).enumerate().map(|(i, task)| {
        row()
            .key(format!("task{i}"))
            .w_full()
            .h(25.0)
            .px(8.0)
            .center_y()
            .child(process_name(skin, task))
            .child(text(by_cpu(task)).key("cpu").font(skin.body()).color(skin.dim))
    });
    let gear = el()
        .key("settings")
        .role("button")
        .label("Settings")
        .focusable(true)
        .size(28.0, 24.0)
        .center()
        .radius(7.0)
        .hover(skin.hover)
        .child(icons::symbol("gearshape", 13.0, skin.dim))
        .help("Settings")
        .on_press(|ui: &mut Ui, _: &mut Tx| (ui.open_window)(Page::MenuBar));
    let foot = row()
        .key("foot")
        .w_full()
        .px(14.0)
        .center_y()
        .gap(6.0)
        .child(measure_button(skin, ui.frame.as_ref().and_then(|f| f.record.run.as_ref()), true))
        .child(el().key("space").grow(1.0))
        .child(gear)
        .child(button(skin, "open", "Open SpO2", |ui: &mut Ui, _: &mut Tx| (ui.open_window)(Page::Overview)));
    let sign = |calm| if calm { mark(Mark::Dot, skin.good) } else { mark(Mark::Alert, skin.bad) };
    body.pt(10.0)
        .pb(11.0)
        .child(head(ui, skin, sign).px(14.0))
        .child(el().key("air").h(10.0))
        .child(dials)
        .child(rule("rule1"))
        .child(col().key("lines").w_full().px(6.0).children(lines))
        .child(rule("rule2"))
        .child(col().key("tasks").w_full().px(6.0).children(tasks))
        .child(rule("rule3"))
        .child(foot)
}

/// The two old themes' popover: bars, then graphs, then a list.
fn framed(ui: &Ui, skin: &Skin, body: El, s: &Snapshot) -> El {
    let used = |v: f32| vec![(known(v).unwrap_or(0.0) / 100.0, skin.series[0])];
    let aqua = skin.aqua_look();
    let icon = |page: Page| if aqua { icons::symbol(page.symbol(), 13.0, hex(0x3d5a8c)) } else { icons::art(page, 16.0) };
    let (level, color, _) = heat(skin, s);
    let mut bars = vec![
        (Page::Cpu, "CPU", used(s.cpu_usage)),
        (Page::Memory, "Memory", memory_parts(skin, s)),
        (Page::Gpu, "GPU", used(s.gpu_usage)),
        (Page::Sensors, "Heat", vec![(level, color)]),
    ];
    if s.battery_present != 0 {
        bars.push((Page::Battery, "Battery", vec![(known(s.battery_percent).unwrap_or(0.0) / 100.0, skin.series[2])]));
    }
    let bars = bars.into_iter().map(|(page, name, parts)| {
        let value = glance(page, s).0;
        opens(row().key(name).w_full().h(20.0).center_y().gap(7.0), page, format!("{name}: {value}"))
            .child(icon(page))
            .child(text(name).key("name").w(48.0).font(skin.body()).color(skin.text))
            .child(el().key("bar-cell").grow(1.0).flex_basis(0.0).min_w(0.0).child(meter(skin, "bar", parts)))
            .child(row().key("value").w(36.0).justify_end().child(text(value).key("words").font(skin.display(12.0, 400.0)).color(skin.text)))
    });
    let traffic = |page: Page, key: &'static str, series: &'static [Series], words: [String; 2]| {
        let [a, b] = words;
        opens(col().key(key).grow(1.0).flex_basis(0.0).min_w(0.0).gap(4.0), page, format!("{key}: {a}, {b}"))
            .child(graph(ui, skin, key, series, Fit::Spark).h(34.0))
            .child(row().key("words").w_full().justify_between().child(text(a).key("a").font(skin.small()).color(skin.dim)).child(text(b).key("b").font(skin.small()).color(skin.dim)))
    };
    let tasks = s.top_cpu().iter().take(BUSIEST).enumerate().map(|(i, task)| {
        let face = if aqua && i % 2 == 1 { hex(0xedf3fe) } else { Color::TRANSPARENT };
        row().key(format!("task{i}")).w_full().h(18.0).px(7.0).center_y().fill(face).child(process_name(skin, task)).child(text(by_cpu(task)).key("cpu").font(skin.body()).color(skin.text))
    });
    let foot = row()
        .key("foot")
        .w_full()
        .h(28.0)
        .px(4.0)
        .center_y()
        .child(measure_button(skin, ui.frame.as_ref().and_then(|f| f.record.run.as_ref()), true))
        .child(el().key("space").grow(1.0))
        .child(button(skin, "settings", "Settings…", |ui: &mut Ui, _: &mut Tx| (ui.open_window)(Page::MenuBar)))
        .child(el().key("air").w(12.0))
        .child(main_button(skin, "open", "Open", |ui: &mut Ui, _: &mut Tx| (ui.open_window)(Page::Overview)));
    body.padding(10.0)
        .gap(8.0)
        .child(head(ui, skin, |calm| match (aqua, calm) {
            (true, true) => mark(Mark::Dot, skin.good),
            (true, false) => mark(Mark::Alert, skin.bad),
            (false, _) => icons::art(Page::Overview, 32.0),
        }))
        .child(col().key("bars").w_full().children(bars))
        .child(opens(el().key("cpu-cell").w_full(), Page::Cpu, "CPU".into()).child(graph(ui, skin, "cpu", &[Series::Cpu], Fit::Tile).h(48.0)))
        .child(row().key("traffic").w_full().gap(8.0).child(traffic(Page::Network, "Network", NET, arrows(["↓", "↑"], [s.net_down, s.net_up]))).child(traffic(Page::Disk, "Disk", DISK, arrows(["R", "W"], [s.disk_read, s.disk_write]))))
        .child(if aqua { aqua::list_box(col().key("tasks").w_full().children(tasks)) } else { sunken(col().key("tasks").w_full().children(tasks)) })
        .child(foot)
}
