//! The popover under the menu bar: everything at a glance, with nothing to scroll.

use rune::{Color, Cx, El, Shape, SystemMaterial, Tx, col, el, row, text};

use super::charts::{Fit, graph};
use super::pages::{by_cpu, glance, heat, heat_ink, memory_parts, process_name, verdict};
use super::parts::{Mark, button, main_button, mark, meter};
use super::platinum::{sunken, windoid};
use super::recorder::measure_button;
use super::skin::Skin;
use super::{Page, Ui, aqua, aqua_pages, icons, pages};
use crate::engine::{Snapshot, known};
use crate::frame::{Series, degrees, duration, percent, rate, rpm, watts};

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
        Some(s) if skin.aqua_look() => return aqua_pages::menu(ui, skin, body, s),
        Some(s) if skin.classic_look() => classic(ui, skin, body, s),
        Some(s) => native(ui, skin, body, s),
    };
    if skin.aqua_look() {
        return aqua::menu(body);
    }
    if skin.classic_look() {
        return windoid(skin, body);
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

/// The moment on show, when it isn't now.
fn moment(ui: &Ui, skin: &Skin, height: f32) -> Option<El> {
    let secs = ui.ago_secs()?;
    let chip = row().key("moment").role("status").h(height).px(height * 0.4).center().gap(5.0).fill(skin.accent).radius(if skin.classic_look() { 0.0 } else { height / 2.0 });
    Some(chip.child(mark(Mark::Rewind, skin.on_accent)).child(text(format!("{} ago", duration(secs as f32))).key("words").font(skin.small()).color(skin.on_accent)))
}

/// The verdict, and the moment on show.
fn head(ui: &Ui, skin: &Skin, sign: El) -> El {
    let Some(frame) = &ui.frame else { return row() };
    let (_, words, detail) = verdict(frame);
    let label = format!("{words}, {detail}. Open the recorder");
    let title = text(words).key("words").truncate().font(skin.display(12.0, 600.0)).color(skin.text).a11y_hidden();
    let said = col().key("said").grow(1.0).flex_basis(0.0).min_w(0.0).gap(1.0).child(title).child(text(detail).key("detail").truncate().font(skin.small()).color(skin.dim).a11y_hidden());
    opens(row().key("head").w_full().h(34.0).center_y().gap(9.0), Page::Recorder, label).child(sign).child(said).children(moment(ui, skin, 22.0))
}

fn arrows([up, down]: [&str; 2], [a, b]: [f32; 2]) -> [String; 2] { [format!("{up} {}/s", rate(a)), format!("{down} {}/s", rate(b))] }

/// What has a bar, and how full each is.
fn levels(skin: &Skin, s: &Snapshot) -> Vec<(Page, &'static str, Vec<(f32, Color)>)> {
    let used = |v: f32| vec![(known(v).unwrap_or(0.0) / 100.0, skin.series[0])];
    let mut bars = vec![(Page::Cpu, "CPU", used(s.cpu_usage)), (Page::Memory, "Memory", memory_parts(skin, s)), (Page::Gpu, "GPU", used(s.gpu_usage))];
    if s.battery_present != 0 {
        bars.push((Page::Battery, "Battery", vec![(known(s.battery_percent).unwrap_or(0.0) / 100.0, skin.series[2])]));
    }
    bars
}

/// Classic's order in today's dress: bars, the CPU's graph, traffic side by side, the busiest processes.
fn native(ui: &Ui, skin: &Skin, body: El, s: &Snapshot) -> El {
    let rule = |key: &'static str| el().key(key).w_full().h(17.0).px(14.0).shape_with({
        let line = skin.hairline;
        move |[w, _], _| Shape::new().rect([14.0, 8.0, w - 28.0, 0.5], line)
    });
    // Trouble that is still going on. Nothing stands here when all is clear.
    let trouble = ui.frame.as_ref().map(|f| verdict(f)).filter(|(calm, ..)| !calm).map(|(_, words, detail)| {
        opens(row().key("trouble").w_full().h(26.0).px(8.0).center_y().gap(7.0).radius(6.0).hover(skin.hover), Page::Recorder, format!("{words}, {detail}. Open the recorder"))
            .child(mark(Mark::Alert, skin.bad))
            .child(text(words).key("words").font(skin.strong()).color(skin.text).a11y_hidden())
            .child(text(detail).key("detail").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.dim).a11y_hidden())
    });
    let bars = levels(skin, s).into_iter().map(|(page, name, parts)| {
        let value = glance(page, s).0;
        opens(row().key(name).w_full().h(23.0).px(8.0).center_y().radius(6.0).hover(skin.hover), page, format!("{name}: {value}"))
            .child(text(name).key("name").w(58.0).font(skin.font(12.0, 500.0)).color(skin.text))
            .child(el().key("bar-cell").grow(1.0).flex_basis(0.0).min_w(0.0).child(meter(skin, "bar", parts).h(6.0)))
            .child(row().key("value").w(44.0).justify_end().child(text(value).key("words").font(skin.strong()).color(skin.text)))
    });
    // What has no fullness to show: each temperature and each fan, as a reading beside its sign.
    let reading = |key: String, symbol: &'static str, name: &str, value: String, ink: Color| {
        row()
            .key(key)
            .center_y()
            .gap(4.0)
            .child(icons::symbol(symbol, 11.0, skin.dim))
            .children((!name.is_empty()).then(|| text(name.to_owned()).key("name").font(skin.body()).color(skin.dim)))
            .child(text(value).key("value").font(skin.strong()).color(ink))
    };
    let temps = s.temperatures().into_iter().filter(|(_, v)| known(*v).is_some());
    let mut sensors: Vec<(String, El)> = temps
        .enumerate()
        .map(|(i, (name, v))| (format!("{name} {}", degrees(v)), reading(format!("temp{i}"), "thermometer.medium", name, degrees(v), heat_ink(skin, v, skin.text))))
        .collect();
    sensors.extend(s.fans().iter().enumerate().filter(|(_, v)| known(**v).is_some()).map(|(i, &v)| {
        let value = if v < 1.0 { "Off".into() } else { rpm(v) };
        (format!("fan {value}"), reading(format!("fan{i}"), "fan", "", value, skin.text))
    }));
    let said = sensors.iter().map(|(words, _)| words.as_str()).collect::<Vec<_>>().join(", ");
    let sensors = (!sensors.is_empty()).then(|| {
        opens(row().key("sensors").w_full().min_h(23.0).px(8.0).py(4.0).center_y().flex_wrap().gaps(4.0, 14.0).radius(6.0).hover(skin.hover), Page::Sensors, said)
            .children(sensors.into_iter().map(|(_, made)| made))
    });
    // A graph in a well of its own, under its name.
    let caption = |words: &str| text(words.to_uppercase()).key("caption").font(skin.font(9.5, 600.0).tracking(0.8)).color(skin.dim).a11y_hidden();
    let well = |page: Page, key: &'static str, label: String, series: &'static [Series], tall: f32, beside: Vec<El>| {
        let top = row().key("top").w_full().h(22.0).px(8.0).center_y().gap(7.0).child(caption(key)).children(beside);
        opens(col().key(key).w_full().radius(8.0).clip_rounded(8.0).fill(skin.track), page, label).child(top).child(graph(ui, skin, key, series, Fit::Tile).h(tall))
    };
    let power = text(watts(s.system_watts)).key("power").font(skin.small()).color(skin.dim);
    let mut beside: Vec<El> = moment(ui, skin, 16.0).into_iter().collect();
    beside.extend([el().key("space").grow(1.0), power]);
    let cpu = well(Page::Cpu, "CPU", format!("CPU: {}, {}", percent(s.cpu_usage), watts(s.system_watts)), &[Series::Cpu], 44.0, beside);
    let traffic = |page: Page, key: &'static str, series: &'static [Series], words: [String; 2]| {
        // The arrow or letter is the key to its line.
        let said = |n: usize| {
            let (sign, amount) = words[n].split_once(' ').unwrap_or(("", &words[n]));
            let part = |key: &'static str, words: &str, ink: Color| text(words.to_owned()).key(key).font(skin.small()).color(ink);
            row().key(format!("said{n}")).gap(4.0).child(part("sign", sign, skin.series[n]).font(skin.font(11.0, 700.0))).child(part("amount", amount, if n == 0 { skin.text } else { skin.dim }))
        };
        col().key(format!("{key}-half")).grow(1.0).flex_basis(0.0).min_w(0.0).gap(5.0).child(well(page, key, format!("{key}: {}, {}", words[0], words[1]), series, 26.0, vec![])).child(row().key("words").w_full().px(2.0).justify_between().child(said(0)).child(said(1)))
    };
    let pair = row().key("traffic").w_full().gap(8.0).child(traffic(Page::Network, "Network", NET, arrows(["↓", "↑"], [s.net_down, s.net_up]))).child(traffic(Page::Disk, "Disk", DISK, arrows(["R", "W"], [s.disk_read, s.disk_write])));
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
    body.pt(10.0)
        .pb(11.0)
        .child(col().key("bars").w_full().px(6.0).children(trouble).children(bars).children(sensors))
        .child(col().key("graphs").w_full().px(14.0).pt(8.0).gap(8.0).child(cpu).child(pair))
        .child(rule("rule1"))
        .child(col().key("tasks").w_full().px(6.0).children(tasks))
        .child(rule("rule2"))
        .child(foot)
}

fn classic(ui: &Ui, skin: &Skin, body: El, s: &Snapshot) -> El {
    let mut bars = levels(skin, s);
    let (level, color) = heat(skin, s);
    bars.insert(3, (Page::Sensors, "Heat", vec![(level, color)]));
    let bars = bars.into_iter().map(|(page, name, parts)| {
        let value = glance(page, s).0;
        opens(row().key(name).w_full().h(20.0).center_y().gap(7.0), page, format!("{name}: {value}"))
            .child(icons::art(page, 16.0))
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
        row().key(format!("task{i}")).w_full().h(18.0).px(7.0).center_y().child(process_name(skin, task)).child(text(by_cpu(task)).key("cpu").font(skin.body()).color(skin.text))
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
        .child(head(ui, skin, icons::art(Page::Overview, 32.0)))
        .child(col().key("bars").w_full().children(bars))
        .child(opens(el().key("cpu-cell").w_full(), Page::Cpu, "CPU".into()).child(graph(ui, skin, "cpu", &[Series::Cpu], Fit::Tile).h(48.0)))
        .child(row().key("traffic").w_full().gap(8.0).child(traffic(Page::Network, "Network", NET, arrows(["↓", "↑"], [s.net_down, s.net_up]))).child(traffic(Page::Disk, "Disk", DISK, arrows(["R", "W"], [s.disk_read, s.disk_write]))))
        .child(sunken(col().key("tasks").w_full().children(tasks)))
        .child(foot)
}
