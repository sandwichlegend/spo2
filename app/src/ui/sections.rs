//! One block per metric, shown by both the popover and the window, and the line that sums them up.

use rune::{Color, El, Shape, Tx, col, el, row, text};

use super::Ui;
use super::charts::{cores, graph, ring};
use super::parts::{Mark, figure, keyed, mark, meter, note, pair, section, surface};
use super::skin::Skin;
use crate::config::Theme;
use crate::engine::{Snapshot, Task, known};
use crate::frame::{
    Frame, HISTORY, Series, degrees, duration, ghz, memory, memory_percent, percent, rate, rpm, storage, uptime, watts,
};
use crate::mac::short_time;
use crate::recorder::Trouble;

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
fn verdict(skin: &Skin, frame: &Frame) -> (bool, String, String) {
    let incidents = &frame.record.incidents;
    let with = |mut words: String, culprit: &Option<String>| {
        // A process keeps its own spelling in every theme.
        words.extend(culprit.iter().map(|name| format!(" · {name}")));
        words
    };
    if let Some(first) = incidents.iter().find(|i| i.ongoing) {
        let others = incidents.iter().filter(|i| i.ongoing).count() - 1;
        let more = if others > 0 { format!(" · and {others} more") } else { String::new() };
        let detail = with(skin.say(&format!("for {}", duration(first.secs))), &first.culprit) + &skin.say(&more);
        return (false, skin.say(first.trouble.words()[0]), detail);
    }
    let s = frame.now();
    if s.disk_total > 0 && s.disk_free < s.disk_total / 20 {
        return (false, skin.say("Disk is almost full"), skin.say(&format!("{} free", storage(s.disk_free))));
    }
    // What just ended is still the answer to "why was it slow?".
    let recent = incidents.first().filter(|i| i.began.elapsed().is_ok_and(|ago| ago.as_secs_f32() - i.secs < 600.0));
    let detail = match recent {
        Some(i) => with(skin.say(&format!("{} at {} for {}", i.trouble.words()[1], short_time(i.began), duration(i.secs))), &i.culprit),
        None => skin.say(&format!("Up {}", uptime(s.uptime_secs))),
    };
    (true, skin.say("All clear"), detail)
}

/// The top line of both surfaces: the verdict, a run being measured, and the moment on show.
/// It is the one place that says the readings have gone back in time. `stacked` is the popover's
/// version, with the rest of the sentence on a line of its own.
pub fn status(ui: &Ui, skin: &Skin, frame: &Frame, stacked: bool, open: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let (calm, words, detail) = verdict(skin, frame);
    let sign = if calm { mark(Mark::Dot, skin.good) } else { mark(Mark::Alert, skin.bad) };
    let rest = text(detail.clone()).key("detail").font(skin.body()).color(skin.dim).a11y_hidden();
    let mut lead = row()
        .key("verdict")
        .role("button")
        .label(format!("{words}, {detail}. Open the recorder"))
        .focusable(true)
        .grow(1.0)
        .flex_basis(0.0)
        .min_w(0.0)
        .h_full()
        .center_y()
        .gap(7.0)
        .on_press(open)
        .child(sign)
        .child(text(words).key("words").font(skin.font(14.0, 600.0)).color(skin.text).a11y_hidden());
    let (kind, words, fill, ink, sign) = match ui.ago_secs() {
        Some(secs) => (Mark::Rewind, format!("{} ago", duration(secs as f32)), skin.accent, skin.on_accent, skin.on_accent),
        None => (Mark::Dot, "Live".to_owned(), skin.track, skin.text, skin.good),
    };
    // A fixed box, so going back in time moves nothing.
    let moment = row()
        .key("moment")
        .role("status")
        .label(format!("Showing readings: {words}"))
        .size(104.0, 22.0)
        .center()
        .gap(6.0)
        .radius(skin.corner().min(11.0))
        .fill(fill)
        .child(mark(kind, sign))
        .child(text(skin.say(&words)).key("words").font(skin.strong()).color(ink).a11y_hidden());
    let line = row().key("line").w_full().h(34.0).center_y().gap(10.0);
    if stacked {
        return col().key("status").w_full().pb(8.0).child(line.child(lead).child(moment)).child(rest.w_full().max_lines(2));
    }
    lead = lead.child(rest.grow(1.0).flex_basis(0.0).min_w(0.0).truncate());
    let run = frame.record.run.as_ref().map(|run| {
        let words = skin.say(&format!("Run {} · {}", run.number, duration(run.secs)));
        row().key("run").center_y().gap(5.0).child(mark(Mark::Dot, skin.bad)).child(text(words).key("words").font(skin.small()).color(skin.dim))
    });
    line.key("status").child(lead).children(run).child(moment)
}

/// Four readings to take in at a glance.
pub fn vitals(skin: &Skin, s: &Snapshot) -> El {
    let share = |bytes: u64| bytes as f32 / s.memory_total.max(1) as f32;
    let used = |v: f32| vec![(known(v).unwrap_or(0.0) / 100.0, skin.series[0])];
    let (heat, color) = heat(skin, s);
    let dial = |key: &'static str, name: &str, open: bool, parts, limit, value: String| {
        let middle = text(value).key("value").font(skin.strong()).color(skin.text);
        col().key(name.to_owned()).role("group").label(name).grow(1.0).flex_basis(0.0).items_center().gap(5.0)
            .child(ring(skin, key, 58.0, open, parts, limit, vec![middle]))
            .child(text(skin.say(name)).key("name").font(skin.small()).color(skin.dim))
    };
    let memory = vec![s.memory_app, s.memory_wired, s.memory_compressed].into_iter().map(share).zip(skin.series).collect();
    surface(
        skin,
        row()
            .key("vitals")
            .w_full()
            .child(dial("cpu-ring", "CPU", false, used(s.cpu_usage), None, percent(s.cpu_usage)))
            .child(dial("memory-ring", "Memory", false, memory, None, percent(memory_percent(s))))
            .child(dial("gpu-ring", "GPU", false, used(s.gpu_usage), None, percent(s.gpu_usage)))
            .child(dial("heat-dial", "Heat", true, vec![(heat, color)], Some(limit()), degrees(s.cpu_temp))),
    )
}

/// How far up its dial the CPU's temperature is, and the colour that goes with it.
fn heat(skin: &Skin, s: &Snapshot) -> (f32, Color) {
    let color = match known(s.cpu_temp) {
        Some(v) if v >= HOT => skin.bad,
        Some(v) if v >= HOT - 10.0 => skin.warn,
        _ => skin.series[0],
    };
    (crate::config::Metric::Temperature.fraction(s), color)
}

/// Where [`HOT`] falls on the dial, which spans what the temperature graph does.
fn limit() -> f32 { (HOT - 20.0) / 80.0 }

/// `hero` is the window's version: the reading large, a taller graph and its span in words.
pub fn cpu(ui: &Ui, skin: &Skin, s: &Snapshot, hero: bool) -> El {
    const SERIES: &[Series] = &[Series::Cpu];
    let load = s.load.map(|v| format!("{v:.1}")).join(" ");
    let split = skin.say(&format!("User {}  System {}  Load {load}", percent(s.cpu_user), percent(s.cpu_system)));
    if !hero {
        return section(skin, "cpu", "CPU", percent(s.cpu_usage), vec![
            graph(ui, skin, "cpu-graph", SERIES, 40.0),
            cores(skin, s.cores(), 24.0),
            note(skin, "split", split),
        ]);
    }
    let span = duration(((HISTORY - 1) as u32 * ui.config.interval_secs) as f32);
    let ends = row()
        .key("span")
        .w_full()
        .child(text(skin.say(&format!("{span} ago"))).key("then").font(skin.small()).color(skin.dim))
        .child(el().key("space").grow(1.0))
        .child(text(skin.say("Now")).key("now").font(skin.small()).color(skin.dim));
    section(skin, "cpu", "CPU", String::new(), vec![
        figure(skin, percent(s.cpu_usage), split),
        col().key("history").w_full().gap(3.0).child(graph(ui, skin, "cpu-graph", SERIES, 92.0)).child(ends),
        cores(skin, s.cores(), 40.0),
    ])
}

pub fn gpu(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    const SERIES: &[Series] = &[Series::Gpu];
    section(skin, "gpu", "GPU", percent(s.gpu_usage), vec![
        graph(ui, skin, "gpu-graph", SERIES, 40.0).grow(1.0),
        // An idle GPU is powered off and has no clock.
        pair(skin, "clock", "Clock", if s.gpu_usage == 0.0 { skin.say("Off") } else { ghz(s.gpu_mhz) }),
        pair(skin, "memory", "Memory in use", memory(s.gpu_memory)),
    ])
}

/// `hero` is the window's version, which has room for the history too.
pub fn memory_use(ui: &Ui, skin: &Skin, s: &Snapshot, hero: bool) -> El {
    const SERIES: &[Series] = &[Series::Memory];
    let share = |bytes: u64| bytes as f32 / s.memory_total.max(1) as f32;
    let parts = [("App", s.memory_app), ("Wired", s.memory_wired), ("Compressed", s.memory_compressed)];
    let (pressure, sign) = match s.memory_pressure {
        4 => ("Critical", mark(Mark::Alert, skin.bad)),
        2 => ("High", mark(Mark::Alert, skin.warn)),
        _ => ("Normal", mark(Mark::Dot, skin.good)),
    };
    let middle = text(percent(memory_percent(s))).key("value").font(skin.font(if hero { 18.0 } else { 14.0 }, 600.0)).color(skin.text);
    let whole = ring(
        skin, "ring", if hero { 104.0 } else { 72.0 }, false,
        parts.iter().zip(skin.series).map(|(p, c)| (share(p.1), c)).collect(), None, vec![middle],
    );
    let list = |key: &'static str| col().key(key).grow(1.0).flex_basis(0.0).min_w(0.0).gap(if hero { 7.0 } else { 4.0 });
    let made_of = list("parts").children(parts.iter().zip(skin.series).map(|(p, c)| keyed(skin, p.0, Some(c), p.0, memory(p.1))));
    let rest = [pair(skin, "cached", "Cached files", memory(s.memory_cached)), pair(skin, "swap", "Swap used", memory(s.swap_used))];
    let pressure = row()
        .key("pressure")
        .w_full()
        .center_y()
        .gap(6.0)
        .child(text(skin.say("Pressure")).key("name").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.dim))
        .child(sign)
        .child(text(skin.say(pressure)).key("value").font(skin.body()).color(skin.text));
    let used = row().key("use").w_full().center_y().gap(if hero { 18.0 } else { 14.0 }).child(whole);
    let body = if hero {
        vec![
            used.child(made_of).child(list("rest").children(rest).child(pressure)),
            graph(ui, skin, "memory-graph", SERIES, 40.0).grow(1.0),
        ]
    } else {
        vec![used.child(made_of.children(rest)), pressure]
    };
    section(skin, "memory", "Memory", format!("{} {} {}", memory(s.memory_used), skin.say("of"), memory(s.memory_total)), body)
}

pub fn sensors(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    const HEAT: &[Series] = &[Series::Temperature];
    const POWER: &[Series] = &[Series::Power];
    let (level, color) = heat(skin, s);
    let middle = vec![
        text(degrees(s.cpu_temp)).key("value").font(skin.font(17.0, 600.0)).color(skin.text),
        text(skin.say("CPU")).key("name").font(skin.small()).color(skin.dim),
    ];
    let trends = col()
        .key("trends")
        .grow(1.0)
        .flex_basis(0.0)
        .min_w(0.0)
        .gap(5.0)
        .child(pair(skin, "heat", "CPU temperature", skin.say(&format!("Hot at {}", degrees(HOT)))))
        .child(graph(ui, skin, "heat-graph", HEAT, 26.0))
        .child(pair(skin, "power", "Power", watts(s.system_watts)))
        .child(graph(ui, skin, "power-graph", POWER, 26.0));
    let mut body = vec![
        row().key("now").w_full().center_y().gap(14.0).child(ring(skin, "dial", 84.0, true, vec![(level, color)], Some(limit()), middle)).child(trends),
        pair(skin, "gpu-temp", "GPU temperature", degrees(s.gpu_temp)),
    ];
    if known(s.cpu_watts).is_some() {
        body.push(pair(skin, "cpu-watts", "CPU power", watts(s.cpu_watts)));
    }
    body.push(pair(skin, "gpu-watts", "GPU power", watts(s.gpu_watts)));
    let many = s.fans().len() > 1;
    for (i, &speed) in s.fans().iter().enumerate() {
        let name = if many { format!("Fan {}", i + 1) } else { "Fan".to_owned() };
        body.push(pair(skin, format!("fan{i}"), &name, if speed < 1.0 { skin.say("Off") } else { rpm(speed) }));
    }
    section(skin, "sensors", "Sensors", String::new(), body)
}

fn traffic(
    ui: &Ui, skin: &Skin, keys: [&'static str; 2], title: &str, series: &'static [Series], names: [&str; 2], now: [f32; 2],
) -> (El, Vec<El>) {
    let words = |v: f32| rate(v) + "/s";
    let head = section(skin, keys[0], title, String::new(), vec![graph(ui, skin, keys[1], series, 40.0).grow(1.0)]);
    let legend = [0, 1].map(|i| keyed(skin, names[i], Some(skin.series[i]), names[i], words(now[i])));
    (head, legend.into())
}

pub fn network(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    let (head, legend) = traffic(
        ui, skin, ["network", "net-graph"], "Network", &[Series::NetDown, Series::NetUp], ["Down", "Up"],
        [s.net_down, s.net_up],
    );
    head.children(legend)
}

pub fn disk(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    let (head, legend) = traffic(
        ui, skin, ["disk", "disk-graph"], "Disk", &[Series::DiskRead, Series::DiskWrite], ["Read", "Write"],
        [s.disk_read, s.disk_write],
    );
    let used = 1.0 - s.disk_free as f32 / s.disk_total.max(1) as f32;
    let free = format!("{} {} {}", storage(s.disk_free), skin.say("of"), storage(s.disk_total));
    head.children(legend).child(meter(skin, "space", vec![(used, skin.series[2])])).child(pair(skin, "free", "Free", free))
}

pub fn battery(skin: &Skin, s: &Snapshot) -> Option<El> {
    if s.battery_present == 0 {
        return None;
    }
    let charge = known(s.battery_percent).unwrap_or(0.0) / 100.0;
    let (state, left) = match s.battery_charging {
        0 => ("On battery", "Time left"),
        1 => ("Charging", "Time to full"),
        _ => ("Plugged in", "Time to full"),
    };
    let mut body = vec![
        meter(skin, "charge", vec![(charge, skin.good)]),
        pair(skin, "power", state, watts(s.battery_watts.abs())),
    ];
    if s.battery_minutes > 0 {
        body.push(pair(skin, "left", left, uptime(u64::from(s.battery_minutes) * 60)));
    }
    body.push(pair(skin, "health", "Health", percent(s.battery_health)));
    body.push(pair(skin, "cycles", "Cycles", s.battery_cycles.to_string()));
    Some(section(skin, "battery", "Battery", percent(s.battery_percent), body))
}

/// Processes, each with a bar for its share of the largest.
pub fn tasks(skin: &Skin, key: &'static str, title: &str, tasks: &[Task], value: fn(&Task) -> String, size: fn(&Task) -> f32) -> El {
    let most = tasks.iter().map(size).fold(f32::MIN_POSITIVE, f32::max);
    let (wash, mono) = (skin.series[0].alpha(if skin.is(Theme::Classic) { 0.28 } else { 0.13 }), skin.is(Theme::Mono));
    let round = skin.corner().min(4.0);
    let lines = tasks.iter().enumerate().map(|(i, task)| {
        let share = (size(task) / most).clamp(0.0, 1.0);
        row()
            .key(format!("task{i}"))
            .w_full()
            .h(20.0)
            .center_y()
            .gap(8.0)
            .px(if mono { 0.0 } else { 6.0 })
            .shape_with(move |[w, h], _| {
                // Terminal draws rules, not boxes.
                if mono { Shape::new().rect([0.0, h - 1.0, w * share, 1.0], wash.alpha(0.6)) } else { Shape::new().rounded_rect([0.0, 1.0, w * share, h - 2.0], round, wash) }
            })
            .child(text(task.name()).key("name").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.text))
            .child(text(value(task)).key("value").font(skin.body()).color(skin.dim))
    });
    section(skin, key, title, String::new(), vec![col().key("list").w_full().children(lines)])
}

pub fn by_cpu(task: &Task) -> String { format!("{:.1}%", task.cpu) }
pub fn by_memory(task: &Task) -> String { memory(task.memory) }

pub fn waiting(skin: &Skin) -> El {
    text(skin.say("Taking the first reading…")).key("waiting").font(skin.body()).color(skin.dim)
}
