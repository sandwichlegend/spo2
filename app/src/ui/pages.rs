//! The overview and a page per metric: what each says about a sample.

use std::time::{SystemTime, UNIX_EPOCH};

use rune::{Color, El, Shape, Tx, col, el, row, text};

use super::charts::{Fit, cores, day_graph, framed, graph, hours_foot, minutes_foot};
use super::parts::{card, choice, choices, meter, note, pair, section};
use super::platinum::{at_once, group_box, list_head, sunken};
use super::skin::{Skin, hex};
use super::memory::page as memory_page;
use super::{Page, Ui, aqua, aqua_lcd, aqua_pages, instrument, platinum_pages};
use crate::config::Theme;
use crate::connections::{AppSummary, Period, ServerSummary, summarize, traffic};
use crate::engine::{Interface, Snapshot, Task, known};
use crate::frame::{
    Frame, HISTORY, Series, degrees, duration, ghz, hours, memory, memory_percent, per_second, percent, rpm, scale, storage, uptime, watts,
};
use crate::history::{AppRate, Minute, minute_of, points, time_of};
use crate::times::short_time;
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
        // The share of time it was on, not of what it can do. Watts show how hard it worked.
        Page::Gpu => (format!("{} active", percent(s.gpu_usage)), [
            known(s.gpu_watts).map_or(String::new(), watts),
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

pub fn pressure(s: &Snapshot) -> &'static str {
    match s.memory_pressure {
        4 => "Critical",
        2 => "High",
        _ => "Normal",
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

/// What fills the memory, as shares of all of it.
pub(crate) fn memory_parts(skin: &Skin, s: &Snapshot) -> Vec<(f32, Color)> {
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

/// A metric's own page.
pub fn metric(ui: &Ui, skin: &Skin, page: Page, frame: &Frame, s: &Snapshot) -> El {
    if page == Page::Memory && s.memory_total > 0 {
        return memory_page(ui, skin, frame, s);
    }
    let remote = ui.viewed.is_some();
    let top = match skin.theme {
        Theme::Instrument => instrument::metric_display(ui, skin, page, s),
        Theme::Aqua => aqua_lcd::metric(ui, skin, page, s, aqua_pages::page_width(ui)),
        Theme::Classic => platinum_pages::metric(ui, skin, page, s),
    };
    let mut body = vec![top];
    let mut fact = |title: &'static str, extra: Vec<El>, list: Vec<(&str, String)>| {
        let mut inside = extra;
        if !list.is_empty() {
            inside.push(facts(skin, list.into_iter().map(|(name, value)| (name.to_owned(), value)).collect()));
        }
        body.push(section(skin, "details", title, String::new(), inside));
    };
    match page {
        Page::Cpu if !s.cores().is_empty() || !remote => {
            fact("Cores", vec![cores(skin, s.cores(), if skin.framed() { 46.0 } else { 52.0 })], vec![]);
        }
        Page::Gpu => fact("Details", vec![], vec![
            ("Clock", if s.gpu_usage == 0.0 { "Off".into() } else { ghz(s.gpu_mhz) }),
            ("Temperature", degrees(s.gpu_temp)),
            ("Memory in use", memory(s.gpu_memory)),
            ("Power", watts(s.gpu_watts)),
        ]),
        Page::Sensors => {
            let mut list: Vec<(String, String)> =
                s.temperatures().into_iter().filter(|(_, v)| !remote || known(*v).is_some()).map(|(name, v)| (name.to_owned(), degrees(v))).collect();
            let names = ["Fan 1", "Fan 2", "Fan 3", "Fan 4", "Fan 5", "Fan 6", "Fan 7", "Fan 8"];
            let many = s.fans().len() > 1;
            for (&speed, name) in s.fans().iter().zip(names) {
                if !remote || known(speed).is_some() {
                    list.push((if many { name } else { "Fan" }.to_owned(), if speed < 1.0 { "Off".into() } else { rpm(speed) }));
                }
            }
            if !list.is_empty() {
                body.push(section(skin, "details", "Temperatures and fans", String::new(), vec![facts(skin, list)]));
            }
            let has_power = known(s.system_watts).is_some() || known(s.cpu_watts).is_some() || known(s.gpu_watts).is_some();
            if has_power || !remote {
                let mut list = vec![("Whole Mac", watts(s.system_watts)), ("GPU", watts(s.gpu_watts))];
                if known(s.cpu_watts).is_some() {
                    list.insert(1, ("CPU", watts(s.cpu_watts)));
                }
                let trend = graph(ui, skin, "power-graph", &[Series::Power], Fit::Page);
                let foot = minutes_foot(skin, span_secs(ui));
                let list = facts(skin, list.into_iter().map(|(name, value)| (name.to_owned(), value)).collect());
                body.push(section(skin, "power", "Power", String::new(), vec![framed(skin, 60.0, trend, bounds(ui, &[Series::Power]), Series::Power, foot), list]));
            }
        }
        Page::Network => {
            if let Some(list) = interfaces(skin, s.interfaces()) {
                body.push(list);
            }
        }
        Page::Disk if s.disk_total > 0 || !remote => {
            let used = 1.0 - s.disk_free as f32 / s.disk_total.max(1) as f32;
            let list = vec![("Used", storage(s.disk_total.saturating_sub(s.disk_free))), ("Available", storage(s.disk_free))];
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
        if ui.has_history() {
            body.push(day(ui, skin, page, frame));
        } else {
            body.push(if skin.framed() { aqua_pages::server_history(ui, skin) } else { instrument::server_history_note(ui, skin, false) });
        }
    }
    if matches!(page, Page::Cpu | Page::Memory) {
        let tasks = if ui.by_memory { s.top_memory() } else { s.top_cpu() };
        if !tasks.is_empty() || !remote {
            body.push(processes(ui, skin, s, 12));
        }
    }
    if page == Page::Gpu
        && let Some(list) = traffic_processes(skin, "gpu-processes", ["GPU", "CPU"], s.top_gpu(), remote, |t| [share(t.gpu), by_cpu(t)])
    {
        body.push(list);
    }
    if page == Page::Network
        && let Some(list) = traffic_processes(skin, "network-processes", ["Down", "Up"], s.top_network(), remote, |t| [per_second(t.net_down), per_second(t.net_up)])
    {
        body.push(list);
    }
    if page == Page::Network
        && !remote
        && let Some(list) = apps(ui, skin, frame)
    {
        body.push(list);
    }
    if page == Page::Disk
        && let Some(list) = traffic_processes(skin, "disk-processes", ["Read", "Write"], s.top_disk(), remote, |t| [per_second(t.disk_read), per_second(t.disk_write)])
    {
        body.push(list);
    }
    col().key(page.name()).w_full().gap(if skin.classic_look() { 6.0 } else { skin.gap() }).children(body)
}

fn span_secs(ui: &Ui) -> u32 { (HISTORY - 1) as u32 * ui.interval_secs() }

/// The bottom and top of a live graph's scale.
fn bounds(ui: &Ui, series: &[Series]) -> (f32, f32) {
    let shown = ui.source().into_iter().flat_map(|f| series.iter().flat_map(|&s| f.line(s, HISTORY)));
    scale(series, shown)
}

pub(crate) struct DaySpec {
    pub plotted: &'static [Series],
    pub title: String,
    pub label: String,
    pub point_color: Option<fn(&Skin, &Minute) -> Color>,
    /// Whether the reading has a line of its own, as a phone has no room for it beside the title.
    pub stacked: bool,
}

/// The saved history of a page's metric. Its heading tells the peak, or the minute under the pointer.
pub(crate) fn day(ui: &Ui, skin: &Skin, page: Page, frame: &Frame) -> El {
    let title = format!("Last {}", hours(ui.history_hours()));
    let label = format!("{}, {}", page.name(), title.to_lowercase());
    day_for(ui, skin, page, frame, DaySpec { plotted: series(page), title, label, point_color: None, stacked: false })
}

pub(crate) fn day_for(ui: &Ui, skin: &Skin, page: Page, frame: &Frame, spec: DaySpec) -> El {
    let DaySpec { plotted, title, label, point_color, stacked } = spec;
    let length = ui.history_hours();
    let end = minute_of(std::time::SystemTime::now());
    let points = points(&frame.day, end, length, plotted[0]);
    let read = |m: &Minute| plotted.iter().map(|&s| s.words(m.read(s))).collect::<Vec<_>>().join(", ");
    let picked = ui.day_back.and_then(|back| points.len().checked_sub(back + 1)).and_then(|at| points[at]);
    let peak = points.iter().flatten().filter(|m| m.read(plotted[0]).is_finite()).max_by(|a, b| a.read(plotted[0]).total_cmp(&b.read(plotted[0])));
    let (value, words) = match ui.day_back.and_then(|back| points.len().checked_sub(back + 1)) {
        Some(_) => picked.filter(|m| plotted.iter().any(|&s| m.read(s).is_finite())).map_or((String::new(), "Nothing was recorded then".into()), |m| {
            let who = m.busiest.iter().filter(|_| page == Page::Cpu).map(|name| format!(" · {name}")).collect::<String>();
            let when = short_time(time_of(m.at));
            if stacked { (read(m), format!("{when}{who}")) } else { (String::new(), format!("{when} · {}{who}", read(m))) }
        }),
        None => peak.map_or((String::new(), "Nothing recorded yet".into()), |m| {
            let (peak, when) = (format!("Peak {}", plotted[0].words(m.read(plotted[0]))), short_time(time_of(m.at)));
            if stacked { (peak, when) } else { (String::new(), format!("{peak} at {when}")) }
        }),
    };
    let shown = points.iter().flatten().flat_map(|m| plotted.iter().map(|&s| m.read(s)));
    let bounds = scale(plotted, shown);
    let colors = point_color.map(|color_of| points.iter().map(|m| m.map_or(skin.series[0], |m| color_of(skin, m))).collect());
    let graph = day_graph(ui, skin, plotted, &points, label, colors);
    let mut body = vec![framed(skin, 56.0, graph, bounds, plotted[0], hours_foot(skin, end, length))];
    let words = if stacked {
        let line = Skin { text_size: skin.text_size.min(1.25), ..*skin };
        let value = (!value.is_empty()).then(|| text(value).key("value").font(line.strong()).color(skin.text));
        let rest = text(words).key("when").truncate().min_w(0.0).font(line.small()).color(skin.dim);
        body.insert(0, row().key("reading").w_full().items_baseline().gap(7.0).children(value).child(rest));
        String::new()
    } else {
        words
    };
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
    let pad = 6.0;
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
                .radius(5.0)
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
                items.push(native_servers(skin, app, pad, BYTES));
            }
        }
        if list.len() > MAX_APPS {
            items.push(note(skin, "more-apps", more_count(list.len() - MAX_APPS, "app", "apps")).px(pad).pt(4.0));
        }
        vec![col().key("list").role("table").label("Apps").w_full().children(items)]
    };
    let block = col().key("apps").role("group").label("Apps").w_full().gap(8.0);
    Some(card(skin, block.px(10.0).pt(12.0).pb(14.0)).child(head).children(body))
}

fn native_servers(skin: &Skin, app: &AppSummary, pad: f32, bytes_w: f32) -> El {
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
    col()
        .key(format!("{}-servers", app_key(&app.name)))
        .w_full()
        .pl(pad + 16.0)
        .pr(pad)
        .py(4.0)
        .mb(4.0)
        .children(rows)
        .radius(6.0)
        .fill(skin.track.alpha(skin.track.a * 0.45))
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
        let head = |name, right| list_head(skin, name, right, false);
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
                .press_group()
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
                        .child(super::platinum::triangle(open))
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

/// The busiest processes for a page with two figures of its own, such as disk or network.
fn traffic_processes(skin: &Skin, key: &'static str, cols: [&'static str; 2], tasks: &[Task], remote: bool, read: fn(&Task) -> [String; 2]) -> Option<El> {
    if tasks.is_empty() {
        return None;
    }
    let tasks = &tasks[..tasks.len().min(12)];
    if skin.aqua_look() {
        return Some(aqua_pages::tasks(skin, key, cols, tasks, read));
    }
    const WIDE: f32 = 104.0;
    let old = skin.classic_look();
    let pad = if old { 7.0 } else { 14.0 };
    let head = |name: &'static str, right: bool| {
        if old {
            return list_head(skin, name, right, false);
        }
        let cell = row().key(name).h_full().px(pad).center_y().child(text(name).key("words").font(skin.small()).color(skin.dim));
        if right { cell.justify_end() } else { cell }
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
            .fill(if !old && i % 2 == 1 { skin.track.alpha(skin.track.a * 0.35) } else { Color::TRANSPARENT })
            .child(process_name(skin, task, remote).pl(pad))
            .child(number("a", a))
            .child(number("b", b))
    });
    let table = col().key(key).role("table").label("Busiest processes").w_full().child(header).children(lines);
    Some(wrap_table(skin, table))
}

fn wrap_table(skin: &Skin, table: El) -> El {
    if skin.classic_look() {
        el().key("table-well").w_full().mt(6.0).child(sunken(table))
    } else {
        card(skin, table.clip_rounded(skin.corner()))
    }
}

/// The busiest processes. A press on a column's name sorts by it.
pub fn processes(ui: &Ui, skin: &Skin, s: &Snapshot, most: usize) -> El {
    if skin.aqua_look() {
        let tasks = if ui.by_memory { s.top_memory() } else { s.top_cpu() };
        return aqua_pages::tasks(skin, "processes", ["CPU", "Memory"], &tasks[..tasks.len().min(most)], |task| [by_cpu(task), memory(task.memory)]);
    }
    wrap_table(skin, process_table(ui, skin, s, most, if skin.classic_look() { "Name" } else { "Busiest processes" }))
}

/// Process table rows and sortable header, without an outer card frame.
pub(crate) fn process_table(ui: &Ui, skin: &Skin, s: &Snapshot, most: usize, title: &'static str) -> El {
    let by_memory = ui.by_memory;
    let remote = ui.viewed.is_some();
    let tasks = if by_memory { s.top_memory() } else { s.top_cpu() };
    let tasks = &tasks[..tasks.len().min(most)];
    let old = skin.classic_look();
    let (cpu, memory_wide, pad) = (90.0, 100.0, if old { 7.0 } else { 14.0 });
    let head = |key: &'static str, sorts: Option<bool>| {
        let on = sorts == Some(by_memory);
        let cell = if old {
            at_once(list_head(skin, key, sorts.is_some(), on).press_fill(hex(0x878787)))
        } else {
            let words = text(key).key("words").font(if on { skin.font(11.0, 600.0) } else { skin.small() }).color(if on { skin.text } else { skin.dim });
            row().key(key).h_full().px(pad).center_y().child(words)
        };
        match sorts {
            Some(to) => cell.justify_end().role("button").label(format!("Sort by {key}")).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.by_memory = to),
            None => cell,
        }
    };
    let header = row()
        .key("head")
        .w_full()
        .h(if old { 18.0 } else { 28.0 })
        .border_sides([0.0, 0.0, if skin.classic_look() { 1.0 } else { 0.5 }, 0.0], if skin.classic_look() { Color::BLACK } else { skin.hairline })
        .child(head(title, None).grow(1.0).flex_basis(0.0).min_w(0.0))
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
            .fill(if !old && i % 2 == 1 { skin.track.alpha(skin.track.a * 0.35) } else { Color::TRANSPARENT })
            .child(process_name(skin, task, remote).pl(pad))
            .child(number("cpu", by_cpu(task), cpu, !by_memory))
            .child(number("memory", memory(task.memory), memory_wide, by_memory))
    });
    col().key("processes").role("table").label("Busiest processes").w_full().child(header).children(lines)
}

/// A process by its icon and name. Mac OS 8's lists had no room for a modern icon.
fn process_name(skin: &Skin, task: &Task, remote: bool) -> El {
    row()
        .key("name")
        .grow(1.0)
        .flex_basis(0.0)
        .min_w(0.0)
        .center_y()
        .gap(7.0)
        .children((!skin.classic_look()).then(|| instrument::process_icon(task, remote, 16.0)))
        .child(text(task.name()).key("words").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.text))
}

pub fn by_cpu(task: &Task) -> String { share(task.cpu) }

fn share(v: f32) -> String { known(v).map_or("–".into(), |v| format!("{v:.1}%")) }

pub fn waiting(skin: &Skin) -> El {
    text("Taking the first reading…").key("waiting").font(skin.body()).color(skin.dim)
}
