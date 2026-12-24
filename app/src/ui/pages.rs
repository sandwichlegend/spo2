//! The overview and a page per metric: what each says about a sample.

use std::time::{SystemTime, UNIX_EPOCH};

use rune::{Color, El, Shape, Tx, col, el, row, text};

use super::charts::{Fit, cores, day_graph, framed, graph, hours_foot, minutes_foot};
use super::parts::{card, choice, choices, figure, keyed, meter, note, pair, section, swatch};
use super::platinum::{group_box, sunken};
use super::skin::{Skin, hex};
use super::{Page, Ui, aqua, aqua_pages, icons};
use crate::connections::{AppSummary, Period, ServerSummary, summarize, traffic};
use crate::engine::{Interface, Snapshot, Task, known};
use crate::frame::{
    Frame, HISTORY, Series, degrees, duration, ghz, hours, memory, memory_percent, per_second, percent, rpm, scale, storage, uptime, watts,
};
use crate::history::{AppRate, Minute, minute_of, points, time_of};
use crate::mac::{chip, short_time};
use crate::recorder::Trouble;

/// The most apps and servers shown at once before summarizing the rest.
const MAX_APPS: usize = 12;
const MAX_SERVERS: usize = 10;

/// The recorder calls it heat at this temperature.
const HOT: f32 = 90.0;

impl Trouble {
    /// What it is called while it lasts, afterwards, and as a heading.
    pub fn words(self) -> [&'static str; 3] {
        match self {
            Trouble::Cpu => ["CPU is high", "CPU was high", "CPU high"],
            Trouble::Heat => ["Running hot", "Ran hot", "Hot"],
            Trouble::Memory => ["Memory is short", "Memory was short", "Memory short"],
        }
    }

    pub fn peak(self, v: f32) -> String {
        if self == Trouble::Heat { degrees(v) } else { percent(v) }
    }
}

/// Is this Mac fine, and if not, why: the answer in a few words, and the rest of the sentence.
pub fn verdict(frame: &Frame) -> (bool, String, String) {
    let incidents = &frame.record.incidents;
    let with = |mut words: String, culprit: &Option<String>| {
        words.extend(culprit.iter().map(|name| format!(" · {name}")));
        words
    };
    if let Some(first) = incidents.iter().find(|i| i.ongoing) {
        let others = incidents.iter().filter(|i| i.ongoing).count() - 1;
        let more = if others > 0 { format!(" · and {others} more") } else { String::new() };
        return (false, first.trouble.words()[0].into(), with(format!("for {}", duration(first.secs)), &first.culprit) + &more);
    }
    let s = frame.now();
    if s.disk_total > 0 && s.disk_free < s.disk_total / 20 {
        return (false, "Disk is almost full".into(), format!("{} free", storage(s.disk_free)));
    }
    // What just ended is still the answer to "why was it slow?".
    let recent = incidents.first().filter(|i| i.began.elapsed().is_ok_and(|ago| ago.as_secs_f32() - i.secs < 600.0));
    let detail = match recent {
        Some(i) => with(format!("{} at {} for {}", i.trouble.words()[1], short_time(i.began), duration(i.secs)), &i.culprit),
        None => format!("Up {}", uptime(s.uptime_secs)),
    };
    (true, "All clear".into(), detail)
}

/// What a page's metric reads now: the one number, and two things about it.
pub fn glance(page: Page, s: &Snapshot) -> (String, [String; 2]) {
    match page {
        Page::Cpu => (percent(s.cpu_usage), [format!("User {}", percent(s.cpu_user)), format!("System {}", percent(s.cpu_system))]),
        // An idle GPU is powered off and has no clock.
        Page::Gpu => (percent(s.gpu_usage), [
            if s.gpu_usage == 0.0 { "Idle".into() } else { ghz(s.gpu_mhz) },
            format!("{} in use", memory(s.gpu_memory)),
        ]),
        Page::Memory => (percent(memory_percent(s)), [
            format!("{} of {}", memory(s.memory_used), memory(s.memory_total)),
            format!("Pressure {}", pressure(s).to_lowercase()),
        ]),
        Page::Sensors => (degrees(s.cpu_temp), [
            watts(s.system_watts),
            s.fans().iter().copied().reduce(f32::max).map_or(String::new(), |v| if v < 1.0 { "Fan off".into() } else { format!("Fan {}", rpm(v)) }),
        ]),
        Page::Network => (per_second(s.net_down), ["Down".into(), format!("{} up", per_second(s.net_up))]),
        Page::Disk => (per_second(s.disk_read), ["Read".into(), format!("{} written", per_second(s.disk_write))]),
        Page::Battery => (percent(s.battery_percent), [
            match s.battery_charging { 0 => "On battery", 1 => "Charging", _ => "Plugged in" }.into(),
            if s.battery_minutes > 0 { format!("{} {}", uptime(u64::from(s.battery_minutes) * 60), if s.battery_charging == 0 { "left" } else { "to full" }) } else { String::new() },
        ]),
        Page::Overview | Page::Recorder | Page::Servers | Page::MenuBar | Page::General => Default::default(),
    }
}

fn pressure(s: &Snapshot) -> &'static str {
    match s.memory_pressure {
        4 => "Critical",
        2 => "High",
        _ => "Normal",
    }
}

/// The line under a page's title.
pub fn about(ui: &Ui, page: Page, frame: &Frame) -> Vec<String> {
    let s = frame.now();
    match page {
        Page::Cpu => vec![chip(), format!("{} cores", s.cores().len())],
        Page::Gpu => vec![chip()],
        Page::Memory => vec![format!("{} installed", memory(s.memory_total)), format!("{} processes", s.task_total)],
        Page::Disk => vec![format!("{} available of {}", storage(s.disk_free), storage(s.disk_total))],
        Page::Servers => vec![match ui.config.servers.len() {
            0 => "No servers added".into(),
            1 => "1 server".into(),
            n => format!("{n} servers"),
        }],
        Page::MenuBar => vec![match ui.config.items.len() { 1 => "1 component".into(), n => format!("{n} components") }],
        Page::General => vec![concat!("SpO2 ", env!("CARGO_PKG_VERSION")).into()],
        _ => {
            let (_, words, detail) = verdict(frame);
            vec![words, detail]
        }
    }
}

/// What a page's graph plots.
pub fn series(page: Page) -> &'static [Series] {
    match page {
        Page::Cpu => &[Series::Cpu],
        Page::Gpu => &[Series::Gpu],
        Page::Memory => &[Series::Memory],
        Page::Sensors => &[Series::Temperature],
        Page::Network => &[Series::NetDown, Series::NetUp],
        Page::Disk => &[Series::DiskRead, Series::DiskWrite],
        _ => &[],
    }
}

/// The colour of a temperature: `cool` until it nears [`HOT`].
pub fn heat_ink(skin: &Skin, temp: f32, cool: Color) -> Color {
    match known(temp) {
        Some(v) if v >= HOT => skin.bad,
        Some(v) if v >= HOT - 10.0 => skin.warn,
        _ => cool,
    }
}

/// How far along its bar the CPU's temperature is, and the colour that goes with it. The bar spans
/// what the temperature's graph does.
pub fn heat(skin: &Skin, s: &Snapshot) -> (f32, Color) {
    (crate::config::Metric::Temperature.fraction(s), heat_ink(skin, s.cpu_temp, skin.series[0]))
}

/// What fills the memory, as shares of all of it.
pub fn memory_parts(skin: &Skin, s: &Snapshot) -> Vec<(f32, Color)> {
    let share = |bytes: u64| bytes as f32 / s.memory_total.max(1) as f32;
    [s.memory_app, s.memory_wired, s.memory_compressed].map(share).into_iter().zip(skin.series).collect()
}

/// Two things side by side and equally wide.
fn halves(key: impl Into<String>, gap: f32, pair: Vec<El>) -> El {
    let short = pair.len() < 2;
    let half = |i: usize, inside: El| col().key(format!("half{i}")).grow(1.0).flex_basis(0.0).min_w(0.0).child(inside);
    row()
        .key(key.into())
        .w_full()
        .items_stretch()
        .gap(gap)
        .children(pair.into_iter().enumerate().map(|(i, inside)| half(i, inside)))
        .children(short.then(|| el().key("half1").grow(1.0).flex_basis(0.0)))
}

/// Named values in two columns.
fn facts(skin: &Skin, facts: Vec<(String, String)>) -> El {
    let facts: Vec<_> = if skin.aqua_look() { facts.into_iter().map(|(name, value)| (name + ":", value)).collect() } else { facts };
    let lines: Vec<El> = facts
        .chunks(2)
        .enumerate()
        .map(|(i, two)| halves(format!("facts{i}"), 32.0, two.iter().map(|(name, value)| pair(skin, name.clone(), name, value.clone())).collect()))
        .collect();
    col().key("facts").w_full().gap(6.0).children(lines)
}

/// Bondi's overview: the CPU large, everything else as a number, and nothing in a box.
fn calm(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    let opens = |made: El, page: Page, name: &str, value: &str| {
        made.role("button").label(format!("{name}: {value}")).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.go(page))
    };
    let caption = |key: &'static str, words: String| text(words).key(key).truncate().font(skin.body()).color(skin.dim).a11y_hidden();
    let (load, about) = glance(Page::Cpu, s);
    let cpu = opens(col().key("CPU-tile").w_full(), Page::Cpu, "CPU", &load)
        .child(caption("title", "CPU".into()))
        .child(figure(skin, 52.0, &load, about))
        .child(graph(ui, skin, "CPU", series(Page::Cpu), Fit::Tile).h(124.0));
    let of = |page: Page, detail: usize| {
        let (value, mut about) = glance(page, s);
        (page, page.name(), value, std::mem::take(&mut about[detail]))
    };
    let mut readings = vec![of(Page::Memory, 0), of(Page::Gpu, 0), of(Page::Sensors, 0), of(Page::Network, 1), of(Page::Disk, 1)];
    if Page::Battery.present(s) {
        readings.push(of(Page::Battery, 0));
    } else if let Some(&fastest) = s.fans().iter().max_by(|a, b| a.total_cmp(b)) {
        readings.push((Page::Sensors, "Fan", if fastest < 1.0 { "Off".into() } else { rpm(fastest) }, String::new()));
    }
    let rows = readings.chunks(3).enumerate().map(|(i, three)| {
        let cells = three.iter().map(|(page, name, value, detail)| {
            opens(col().key(*name).grow(1.0).flex_basis(0.0).min_w(0.0).py(12.0), *page, name, value)
                .child(caption("title", (*name).into()))
                .child(text(value.clone()).key("value").font(skin.display(22.0, 500.0)).color(skin.text).a11y_hidden())
                .child(caption("detail", detail.clone()))
        });
        card(skin, row().key(format!("readings{i}")).w_full().items_stretch().children(cells))
    });
    col().key("overview").w_full().child(cpu.pb(18.0)).children(rows).child(processes(ui, skin, s, 8))
}

pub fn overview(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    if skin.plastic.is_some() {
        return calm(ui, skin, s);
    }
    let tiles: Vec<Page> = Page::METRICS.into_iter().filter(|p| p.present(s) && *p != Page::Battery).collect();
    let gap = if skin.framed() { 14.0 } else { skin.gap() };
    // The mocks' order: what is worth comparing stands side by side.
    let order = [Page::Cpu, Page::Memory, Page::Gpu, Page::Sensors, Page::Network, Page::Disk];
    let rows = order.chunks(2).enumerate().map(|(i, two)| {
        halves(format!("tiles{i}"), gap, two.iter().filter(|p| tiles.contains(p)).map(|&page| tile(ui, skin, page, s)).collect())
    });
    col().key("overview").w_full().gap(if skin.classic_look() { 6.0 } else { skin.gap() }).children(rows).child(processes(ui, skin, s, 8))
}

/// A metric at a glance. Pressing it opens its page.
fn tile(ui: &Ui, skin: &Skin, page: Page, s: &Snapshot) -> El {
    let (value, about) = glance(page, s);
    let name = page.name();
    let chart = if page == Page::Memory {
        let legend = ["App", "Wired", "Compressed"].iter().zip(skin.series).map(|(name, color)| {
            row().key(*name).center_y().gap(5.0).child(swatch(skin, color)).child(text(*name).key("name").font(skin.small()).color(skin.dim))
        });
        col().key("made-of").w_full().gap(9.0).child(meter(skin, "parts", memory_parts(skin, s))).child(row().key("legend").gap(14.0).children(legend))
    } else {
        graph(ui, skin, page.name(), series(page), Fit::Tile)
    };
    let act = move |ui: &mut Ui, _: &mut Tx| ui.go(page);
    let described = format!("{name}: {value}, {}", about.iter().filter(|w| !w.is_empty()).cloned().collect::<Vec<_>>().join(", "));
    let frame = col().key(format!("{name}-tile")).role("button").label(described).focusable(true).on_press(act).w_full();
    if skin.framed() {
        let title = text(name).key("title").font(skin.strong()).color(skin.text);
        let chart = if page == Page::Memory { chart.pt(7.0).h(52.0) } else { chart.h(52.0) };
        let frame = frame.gap(8.0).child(figure(skin, 24.0, &value, about)).child(chart);
        return super::platinum::group_box(skin, Some(title), frame);
    }
    let title = row()
        .key("title")
        .center_y()
        .gap(4.0)
        .child(icons::symbol(page.symbol(), 12.0, skin.dim))
        .child(text(name).key("name").font(skin.font(12.0, 600.0)).color(skin.dim));
    let words = col().key("words").w_full().px(14.0).pt(11.0).gap(2.0).child(title).child(figure(skin, 28.0, &value, about));
    let chart = if page == Page::Memory { chart.px(14.0).pb(13.0) } else { chart.h(62.0) };
    // The graph runs out to the card's own edges, so the card clips it.
    card(skin, frame.h(142.0).justify_between().clip_rounded(skin.corner()).hover(skin.hover).child(words).child(chart))
}

/// A metric's own page.
pub fn metric(ui: &Ui, skin: &Skin, page: Page, frame: &Frame, s: &Snapshot) -> El {
    let mut body = vec![hero(ui, skin, page, s)];
    let mut fact = |title: &'static str, extra: Vec<El>, list: Vec<(&str, String)>| {
        let mut inside = extra;
        if !list.is_empty() {
            inside.push(facts(skin, list.into_iter().map(|(name, value)| (name.to_owned(), value)).collect()));
        }
        body.push(section(skin, "details", title, String::new(), inside));
    };
    // What Aqua says beside its graph needs no saying twice.
    let aqua = skin.aqua_look();
    match page {
        Page::Gpu | Page::Memory if aqua => {}
        Page::Cpu => fact("Cores", vec![cores(skin, s.cores(), if skin.framed() { 46.0 } else { 52.0 })], vec![]),
        Page::Gpu => fact("Details", vec![], vec![
            ("Clock", if s.gpu_usage == 0.0 { "Off".into() } else { ghz(s.gpu_mhz) }),
            ("Temperature", degrees(s.gpu_temp)),
            ("Memory in use", memory(s.gpu_memory)),
            ("Power", watts(s.gpu_watts)),
        ]),
        Page::Memory => {
            let parts = [("App", s.memory_app), ("Wired", s.memory_wired), ("Compressed", s.memory_compressed)];
            let legend = parts.iter().zip(skin.series).map(|(&(name, bytes), color)| {
                el().key(name).grow(1.0).flex_basis(0.0).min_w(0.0).child(keyed(skin, "part", Some(color), name, memory(bytes)))
            });
            fact("What it holds", vec![meter(skin, "parts", memory_parts(skin, s)), row().key("legend").w_full().gap(32.0).children(legend)], vec![
                ("Cached files", memory(s.memory_cached)),
                ("Swap used", memory(s.swap_used)),
            ]);
        }
        Page::Sensors => {
            let mut list: Vec<(String, String)> = if aqua && s.temps().is_empty() {
                vec![]
            } else {
                s.temperatures().into_iter().map(|(name, v)| (name.to_owned(), degrees(v))).collect()
            };
            let names = ["Fan 1", "Fan 2", "Fan 3", "Fan 4", "Fan 5", "Fan 6", "Fan 7", "Fan 8"];
            let many = s.fans().len() > 1;
            if !aqua || many {
                for (&speed, name) in s.fans().iter().zip(names) {
                    list.push((if many { name } else { "Fan" }.to_owned(), if speed < 1.0 { "Off".into() } else { rpm(speed) }));
                }
            }
            if !list.is_empty() {
                let title = match (aqua, s.temps().is_empty(), many) {
                    (true, true, _) => "Fans",
                    (true, false, false) => "Temperatures",
                    _ => "Temperatures and fans",
                };
                body.push(section(skin, "details", title, String::new(), vec![facts(skin, list)]));
            }
            let mut list = vec![("Whole Mac", watts(s.system_watts)), ("GPU", watts(s.gpu_watts))];
            if known(s.cpu_watts).is_some() {
                list.insert(1, ("CPU", watts(s.cpu_watts)));
            }
            let trend = graph(ui, skin, "power-graph", &[Series::Power], Fit::Page);
            let foot = minutes_foot(skin, span_secs(ui));
            let list = facts(skin, list.into_iter().map(|(name, value)| (name.to_owned(), value)).collect());
            body.push(section(skin, "power", "Power", String::new(), vec![framed(skin, 60.0, trend, bounds(ui, &[Series::Power]), Series::Power, foot), list]));
        }
        Page::Network => {
            if let Some(list) = interfaces(skin, s.interfaces()) {
                body.push(list);
            }
        }
        Page::Disk => {
            let used = 1.0 - s.disk_free as f32 / s.disk_total.max(1) as f32;
            let mut list = vec![("Used", storage(s.disk_total.saturating_sub(s.disk_free))), ("Available", storage(s.disk_free))];
            if aqua {
                list.clear();
            }
            fact("Space", vec![meter(skin, "space", vec![(used, skin.series[0])])], list);
        }
        Page::Battery => fact("Details", vec![], vec![
            ("Power", watts(s.battery_watts.abs())),
            ("Health", percent(s.battery_health)),
            ("Cycles", s.battery_cycles.to_string()),
        ]),
        _ => {}
    }
    if !series(page).is_empty() {
        body.push(day(ui, skin, page, frame));
    }
    if page == Page::Network
        && let Some(list) = apps(ui, skin, frame)
    {
        body.push(list);
    }
    // Aqua's overview has the whole list.
    if matches!(page, Page::Cpu | Page::Memory) && !skin.aqua_look() {
        body.push(processes(ui, skin, s, 12));
    }
    if page == Page::Network
        && let Some(list) = traffic_processes(skin, "network-processes", ["Down", "Up"], s.top_network(), |t| [per_second(t.net_down), per_second(t.net_up)])
    {
        body.push(list);
    }
    if page == Page::Disk
        && let Some(list) = traffic_processes(skin, "disk-processes", ["Read", "Write"], s.top_disk(), |t| [per_second(t.disk_read), per_second(t.disk_write)])
    {
        body.push(list);
    }
    col().key(page.name()).w_full().gap(if skin.classic_look() { 6.0 } else { skin.gap() }).children(body)
}

fn span_secs(ui: &Ui) -> u32 { (HISTORY - 1) as u32 * ui.config.interval_secs }

/// The bottom and top of a live graph's scale.
fn bounds(ui: &Ui, series: &[Series]) -> (f32, f32) {
    let shown = ui.frame.iter().flat_map(|f| series.iter().flat_map(|&s| f.line(s, HISTORY)));
    scale(series, shown)
}

/// The reading large, and its last minutes.
fn hero(ui: &Ui, skin: &Skin, page: Page, s: &Snapshot) -> El {
    let (value, [a, mut b]) = glance(page, s);
    if page == Page::Cpu {
        b = format!("{b} · Load {}", s.load.map(|v| format!("{v:.1}")).join(" "));
    }
    let said = figure(skin, if skin.framed() { 24.0 } else { 34.0 }, &value, [a, b]);
    let plotted = series(page);
    let picture = if plotted.is_empty() {
        meter(skin, "charge", vec![(known(s.battery_percent).unwrap_or(0.0) / 100.0, skin.series[2])])
    } else {
        framed(skin, 116.0, graph(ui, skin, "live-graph", plotted, Fit::Page), bounds(ui, plotted), plotted[0], minutes_foot(skin, span_secs(ui)))
    };
    if skin.aqua_look() {
        return section(skin, "now", "Activity", String::new(), vec![aqua_pages::hero(skin, page, s, picture)]);
    }
    // Two lines need telling apart.
    let names: &[&str] = match page {
        Page::Network => &["Down", "Up"],
        Page::Disk => &["Read", "Written"],
        _ => &[],
    };
    let legend = names.iter().zip(skin.plotted()).map(|(name, color)| {
        row().key(*name).center_y().gap(5.0).child(swatch(skin, color)).child(text(*name).key("words").font(skin.small()).color(skin.dim))
    });
    let head = row().key("head-line").w_full().items_end().gap(14.0).child(el().key("said").grow(1.0).flex_basis(0.0).min_w(0.0).child(said)).children(legend);
    let body = vec![head, picture];
    if skin.framed() { section(skin, "now", page.name(), String::new(), body) } else { section(skin, "now", "", String::new(), body) }
}

/// The saved history of a page's metric. Its heading tells the peak, or the minute under the pointer.
fn day(ui: &Ui, skin: &Skin, page: Page, frame: &Frame) -> El {
    let (plotted, length) = (series(page), ui.config.history_hours);
    let end = minute_of(std::time::SystemTime::now());
    let points = points(&frame.day, end, length, plotted[0]);
    let read = |m: &Minute| plotted.iter().map(|&s| s.words(m.read(s))).collect::<Vec<_>>().join(", ");
    let picked = ui.day_back.and_then(|back| points.len().checked_sub(back + 1)).and_then(|at| points[at]);
    let peak = points.iter().flatten().filter(|m| m.read(plotted[0]).is_finite()).max_by(|a, b| a.read(plotted[0]).total_cmp(&b.read(plotted[0])));
    let words = match ui.day_back.and_then(|back| points.len().checked_sub(back + 1)) {
        Some(_) => picked.map_or("Nothing was recorded then".into(), |m| {
            let who = m.busiest.iter().filter(|_| page == Page::Cpu).map(|name| format!(" · {name}")).collect::<String>();
            format!("{} · {}{who}", short_time(time_of(m.at)), read(m))
        }),
        None => peak.map_or("Nothing recorded yet".into(), |m| format!("Peak {} at {}", plotted[0].words(m.read(plotted[0])), short_time(time_of(m.at)))),
    };
    let shown = points.iter().flatten().flat_map(|m| plotted.iter().map(|&s| m.read(s)));
    let bounds = scale(plotted, shown);
    let title = format!("Last {}", hours(length));
    let graph = day_graph(ui, skin, plotted, &points, format!("{}, {}", page.name(), title.to_lowercase()));
    let mut body = vec![framed(skin, 56.0, graph, bounds, plotted[0], hours_foot(skin, end, length))];
    // The line stays while the pointer moves, so the page below keeps still.
    if page == Page::Network && points.iter().flatten().any(|m| !m.apps.is_empty()) {
        let told = if ui.day_back.is_some() { picked } else { peak.copied() };
        body.push(minute_apps_line(skin, told.map_or(&[], |m| &m.apps)));
    }
    section(skin, "day", &title, words, body)
}

/// The three busiest apps of one minute, on one line.
fn minute_apps_line(skin: &Skin, apps: &[AppRate]) -> El {
    let told = apps.iter().take(3).map(|app| match (app.down >= 500.0, app.up >= 500.0) {
        (true, false) => format!("{} ↓ {}", app.name, per_second(app.down)),
        (false, true) => format!("{} ↑ {}", app.name, per_second(app.up)),
        _ => format!("{} ↓ {} ↑ {}", app.name, per_second(app.down), per_second(app.up)),
    });
    let words = if apps.is_empty() { "No app traffic recorded".into() } else { told.collect::<Vec<_>>().join(" · ") };
    text(words).key("minute-apps").w_full().truncate().font(skin.small()).color(skin.dim)
}

/// A small disclosure triangle pointing right when closed and down when open.
pub fn disclosure(open: bool, color: Color) -> El {
    let points = if open {
        vec![[1.0, 2.5], [8.0, 2.5], [4.5, 7.5]]
    } else {
        vec![[2.0, 1.0], [7.0, 4.5], [2.0, 8.0]]
    };
    el().key("arrow").size(9.0, 9.0).a11y_hidden().shape(Shape::new().fill(points, color))
}

/// When a server was first and last seen, without repeating the same minute or day prefix.
pub fn seen_range(first: u64, last: u64) -> Option<String> {
    match (first, last) {
        (0, 0) => None,
        (t, 0) | (0, t) => Some(short_time(time_of(t))),
        (a, b) => {
            let (start, end) = (short_time(time_of(a)), short_time(time_of(b)));
            if start == end {
                return Some(start);
            }
            let end = match (start.split_once(", "), end.split_once(", ")) {
                (Some((d1, _)), Some((d2, t2))) if d1 == d2 => t2,
                _ => end.as_str(),
            };
            Some(format!("{start} – {end}"))
        }
    }
}

/// Protocol and time range under a server's address.
pub fn server_meta(server: &ServerSummary) -> String {
    let proto = server.protocol.to_ascii_uppercase();
    match (proto.is_empty(), seen_range(server.first, server.last)) {
        (false, Some(seen)) => format!("{proto} · {seen}"),
        (false, None) => proto,
        (true, Some(seen)) => seen,
        (true, None) => String::new(),
    }
}

/// Count of hidden items past a list's cut.
pub fn more_count(rest: usize, one: &str, many: &str) -> String {
    if rest == 1 { format!("and 1 more {one}") } else { format!("and {rest} more {many}") }
}

/// Period selector for the Network page's Apps section.
fn period_picker(ui: &Ui, skin: &Skin) -> Option<El> {
    let history = ui.config.history_hours;
    let periods = Period::available(history);
    if periods.len() <= 1 {
        return None;
    }
    let chosen = ui.connections_period.clamp(history);
    if skin.aqua_look() {
        let names: Vec<&'static str> = periods.iter().map(|p| p.label()).collect();
        let at = periods.iter().position(|&p| p == chosen).unwrap_or(0);
        return Some(aqua::segments(skin, "period", "Period", &names, at, move |ui, at, _| {
            ui.set_connections_period(periods[at]);
        }));
    }
    let group = periods.into_iter().fold(choices(skin, "period", "Period"), |group, period| {
        let on = period == chosen;
        group.child(
            choice(skin, period.label(), period.label(), on, move |ui: &mut Ui, _: &mut Tx| {
                ui.set_connections_period(period);
            })
            .label(period.describe(history)),
        )
    });
    Some(group)
}

/// Safe element key for an app name.
pub fn app_key(name: &str) -> String {
    format!("app-{}", name.replace('/', "-"))
}

/// Which apps used the network over the chosen period, and which servers each contacted.
fn apps(ui: &Ui, skin: &Skin, frame: &Frame) -> Option<El> {
    let rows = frame.connections.as_ref()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let since = ui.connections_period.since(now, ui.config.history_hours);
    let list = summarize(rows, since);
    let picker = period_picker(ui, skin);
    if skin.aqua_look() {
        return Some(aqua_pages::apps(ui, skin, &list, picker, MAX_APPS, MAX_SERVERS));
    }
    if skin.classic_look() {
        return Some(classic_apps(ui, skin, &list, picker));
    }
    const SERVERS: f32 = 84.0;
    const BYTES: f32 = 84.0;
    let calm = skin.plastic.is_some();
    let pad = if calm { 0.0 } else { 6.0 };
    let head = row()
        .key("head")
        .w_full()
        .px(pad)
        .center_y()
        .gap(12.0)
        .child(text("Apps").key("title").font(skin.strong()).color(skin.text))
        .child(el().key("space").grow(1.0))
        .children(picker);
    let body = if list.is_empty() {
        vec![note(skin, "empty", "No connections recorded in this period.").px(pad)]
    } else {
        let col_head = |key: &'static str, words: &'static str, wide: f32| {
            let cell = row().key(key).child(text(words).key("words").font(skin.small()).color(skin.dim));
            if wide > 0.0 { cell.w(wide).justify_end() } else { cell.grow(1.0).flex_basis(0.0).min_w(0.0) }
        };
        let header = row()
            .key("cols")
            .w_full()
            .h(20.0)
            .px(pad)
            .center_y()
            .gap(12.0)
            .border_sides([0.0, 0.0, 0.5, 0.0], skin.hairline)
            .child(col_head("app", "App", 0.0))
            .child(col_head("servers", "Servers", SERVERS))
            .child(col_head("down", "Down", BYTES))
            .child(col_head("up", "Up", BYTES));
        let mut items = vec![header];
        for app in list.iter().take(MAX_APPS) {
            let open = ui.open_apps.contains(&app.name);
            let name = app.name.clone();
            let servers_text = app.server_words();
            let (down, up) = (traffic(app.down), traffic(app.up));
            let label = format!("{}, {servers_text}, {down} down, {up} up", app.name);
            let app_row = row()
                .key(app_key(&app.name))
                .role("button")
                .label(label)
                .checked(open)
                .focusable(true)
                .w_full()
                .h(26.0)
                .px(pad)
                .center_y()
                .gap(12.0)
                .radius(if calm { 0.0 } else { 5.0 })
                .hover(skin.hover)
                .on_press(move |ui: &mut Ui, _: &mut Tx| ui.toggle_app(name.clone()))
                .child(
                    row()
                        .key("name")
                        .grow(1.0)
                        .flex_basis(0.0)
                        .min_w(0.0)
                        .center_y()
                        .gap(7.0)
                        .child(disclosure(open, skin.dim))
                        .child(text(app.name.clone()).key("words").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(if open { skin.strong() } else { skin.body() }).color(skin.text).a11y_hidden()),
                )
                .child(row().key("servers").w(SERVERS).justify_end().child(text(servers_text).key("words").font(skin.small()).color(skin.dim).a11y_hidden()))
                .child(row().key("down").w(BYTES).justify_end().child(text(down).key("words").font(skin.body()).color(skin.text).a11y_hidden()))
                .child(row().key("up").w(BYTES).justify_end().child(text(up).key("words").font(skin.body()).color(skin.text).a11y_hidden()));
            items.push(app_row);
            if open {
                items.push(native_servers(skin, app, pad, BYTES, calm));
            }
        }
        if list.len() > MAX_APPS {
            items.push(note(skin, "more-apps", more_count(list.len() - MAX_APPS, "app", "apps")).px(pad).pt(4.0));
        }
        vec![col().key("list").role("table").label("Apps").w_full().children(items)]
    };
    let block = col().key("apps").role("group").label("Apps").w_full().gap(8.0);
    Some(card(skin, block.px(if calm { 0.0 } else { 10.0 }).pt(12.0).pb(14.0)).child(head).children(body))
}

fn native_servers(skin: &Skin, app: &AppSummary, pad: f32, bytes_w: f32, calm: bool) -> El {
    let mut rows = Vec::new();
    for (j, server) in app.servers.iter().take(MAX_SERVERS).enumerate() {
        let addr = server.address();
        let meta = server_meta(server);
        let (down, up) = (traffic(server.down), traffic(server.up));
        let left = col()
            .key("server")
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .gap(1.0)
            .child(text(addr.clone()).key("addr").truncate().font(skin.body()).color(skin.text))
            .children((!meta.is_empty()).then(|| text(meta.clone()).key("meta").truncate().font(skin.small()).color(skin.dim)));
        let server_row = row()
            .key(format!("srv{j}"))
            .role("row")
            .label(format!("{addr}, {meta}, {down} down, {up} up"))
            .w_full()
            .py(4.0)
            .items_start()
            .gap(12.0)
            .border_sides([if j > 0 { 0.5 } else { 0.0 }, 0.0, 0.0, 0.0], skin.hairline)
            .child(left)
            .child(row().key("down").w(bytes_w).justify_end().child(text(down).key("words").font(skin.body()).color(skin.text)))
            .child(row().key("up").w(bytes_w).justify_end().child(text(up).key("words").font(skin.body()).color(skin.text)));
        rows.push(server_row);
    }
    if app.servers.len() > MAX_SERVERS {
        rows.push(note(skin, "more-servers", format!("and {} more", app.servers.len() - MAX_SERVERS)).pt(2.0));
    }
    let block = col()
        .key(format!("{}-servers", app_key(&app.name)))
        .w_full()
        .pl(pad + 16.0)
        .pr(pad)
        .py(4.0)
        .mb(4.0)
        .children(rows);
    if calm {
        block.border_sides([0.0, 0.0, 0.5, 0.0], skin.hairline)
    } else {
        block.radius(6.0).fill(skin.track.alpha(skin.track.a * 0.45))
    }
}

/// Classic (Mac OS 8 Platinum) Apps section: period buttons above a sunken list with disclosure triangles.
fn classic_apps(ui: &Ui, skin: &Skin, list: &[AppSummary], picker: Option<El>) -> El {
    const SERVERS: f32 = 84.0;
    const BYTES: f32 = 84.0;
    const PAD: f32 = 7.0;
    let mut body = Vec::new();
    if let Some(picker) = picker {
        body.push(row().key("bar").w_full().justify_end().child(picker));
    }
    if list.is_empty() {
        body.push(note(skin, "empty", "No connections recorded in this period."));
    } else {
        let head = |name: &'static str, right: bool| {
            let cell = row().key(name).h_full().px(PAD).center_y().child(text(name).key("words").font(skin.small()).color(skin.text));
            let cell = if right { cell.justify_end() } else { cell };
            cell.fill(hex(0xdddddd)).shape_with(|[w, h], _| {
                super::platinum::bevel(Shape::new(), [0.0, 0.0, w - 1.0, h], Color::WHITE, hex(0xaaaaaa)).rect([w - 1.0, 0.0, 1.0, h], Color::BLACK)
            })
        };
        let header = row()
            .key("head")
            .w_full()
            .h(18.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], Color::BLACK)
            .child(head("Name", false).grow(1.0).flex_basis(0.0).min_w(0.0))
            .child(head("Servers", true).w(SERVERS))
            .child(head("Down", true).w(BYTES))
            .child(head("Up", true).w(BYTES));
        let mut rows = vec![header];
        for app in list.iter().take(MAX_APPS) {
            let open = ui.open_apps.contains(&app.name);
            let name = app.name.clone();
            let servers_text = app.server_words();
            let (down, up) = (traffic(app.down), traffic(app.up));
            let label = format!("{}, {servers_text}, {down} down, {up} up", app.name);
            let app_row = row()
                .key(app_key(&app.name))
                .role("button")
                .label(label)
                .checked(open)
                .focusable(true)
                .w_full()
                .h(20.0)
                .center_y()
                .press_fill(skin.accent)
                .press_color(Color::WHITE)
                .on_press(move |ui: &mut Ui, _: &mut Tx| ui.toggle_app(name.clone()))
                .child(
                    row()
                        .key("name")
                        .grow(1.0)
                        .flex_basis(0.0)
                        .min_w(0.0)
                        .px(PAD)
                        .center_y()
                        .gap(6.0)
                        .child(disclosure(open, Color::BLACK))
                        .child(text(app.name.clone()).key("words").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.text).a11y_hidden()),
                )
                .child(row().key("servers").w(SERVERS).px(PAD).justify_end().child(text(servers_text).key("words").font(skin.small()).color(skin.dim).a11y_hidden()))
                .child(row().key("down").w(BYTES).px(PAD).justify_end().child(text(down).key("words").font(skin.body()).color(skin.text).a11y_hidden()))
                .child(row().key("up").w(BYTES).px(PAD).justify_end().child(text(up).key("words").font(skin.body()).color(skin.text).a11y_hidden()));
            rows.push(app_row);
            if open {
                let mut sub = Vec::new();
                for (j, server) in app.servers.iter().take(MAX_SERVERS).enumerate() {
                    let addr = server.address();
                    let meta = server_meta(server);
                    let (s_down, s_up) = (traffic(server.down), traffic(server.up));
                    let left = col()
                        .key("server")
                        .grow(1.0)
                        .flex_basis(0.0)
                        .min_w(0.0)
                        .pl(22.0)
                        .pr(PAD)
                        .gap(1.0)
                        .child(text(addr.clone()).key("addr").truncate().font(skin.body()).color(skin.text))
                        .children((!meta.is_empty()).then(|| text(meta.clone()).key("meta").truncate().font(skin.small()).color(skin.dim)));
                    sub.push(
                        row()
                            .key(format!("srv{j}"))
                            .role("row")
                            .label(format!("{addr}, {meta}, {s_down} down, {s_up} up"))
                            .w_full()
                            .py(3.0)
                            .items_start()
                            .border_sides([if j > 0 { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0], hex(0xdddddd))
                            .child(left)
                            .child(row().key("down").w(BYTES).px(PAD).justify_end().child(text(s_down).key("words").font(skin.body()).color(skin.text)))
                            .child(row().key("up").w(BYTES).px(PAD).justify_end().child(text(s_up).key("words").font(skin.body()).color(skin.text))),
                    );
                }
                if app.servers.len() > MAX_SERVERS {
                    sub.push(
                        row()
                            .key("more-servers")
                            .w_full()
                            .pl(22.0)
                            .pr(PAD)
                            .py(3.0)
                            .child(note(skin, "words", format!("and {} more", app.servers.len() - MAX_SERVERS))),
                    );
                }
                rows.push(
                    col()
                        .key(format!("{}-servers", app_key(&app.name)))
                        .w_full()
                        .fill(hex(0xf2f2f2))
                        .border_sides([1.0, 0.0, 1.0, 0.0], hex(0xcccccc))
                        .children(sub),
                );
            }
        }
        if list.len() > MAX_APPS {
            rows.push(
                row()
                    .key("more-apps")
                    .w_full()
                    .px(PAD)
                    .py(3.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], hex(0xdddddd))
                    .child(note(skin, "words", more_count(list.len() - MAX_APPS, "app", "apps"))),
            );
        }
        body.push(sunken(col().key("list").role("table").label("Apps").w_full().children(rows)));
    }
    let title = text("Apps").key("title").font(skin.strong()).color(skin.text);
    group_box(skin, Some(title), col().key("apps").role("group").label("Apps").w_full().gap(8.0).children(body))
}

/// An interface's first two addresses, and how many more it has. IPv6 gives one a dozen.
fn addresses(iface: &crate::engine::Interface) -> String {
    let shown = iface.addresses.iter().take(2).cloned().collect::<Vec<_>>().join(", ");
    match iface.addresses.len().saturating_sub(2) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// Network interfaces with their addresses and traffic rates.
fn interfaces(skin: &Skin, list: &[Interface]) -> Option<El> {
    if list.is_empty() {
        return None;
    }
    const RATE: f32 = 96.0;
    if skin.aqua_look() {
        let columns = [("Interface", 84.0, false), ("Address", 0.0, false), ("Down", RATE, true), ("Up", RATE, true)];
        let rows = list
            .iter()
            .map(|iface| {
                let (addrs, ink) = if iface.addresses.is_empty() { ("–".into(), skin.dim) } else { (addresses(iface), skin.text) };
                vec![(iface.name.clone(), skin.text), (addrs, ink), (per_second(iface.down), skin.text), (per_second(iface.up), skin.text)]
            })
            .collect();
        return Some(aqua_pages::titled(skin, "interfaces", "Interfaces", vec![aqua_pages::grid(skin, "list", "Interfaces", &columns, rows)]));
    }
    let rule = if skin.classic_look() { Color::BLACK } else { skin.hairline };
    let head = |key: &'static str, words: &'static str, wide: f32| {
        let cell = row().key(key).child(text(words).key("words").font(skin.small()).color(skin.dim));
        if wide > 0.0 { cell.w(wide).justify_end() } else { cell.grow(1.0).flex_basis(0.0).min_w(0.0) }
    };
    let header = row()
        .key("head")
        .w_full()
        .h(20.0)
        .center_y()
        .gap(12.0)
        .border_sides([0.0, 0.0, if skin.classic_look() { 1.0 } else { 0.5 }, 0.0], rule)
        .child(head("name", "Interface", 64.0).justify_start())
        .child(head("address", "Address", 0.0))
        .child(head("down", "Down", RATE))
        .child(head("up", "Up", RATE));
    let lines = list.iter().enumerate().map(|(i, iface)| {
        let addrs = if iface.addresses.is_empty() { "–".into() } else { addresses(iface) };
        let (down, up) = (per_second(iface.down), per_second(iface.up));
        row()
            .key(format!("iface{i}"))
            .role("row")
            .label(format!("{}, {addrs}, {down} down, {up} up", iface.name))
            .w_full()
            .h(22.0)
            .center_y()
            .gap(12.0)
            .child(text(iface.name.clone()).key("name").w(64.0).truncate().font(if skin.classic_look() { skin.body() } else { skin.strong() }).color(skin.text))
            .child(text(addrs).key("address").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.dim))
            .child(row().key("down").w(RATE).justify_end().child(text(down).key("words").font(skin.body()).color(skin.text)))
            .child(row().key("up").w(RATE).justify_end().child(text(up).key("words").font(skin.body()).color(skin.text)))
    });
    let table = col().key("list").role("table").label("Interfaces").w_full().child(header).children(lines);
    Some(section(skin, "interfaces", "Interfaces", String::new(), vec![table]))
}

/// The busiest processes for a two-rate metric such as disk or network.
fn traffic_processes(skin: &Skin, key: &'static str, cols: [&'static str; 2], tasks: &[Task], read: fn(&Task) -> [String; 2]) -> Option<El> {
    if tasks.is_empty() {
        return None;
    }
    let tasks = &tasks[..tasks.len().min(12)];
    if skin.aqua_look() {
        return Some(aqua_pages::tasks(skin, key, cols, tasks, read));
    }
    const WIDE: f32 = 104.0;
    let old = skin.classic_look();
    let calm = skin.plastic.is_some();
    let pad = if calm { 0.0 } else if old { 7.0 } else { 14.0 };
    let head = |name: &'static str, right: bool| {
        let cell = row().key(name).h_full().px(pad).center_y().child(text(name).key("words").font(skin.small()).color(if old { skin.text } else { skin.dim }));
        let cell = if right { cell.justify_end() } else { cell };
        if !old {
            return cell;
        }
        cell.fill(hex(0xdddddd)).shape_with(|[w, h], _| {
            super::platinum::bevel(rune::Shape::new(), [0.0, 0.0, w - 1.0, h], Color::WHITE, hex(0xaaaaaa)).rect([w - 1.0, 0.0, 1.0, h], Color::BLACK)
        })
    };
    let header = row()
        .key("head")
        .w_full()
        .h(if old { 18.0 } else { 28.0 })
        .border_sides([0.0, 0.0, if old { 1.0 } else { 0.5 }, 0.0], if old { Color::BLACK } else { skin.hairline })
        .child(head(if old { "Name" } else { "Busiest processes" }, false).grow(1.0).flex_basis(0.0).min_w(0.0))
        .child(head(cols[0], true).w(WIDE))
        .child(head(cols[1], true).w(WIDE));
    let number = |key: &'static str, words: String| {
        row().key(key).w(WIDE).px(pad).justify_end().child(text(words).key("words").font(skin.body()).color(skin.text))
    };
    let lines = tasks.iter().enumerate().map(|(i, task)| {
        let [a, b] = read(task);
        row()
            .key(format!("task{i}"))
            .role("row")
            .label(format!("{}, {a}, {b}", task.name()))
            .w_full()
            .h(if old { 18.0 } else { 26.0 })
            .center_y()
            .fill(if !old && !calm && i % 2 == 1 { skin.track.alpha(skin.track.a * 0.35) } else { Color::TRANSPARENT })
            .child(process_name(skin, task).pl(pad))
            .child(number("a", a))
            .child(number("b", b))
    });
    let table = col().key(key).role("table").label("Busiest processes").w_full().child(header).children(lines);
    Some(wrap_table(skin, table))
}

fn wrap_table(skin: &Skin, table: El) -> El {
    if skin.plastic.is_some() {
        return card(skin, table);
    }
    if skin.classic_look() {
        el().key("table-well").w_full().mt(6.0).child(sunken(table))
    } else {
        card(skin, table.clip_rounded(skin.corner()))
    }
}

/// The busiest processes. A press on a column's name sorts by it.
pub fn processes(ui: &Ui, skin: &Skin, s: &Snapshot, most: usize) -> El {
    let by_memory = ui.by_memory;
    let tasks = if by_memory { s.top_memory() } else { s.top_cpu() };
    let tasks = &tasks[..tasks.len().min(most)];
    let old = skin.classic_look();
    let calm = skin.plastic.is_some();
    let (cpu, memory_wide, pad) = (90.0, 100.0, if calm { 0.0 } else if old { 7.0 } else { 14.0 });
    let head = |key: &'static str, sorts: Option<bool>| {
        let on = sorts == Some(by_memory);
        let words = text(key).key("words").font(if on && !old { skin.font(11.0, 600.0) } else { skin.small() }).color(if old || on { skin.text } else { skin.dim });
        let cell = row().key(key).h_full().px(pad).center_y().child(words);
        let cell = match sorts {
            Some(to) => cell.justify_end().role("button").label(format!("Sort by {key}")).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.by_memory = to),
            None => cell,
        };
        if !old {
            return cell;
        }
        cell.fill(if on { hex(0xbbbbbb) } else { hex(0xdddddd) }).press_fill(hex(0x999999)).shape_with(|[w, h], _| {
            super::platinum::bevel(rune::Shape::new(), [0.0, 0.0, w - 1.0, h], Color::WHITE, hex(0xaaaaaa)).rect([w - 1.0, 0.0, 1.0, h], Color::BLACK)
        })
    };
    let header = row()
        .key("head")
        .w_full()
        .h(if old { 18.0 } else { 28.0 })
        .border_sides([0.0, 0.0, if skin.classic_look() { 1.0 } else { 0.5 }, 0.0], if skin.classic_look() { Color::BLACK } else { skin.hairline })
        .child(head(if old { "Name" } else { "Busiest processes" }, None).grow(1.0).flex_basis(0.0).min_w(0.0))
        .child(head("CPU", Some(false)).w(cpu))
        .child(head("Memory", Some(true)).w(memory_wide));
    let number = |key: &'static str, words: String, wide: f32, on: bool| {
        let ink = if on || old { skin.text } else { skin.dim };
        row().key(key).w(wide).px(pad).justify_end().child(text(words).key("words").font(skin.body()).color(ink))
    };
    let lines = tasks.iter().enumerate().map(|(i, task)| {
        row()
            .key(format!("task{i}"))
            .role("row")
            .label(format!("{}, {}, {}", task.name(), by_cpu(task), memory(task.memory)))
            .w_full()
            .h(if old { 18.0 } else { 26.0 })
            .center_y()
            .fill(if !old && !calm && i % 2 == 1 { skin.track.alpha(skin.track.a * 0.35) } else { Color::TRANSPARENT })
            .child(process_name(skin, task).pl(pad))
            .child(number("cpu", by_cpu(task), cpu, !by_memory))
            .child(number("memory", memory(task.memory), memory_wide, by_memory))
    });
    let table = col().key("processes").role("table").label("Busiest processes").w_full().child(header).children(lines);
    wrap_table(skin, table)
}

/// A process by its icon and name. Mac OS 8's lists had no room for a modern icon.
pub fn process_name(skin: &Skin, task: &Task) -> El {
    row()
        .key("name")
        .grow(1.0)
        .flex_basis(0.0)
        .min_w(0.0)
        .center_y()
        .gap(7.0)
        .children((!skin.classic_look()).then(|| icons::process(task, false)))
        .child(text(task.name()).key("words").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.text))
}

pub fn by_cpu(task: &Task) -> String { format!("{:.1}%", task.cpu) }

pub fn waiting(skin: &Skin) -> El {
    text("Taking the first reading…").key("waiting").font(skin.body()).color(skin.dim)
}
