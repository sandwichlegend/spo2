//! One block per metric, shown by both the popover and the window.

use rune::{El, col, el, row, text};

use super::Ui;
use super::parts::{cores, graph, keyed, note, pair, reading, section, stack};
use super::skin::Skin;
use crate::engine::{Snapshot, Task, known};
use crate::frame::{Series, degrees, ghz, memory, memory_percent, percent, rate, rpm, storage, uptime, watts};

const GRAPH: f32 = 44.0;

pub fn cpu(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    const SERIES: &[Series] = &[Series::Cpu];
    let load = s.load.map(|v| format!("{v:.1}")).join(" ");
    section(skin, "cpu", "CPU", reading(ui, "cpu-graph", SERIES, percent(s.cpu_usage)), vec![
        graph(ui, skin, "cpu-graph", SERIES, GRAPH),
        cores(skin, s.cores(), 26.0),
        note(skin, "split", skin.say(&format!(
            "User {}  System {}  Load {load}", percent(s.cpu_user), percent(s.cpu_system),
        ))),
    ])
}

pub fn gpu(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    const SERIES: &[Series] = &[Series::Gpu];
    section(skin, "gpu", "GPU", reading(ui, "gpu-graph", SERIES, percent(s.gpu_usage)), vec![
        graph(ui, skin, "gpu-graph", SERIES, GRAPH),
        // An idle GPU is powered off and has no clock.
        pair(skin, "clock", "Clock", if s.gpu_usage == 0.0 { skin.say("Off") } else { ghz(s.gpu_mhz) }),
        pair(skin, "memory", "Memory in use", memory(s.gpu_memory)),
    ])
}

pub fn memory_use(skin: &Skin, s: &Snapshot) -> El {
    let share = |bytes: u64| bytes as f32 / s.memory_total.max(1) as f32;
    let parts = [("App", s.memory_app), ("Wired", s.memory_wired), ("Compressed", s.memory_compressed)];
    let (pressure, color) = match s.memory_pressure {
        4 => ("Critical", skin.bad),
        2 => ("High", skin.warn),
        _ => ("Normal", skin.good),
    };
    let mut body = vec![stack(skin, "stack", parts.iter().zip(skin.series).map(|(p, c)| (share(p.1), c)).collect())];
    body.extend(parts.iter().zip(skin.series).map(|(p, c)| keyed(skin, p.0, Some(c), p.0, memory(p.1))));
    body.push(pair(skin, "cached", "Cached files", memory(s.memory_cached)));
    body.push(pair(skin, "swap", "Swap used", memory(s.swap_used)));
    body.push(
        row()
            .key("pressure")
            .w_full()
            .center_y()
            .gap(6.0)
            .child(text(skin.say("Pressure")).key("name").font(skin.body()).color(skin.dim))
            .child(el().key("space").grow(1.0))
            .child(el().key("dot").size(7.0, 7.0).radius(3.5).fill(color))
            .child(text(skin.say(pressure)).key("value").font(skin.body()).color(skin.text)),
    );
    let used = format!("{} of {}  {}", memory(s.memory_used), memory(s.memory_total), percent(memory_percent(s)));
    section(skin, "memory", "Memory", used, body)
}

pub fn sensors(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    const HEAT: &[Series] = &[Series::Temperature];
    const POWER: &[Series] = &[Series::Power];
    let heat = reading(ui, "heat-graph", HEAT, degrees(s.cpu_temp));
    let power = reading(ui, "power-graph", POWER, watts(s.system_watts));
    let half = |key, graph: El, line: El| col().key(key).grow(1.0).flex_basis(0.0).min_w(0.0).gap(6.0).child(line).child(graph);
    let mut body = vec![
        row()
            .key("graphs")
            .w_full()
            .gap(14.0)
            .child(half("heat", graph(ui, skin, "heat-graph", HEAT, 30.0), pair(skin, "line", "CPU", heat)))
            .child(half("power", graph(ui, skin, "power-graph", POWER, 30.0), pair(skin, "line", "Power", power))),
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
    let at = reading(ui, keys[1], series, String::new());
    let head = section(skin, keys[0], title, at, vec![graph(ui, skin, keys[1], series, GRAPH)]);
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
    head.children(legend).child(pair(
        skin, "free", "Free", format!("{} of {}", storage(s.disk_free), storage(s.disk_total)),
    ))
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
        stack(skin, "charge", vec![(charge, skin.good)]),
        pair(skin, "power", state, watts(s.battery_watts.abs())),
    ];
    if s.battery_minutes > 0 {
        body.push(pair(skin, "left", left, uptime(u64::from(s.battery_minutes) * 60)));
    }
    body.push(pair(skin, "health", "Health", percent(s.battery_health)));
    body.push(pair(skin, "cycles", "Cycles", s.battery_cycles.to_string()));
    Some(section(skin, "battery", "Battery", percent(s.battery_percent), body))
}

pub fn tasks(skin: &Skin, key: &'static str, title: &str, tasks: &[Task], value: fn(&Task) -> String) -> El {
    let lines = tasks.iter().enumerate().map(|(i, task)| {
        row()
            .key(format!("task{i}"))
            .w_full()
            .center_y()
            .gap(8.0)
            .child(text(task.name()).key("name").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.text))
            .child(text(value(task)).key("value").font(skin.body()).color(skin.dim))
    });
    section(skin, key, title, String::new(), lines.collect())
}

pub fn by_cpu(task: &Task) -> String { format!("{:.1}%", task.cpu) }
pub fn by_memory(task: &Task) -> String { memory(task.memory) }

pub fn waiting(skin: &Skin) -> El {
    text(skin.say("Taking the first reading…")).key("waiting").font(skin.body()).color(skin.dim)
}

