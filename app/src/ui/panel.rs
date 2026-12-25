//! The popover under the menu bar: everything at a glance, with nothing to scroll.

use rune::{Align, Color, Cx, El, Shape, Side, Spring, SystemMaterial, Tx, col, el, row, text};

use super::charts::{Fit, graph};
use super::pages::{by_cpu, glance, heat, heat_ink, memory_parts, process_name, verdict};
use super::parts::{Mark, button, main_button, mark, meter};
use super::platinum::{sunken, windoid};
use super::recorder::measure_button;
use super::skin::{Skin, hex};
use super::{Page, Ui, aqua, aqua_pages, icons, pages};
use crate::config::Theme;
use crate::engine::{Snapshot, Task, known};
use crate::frame::{Series, degrees, duration, ghz, memory, percent, rate, rpm, storage, watts};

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
    el().key("room").w_full().px(ROOM).pt(gap).pb(ROOM).child(surface(ui, &skin, cx).hit()).children(label(ui, &skin))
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

/// The verdict.
fn head(ui: &Ui, skin: &Skin, sign: El) -> El {
    let Some(frame) = &ui.frame else { return row() };
    let (_, words, detail) = verdict(frame);
    let label = format!("{words}, {detail}. Open the recorder");
    let title = text(words).key("words").truncate().font(skin.display(12.0, 600.0)).color(skin.text).a11y_hidden();
    let said = col().key("said").grow(1.0).flex_basis(0.0).min_w(0.0).gap(1.0).child(title).child(text(detail).key("detail").truncate().font(skin.small()).color(skin.dim).a11y_hidden());
    opens(row().key("head").w_full().h(34.0).center_y().gap(9.0), Page::Recorder, label).child(sign).child(said)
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
        let line = row().key(name).role("button").label(format!("{name}: {value}")).focusable(true).w_full().h(23.0).px(8.0).center_y().radius(6.0).hover(skin.hover)
            .child(text(name).key("name").w(58.0).font(skin.font(12.0, 500.0)).color(skin.text))
            .child(el().key("bar-cell").grow(1.0).flex_basis(0.0).min_w(0.0).child(meter(skin, "bar", parts).h(6.0)))
            .child(row().key("value").w(44.0).justify_end().child(text(value).key("words").font(skin.strong()).color(skin.text)));
        unfold(ui, skin, page, line, s)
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
    let beside = vec![el().key("space").grow(1.0), power];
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
        .child(gives_way(ui, s, col().key("list").w_full().child(rule("rule1")).child(col().key("tasks").w_full().px(6.0).children(tasks))))
        .child(rule("rule2"))
        .child(foot)
}

fn classic(ui: &Ui, skin: &Skin, body: El, s: &Snapshot) -> El {
    let mut bars = levels(skin, s);
    let (level, color) = heat(skin, s);
    bars.insert(3, (Page::Sensors, "Heat", vec![(level, color)]));
    let bars = bars.into_iter().map(|(page, name, parts)| {
        let value = glance(page, s).0;
        let line = row().key(name).role("button").label(format!("{name}: {value}")).focusable(true).w_full().h(20.0).center_y().gap(7.0)
            .child(icons::art(page, 16.0))
            .child(text(name).key("name").w(48.0).font(skin.body()).color(skin.text))
            .child(el().key("bar-cell").grow(1.0).flex_basis(0.0).min_w(0.0).child(meter(skin, "bar", parts)))
            .child(row().key("value").w(36.0).justify_end().child(text(value).key("words").font(skin.display(12.0, 400.0)).color(skin.text)));
        unfold(ui, skin, page, line, s)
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
        .child(gives_way(ui, s, sunken(col().key("tasks").w_full().children(tasks))))
        .child(foot)
}

/// Hangs from the graph under the pointer: when that was, what it read, and who was the busiest.
fn label(ui: &Ui, skin: &Skin) -> Option<El> {
    let (series, s) = (ui.pointed?, ui.back.and(ui.shown())?);
    let when = ui.ago_secs().map_or("Now".into(), |secs| format!("{} ago", duration(secs as f32)));
    let ink = if skin.aqua_look() { hex(0x222222) } else { skin.text };
    let dim = if skin.framed() { hex(0x555555) } else { skin.dim };
    let said = |key: String, words: String, weight: f32, ink: Color| text(words).key(key).font(skin.font(11.0, weight)).color(ink);
    let values = series.iter().enumerate().map(|(n, one)| {
        let sign = match one { Series::NetDown => "↓ ", Series::NetUp => "↑ ", Series::DiskRead => "R ", Series::DiskWrite => "W ", _ => "" };
        let color = if series.len() > 1 && !skin.classic_look() { skin.series[n] } else { ink };
        said(format!("value{n}"), format!("{sign}{}", one.words(one.read(s))), 700.0, color)
    });
    let page = match series[0] { Series::NetDown => Page::Network, Series::DiskRead => Page::Disk, _ => Page::Cpu };
    let (tasks, used) = users(page, s);
    let who = tasks.first().map(|task| {
        row().key("who").gap(5.0).center_y().child(icons::process(task, false)).child(said("name".into(), task.name(), 400.0, ink)).child(said("used".into(), used(task), 400.0, dim))
    });
    let top = row().key("values").gap(9.0).center_y().child(said("when".into(), when, 400.0, dim)).children(values);
    let made = col().key("label").px(9.0).py(6.0).gap(4.0).child(top).children(who);
    let made = match skin.theme {
        // Balloon Help.
        Theme::Classic => made.fill(hex(0xffffcc)).border(1.0, Color::BLACK).shadow(1.0, 0.0, Color::BLACK.alpha(0.5)),
        Theme::Aqua => made.fill(hex(0xffffc7)).border(0.5, hex(0xa0a070)).shadow(3.0, 8.0, Color::BLACK.alpha(0.35)),
        Theme::Bondi => made.radius(9.0).fill(skin.plastic?.flavor.color().mix(Color::BLACK, 0.35)).shadow(4.0, 14.0, Color::BLACK.alpha(0.35)),
        Theme::Native => made.radius(9.0).fill(if skin.dark { hex(0x48484c) } else { Color::WHITE }).shadow(4.0, 14.0, Color::BLACK.alpha(0.35)),
    };
    // Every word of it is in the popover too, and Rune trips over reading out what floats.
    Some(made.inert().a11y_hidden().anchored("post", if skin.aqua_look() { Side::Bottom } else { Side::Top }, Align::Center, 5.0).anchored_in("panel"))
}

/// The greater of `two` rates, under its sign.
fn busier(signs: [&str; 2], two: [f32; 2]) -> String {
    let [a, b] = two.map(|v| known(v).unwrap_or(0.0));
    let most = usize::from(b > a);
    format!("{} {}/s", signs[most], rate(two[most]))
}

/// The processes that use the most of what `page` is about, and how to say how much.
fn users(page: Page, s: &Snapshot) -> (&[Task], fn(&Task) -> String) {
    match page {
        Page::Cpu => (s.top_cpu(), by_cpu),
        Page::Memory => (s.top_memory(), |t| memory(t.memory)),
        Page::Network => (s.top_network(), |t| busier(["↓", "↑"], [t.net_down, t.net_up])),
        Page::Disk => (s.top_disk(), |t| busier(["R", "W"], [t.disk_read, t.disk_write])),
        _ => (&[], by_cpu),
    }
}

/// How a reading opens, and its gel moves.
pub const FOLD: Spring = Spring::new(0.3, 0.0);

/// Makes a reading's `line` open where it stands.
pub fn unfold(ui: &Ui, skin: &Skin, page: Page, line: El, s: &Snapshot) -> El {
    let open = ui.opened == Some(page);
    // Mac OS's own sign for something that opens in place.
    let arrow = Shape::new().fill(vec![[1.0, 0.2], [5.2, 3.0], [1.0, 5.8]], if skin.aqua_look() { hex(0x555555) } else { skin.dim });
    let sign = el().key("sign").size(6.0, 6.0).rotate(if open { std::f32::consts::FRAC_PI_2 } else { 0.0 }).shape(arrow);
    let sign = match skin.theme {
        Theme::Classic => super::platinum::triangle(open).absolute(-10.0, 5.0),
        Theme::Aqua => sign.absolute(4.0, 7.0),
        Theme::Native | Theme::Bondi => sign.absolute(-1.5, 8.0),
    };
    let line = line.expanded(open).press_group().on_press(move |ui: &mut Ui, _: &mut Tx| ui.opened = (!open).then_some(page)).child(sign);
    let more = el().key("more").w_full().animated_height_auto(open, FOLD).children(open.then(|| inside(ui, skin, page, s)));
    col().key(format!("{}-fold", page.name())).w_full().child(line).child(more)
}

/// The list of busiest processes gives way to the one in the open reading.
pub fn gives_way(ui: &Ui, s: &Snapshot, list: El) -> El {
    let shut = ui.opened.is_some_and(|page| !users(page, s).0.is_empty());
    let list = if shut { list.inert().a11y_hidden() } else { list };
    col().key("busiest-fold").w_full().animated_height_auto(!shut, FOLD).child(list)
}

/// What a reading is made of, who is behind it, and the way to its page.
fn inside(ui: &Ui, skin: &Skin, page: Page, s: &Snapshot) -> El {
    let dim = if skin.aqua_look() { hex(0x707070) } else { skin.dim };
    let [a, b, c] = skin.series;
    let plain = |name, value| (name, value, None);
    let facts = match page {
        Page::Memory => vec![("Apps", memory(s.memory_app), Some(a)), ("Wired", memory(s.memory_wired), Some(b)), ("Compressed", memory(s.memory_compressed), Some(c)), ("Free", memory(s.memory_total.saturating_sub(s.memory_used)), Some(skin.track))],
        Page::Gpu => vec![plain("Clock", ghz(s.gpu_mhz)), plain("Memory", memory(s.gpu_memory)), plain("Power", watts(s.gpu_watts)), plain("Heat", degrees(s.gpu_temp))],
        Page::Sensors => s.temperatures().into_iter().map(|(name, v)| plain(name, degrees(v))).chain(s.fans().iter().map(|&v| plain("Fan", rpm(v)))).collect(),
        Page::Disk => vec![plain("Free", storage(s.disk_free)), plain("Total", storage(s.disk_total))],
        Page::Network => vec![plain("Down", format!("{}/s", rate(s.net_down))), plain("Up", format!("{}/s", rate(s.net_up)))],
        Page::Battery => vec![plain("Health", percent(s.battery_health)), plain("Cycles", s.battery_cycles.to_string())],
        _ => Vec::new(),
    };
    let facts = facts.into_iter().enumerate().map(|(i, (name, value, swatch))| {
        let said = |key: &'static str, words: String, ink: Color| text(words).key(key).font(skin.small()).color(ink);
        row()
            .key(format!("fact{i}"))
            .grow(1.0)
            .flex_basis(120.0)
            .h(16.0)
            .center_y()
            .gap(5.0)
            .children(swatch.map(|color| el().key("swatch").size(7.0, 7.0).radius(if skin.framed() { 0.0 } else { 2.0 }).fill(color)))
            .child(said("name", name.to_owned(), dim).grow(1.0))
            .child(said("value", value, skin.text))
    });
    let made = if page == Page::Cpu { super::charts::cores(skin, s.cores(), 34.0) } else { row().key("facts").w_full().flex_wrap().gaps(2.0, 18.0).children(facts) };
    let (tasks, used) = users(page, s);
    let who = tasks.iter().take(4).enumerate().map(|(i, task)| {
        row()
            .key(format!("user{i}"))
            .w_full()
            .h(if skin.framed() { 18.0 } else { 21.0 })
            .center_y()
            .gap(7.0)
            .child(icons::process(task, false))
            .child(text(task.name()).key("name").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.text))
            .child(text(used(task)).key("used").font(skin.body()).color(dim))
    });
    let body = col().key("body").w_full().gap(6.0).child(made).child(col().key("who").w_full().children(who));
    let (body, side) = match skin.theme {
        Theme::Classic => (sunken(body).padding(9.0), 0.0),
        Theme::Aqua => (body.pl(38.0).pr(14.0), 0.0),
        Theme::Native | Theme::Bondi => (body.padding(9.0).radius(8.0).fill(skin.track), 8.0),
    };
    let words = format!("Open {} Page", page.name());
    let way = if skin.aqua_look() {
        aqua_pages::action(ui, skin, "page", None, &words, String::new(), move |ui| (ui.open_window)(page)).pl(38.0)
    } else {
        button(skin, "page", &words, move |ui: &mut Ui, _: &mut Tx| (ui.open_window)(page)).self_end()
    };
    col().key("inside").w_full().px(side).pt(3.0).pb(7.0).gap(6.0).child(body).child(way)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::mpsc::channel;

    use rune::{Env, Runtime};

    use super::*;
    use crate::config::Config;

    thread_local!(static OPENED: Cell<Option<Page>> = const { Cell::new(None) });

    /// A row opens in place, so the page is reached from inside it. In Aqua that waits for the blink.
    #[test]
    fn a_reading_opens_in_place_and_leads_to_its_page() {
        for theme in Theme::ALL {
            let mut ui = Ui::new(Config { theme, ..Config::default() }, channel().0, |page| OPENED.set(Some(page)));
            ui.receive(crate::sample_frame());
            let mut rt = Runtime::new(ui, view, (OUTER, 700.0), Env::new(true, 2.0));
            rt.poll = Some(Ui::blink);
            let click = |rt: &mut Runtime<Ui>, path: &str| {
                let [x, y]: [f32; 2] = rt.find(path).unwrap_or_else(|| panic!("no {path} in {theme:?}")).into();
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                (0..60).for_each(|_| _ = rt.frame(1.0 / 60.0));
            };
            (0..60).for_each(|_| _ = rt.frame(1.0 / 60.0));
            click(&mut rt, "CPU-fold/CPU");
            assert_eq!((rt.state.opened, OPENED.take()), (Some(Page::Cpu), None), "{theme:?}");
            click(&mut rt, "inside/page");
            assert_eq!(OPENED.take(), Some(Page::Cpu), "{theme:?}");
            click(&mut rt, "CPU-fold/CPU");
            assert_eq!(rt.state.opened, None, "{theme:?}");
        }
    }
}
