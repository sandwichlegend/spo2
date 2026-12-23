//! The Recorder page: runs the user measures, set side by side, and trouble noticed on its own.

use rune::{Color, El, Tx, col, el, row, text};

use super::charts::day_graph;
use super::parts::{Mark, button, choice, choices, figure, keyed, main_button, mark, note, section};
use super::skin::Skin;
use super::{Ui, sections};
use crate::config::{Metric, Theme};
use crate::engine::known;
use crate::frame::{Frame, Series, degrees, duration, energy, hours, percent, rate, storage, watts};
use crate::history::{minute_of, points, time_of};
use crate::mac::short_time;
use crate::recorder::{Incident, Record, Run};

/// How two runs' readings of one kind differ.
#[derive(Clone, Copy, PartialEq)]
enum Change {
    /// A share of the older reading, where less is the point of measuring.
    Better,
    /// A share, with nothing better about less.
    Plain,
    Degrees,
}

type Reading = (&'static str, fn(&Run) -> f64, fn(f64) -> String, Change);

const READINGS: [Reading; 9] = [
    ("Time", |r| r.secs.into(), |v| duration(v as f32), Change::Better),
    ("Average CPU", |r| r.cpu_average().into(), |v| percent(v as f32), Change::Better),
    ("Peak CPU", |r| r.cpu_peak.into(), |v| percent(v as f32), Change::Better),
    ("Peak temperature", |r| r.temp_peak.into(), |v| degrees(v as f32), Change::Degrees),
    ("Energy", |r| r.energy.into(), |v| energy(v as f32), Change::Better),
    ("Downloaded", |r| r.down, bytes, Change::Plain),
    ("Uploaded", |r| r.up, bytes, Change::Plain),
    ("Read from disk", |r| r.read, bytes, Change::Plain),
    ("Written to disk", |r| r.written, bytes, Change::Plain),
];

fn bytes(v: f64) -> String { storage(v as u64) }

pub fn page(ui: &Ui, skin: &Skin) -> El {
    let Some(frame) = &ui.frame else { return sections::waiting(skin) };
    let record = &frame.record;
    let kept = if ui.config.save_history == Some(true) {
        "The latest 30 runs and incidents are saved on this Mac."
    } else {
        "All of this is forgotten when SpO2 quits. General has a switch to save it."
    };
    col()
        .key("recorder")
        .w_full()
        .gap(skin.gap())
        .child(measure(skin, record))
        .child(runs(ui, skin, record))
        .child(day(ui, skin, frame))
        .child(incidents(skin, record))
        .child(note(skin, "kept", skin.say(kept)))
}

/// The history of one metric, and everything known about the minute under the pointer.
fn day(ui: &Ui, skin: &Skin, frame: &Frame) -> El {
    const SHOWN: [Metric; 7] =
        [Metric::Cpu, Metric::Gpu, Metric::Memory, Metric::Temperature, Metric::Power, Metric::Network, Metric::Disk];
    let mut metrics = choices(skin, "metrics", "What to show");
    for metric in SHOWN {
        metrics = metrics.child(choice(skin, metric.name(), metric.name(), ui.day_shows == metric, move |ui: &mut Ui, _: &mut Tx| {
            ui.day_shows = metric;
        }));
    }
    let names: &[&str] = match ui.day_shows {
        Metric::Network => &["Down", "Up"],
        Metric::Disk => &["Read", "Write"],
        _ => &[],
    };
    let legend = names.iter().zip(skin.series).map(|(name, color)| el().key(*name).w(56.0).child(keyed(skin, "key", Some(color), name, String::new())));
    let end = minute_of(std::time::SystemTime::now());
    let points = points(&frame.day, end, ui.config.history_hours, ui.day_shows.series()[0]);
    let words = match ui.day_back.and_then(|back| points.len().checked_sub(back + 1)) {
        None => skin.say("Point at the graph to see a minute."),
        Some(at) => {
            match points[at] {
                None => skin.say("Nothing was recorded then."),
                Some(m) => {
                    let when = skin.say(&short_time(time_of(m.at)));
                    let r = |series| m.read(series);
                    let mut words = format!("{when} · ") + &skin.say(&format!(
                        "CPU {}, peak {} · GPU {} · Memory {} · {} · {} · ↓{} ↑{} · R {} W {}",
                        percent(r(Series::Cpu)), percent(m.cpu_peak.unwrap_or(f32::NAN)), percent(r(Series::Gpu)),
                        percent(r(Series::Memory)), degrees(r(Series::Temperature)), watts(r(Series::Power)),
                        rate(r(Series::NetDown)), rate(r(Series::NetUp)), rate(r(Series::DiskRead)), rate(r(Series::DiskWrite)),
                    ));
                    words.extend(m.busiest.iter().map(|name| format!(" · {name}")));
                    words
                }
            }
        }
    };
    let ends = row()
        .key("span")
        .w_full()
        .child(text(skin.say(&format!("{} ago", hours(ui.config.history_hours)))).key("then").font(skin.small()).color(skin.dim))
        .child(el().key("space").grow(1.0))
        .child(text(skin.say("Now")).key("now").font(skin.small()).color(skin.dim));
    section(skin, "day", &format!("Last {}", hours(ui.config.history_hours)), String::new(), vec![
        row().key("pick").w_full().center_y().gap(10.0).child(metrics).child(el().key("space").grow(1.0)).children(legend),
        col().key("history").w_full().gap(3.0).child(day_graph(ui, skin, ui.day_shows.series(), &points, format!("The last {}", hours(ui.config.history_hours)), 84.0)).child(ends),
        // Two lines are always there, so pointing moves nothing.
        col().key("minute").w_full().h(32.0).child(text(words).key("words").w_full().max_lines(2).font(skin.small()).color(skin.text)),
    ])
}

/// Starts a run, or stops the one that is on. The popover's is `compact`: quiet until a run is
/// on, and then it says how long the run has lasted, as it has no room to say so elsewhere.
pub fn measure_button(skin: &Skin, run: Option<&Run>, compact: bool) -> El {
    let on = run.is_some();
    let words = match run {
        Some(run) if compact => format!("Stop · {}", duration(run.secs)),
        Some(_) => "Stop measuring".into(),
        None if compact => "Measure".into(),
        None => "Start measuring".into(),
    };
    let act = move |ui: &mut Ui, _: &mut Tx| ui.measure(!on);
    let made = if compact && !on { button(skin, "measure", &words, act) } else { main_button(skin, "measure", &words, act) };
    made.label(if on { "Stop measuring" } else { "Start measuring a run" })
}

fn measure(skin: &Skin, record: &Record) -> El {
    let words = match &record.run {
        Some(run) => figure(skin, duration(run.secs), skin.say(&format!("Run {}, since {}", run.number, short_time(run.began)))),
        None => note(skin, "how", skin.say(
            "Start before a build, an export or a test, and stop when it ends. A run adds up its time, CPU, heat, energy and traffic.",
        )),
    };
    let line = row()
        .key("line")
        .w_full()
        .center_y()
        .gap(16.0)
        .child(col().key("words").grow(1.0).flex_basis(0.0).min_w(0.0).child(words))
        .child(measure_button(skin, record.run.as_ref(), false));
    section(skin, "measure", "Measure", String::new(), vec![line])
}

fn runs(ui: &Ui, skin: &Skin, record: &Record) -> El {
    let all: Vec<&Run> = record.run.iter().chain(&record.runs).collect();
    if all.is_empty() {
        let empty = note(skin, "empty", skin.say("No runs yet. Measure the same work twice to see which way is faster and which uses less energy."));
        return section(skin, "runs", "Runs", String::new(), vec![empty]);
    }
    let live = record.run.as_ref().map(|r| r.number);
    let shown = ui.comparison(&all);
    let mut list = col().key("list").role("group").label("Runs to compare").w(216.0);
    for run in &all {
        let (number, on) = (run.number, shown.iter().any(|r| r.number == run.number));
        let when = skin.say(&if live == Some(number) { "Now".to_owned() } else { short_time(run.began) });
        list = list.child(
            row()
                .key(format!("run{number}"))
                .role("checkbox")
                .label(format!("Compare run {number}"))
                .checked(on)
                .focusable(true)
                .w_full()
                .h(26.0)
                .px(8.0)
                .center_y()
                .gap(8.0)
                .radius(skin.corner().min(6.0))
                .fill(if on { skin.track } else { Color::TRANSPARENT })
                .hover(skin.hover)
                .on_press(move |ui: &mut Ui, _: &mut Tx| ui.compare(number))
                // The dot says a run is in the comparison; the fill only helps find it.
                .child(if on { mark(Mark::Dot, skin.accent) } else { el().key("mark").size(10.0, 10.0) })
                .child(text(skin.say(&format!("Run {number}"))).key("name").font(if on { skin.strong() } else { skin.body() }).color(skin.text).a11y_hidden())
                .child(row().key("when").grow(1.0).flex_basis(0.0).min_w(0.0).justify_end().child(text(format!("{when} · {}", duration(run.secs))).key("words").truncate().font(skin.small()).color(skin.dim).a11y_hidden())),
        );
    }
    let body = row().key("compare").w_full().items_start().gap(18.0).child(list).child(table(skin, &shown, live));
    let pick = note(skin, "pick", skin.say("Pick two runs to set them side by side."));
    section(skin, "runs", "Runs", String::new(), vec![body, pick])
}

/// One reading per line, a run per column, and how the newer differs from the older.
fn table(skin: &Skin, shown: &[&Run], live: Option<u32>) -> El {
    let cell = |key: &'static str, words: String, ink: Color, strong: bool| {
        row()
            .key(key)
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .justify_end()
            .child(text(words).key("words").truncate().font(if strong { skin.strong() } else { skin.body() }).color(ink))
    };
    let line = |key: String, name: &str, cells: Vec<El>| {
        row()
            .key(key)
            .w_full()
            .h(22.0)
            .center_y()
            .gap(10.0)
            .child(text(skin.say(name)).key("name").grow(1.4).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.dim))
            .children(cells)
    };
    let pair = (shown.len() == 2).then(|| (shown[0], shown[1]));
    let title = |run: &Run| skin.say(&if live == Some(run.number) { format!("Run {}, so far", run.number) } else { format!("Run {}", run.number) });
    let mut head: Vec<El> = shown.iter().zip(["a", "b"]).map(|(run, key)| cell(key, title(run), skin.text, true)).collect();
    head.extend(pair.map(|_| cell("change", skin.say("Change"), skin.dim, false)));
    let rule = if skin.is(Theme::Classic) { Color::BLACK } else { skin.hairline };
    let mut lines = col().key("table").role("table").label("Runs side by side").grow(1.0).flex_basis(0.0).min_w(0.0);
    lines = lines.child(line("head".into(), "", head).border_sides([0.0, 0.0, 1.0, 0.0], rule));
    for (name, read, words, change) in READINGS {
        let mut cells: Vec<El> = shown.iter().zip(["a", "b"]).map(|(run, key)| cell(key, words(read(run)), skin.text, false)).collect();
        if let Some((newer, older)) = pair {
            let (said, good) = differ(read(newer), read(older), change);
            cells.push(cell("change", skin.say(&said), if good { skin.good } else { skin.dim }, false));
        }
        lines = lines.child(line(name.into(), name, cells));
    }
    let busiest = |run: &Run| run.busiest().unwrap_or_else(|| "–".into());
    let mut cells: Vec<El> = shown.iter().zip(["a", "b"]).map(|(run, key)| cell(key, busiest(run), skin.text, false)).collect();
    cells.extend(pair.map(|_| el().key("change").grow(1.0).flex_basis(0.0)));
    lines.child(line("busiest".into(), "Busiest process", cells))
}

/// How `newer` differs from `older` in words, and whether that is the good kind of less.
fn differ(newer: f64, older: f64, change: Change) -> (String, bool) {
    if !newer.is_finite() || !older.is_finite() {
        return ("–".into(), false);
    }
    let (by, unit) = match change {
        Change::Degrees => (newer - older, "°"),
        _ if older == 0.0 => return ("–".into(), false),
        _ => ((newer - older) / older * 100.0, "%"),
    };
    match by.round() as i64 {
        0 => ("Same".into(), false),
        by if by < 0 => (format!("{}{unit} less", -by), change != Change::Plain),
        by => (format!("{by}{unit} more"), false),
    }
}

fn incidents(skin: &Skin, record: &Record) -> El {
    if record.incidents.is_empty() {
        let empty = note(skin, "empty", skin.say(
            "Nothing so far. An incident is written down when the CPU stays over 80%, the chip passes 90° or macOS runs short of memory, for ten seconds or more.",
        ));
        return section(skin, "incidents", "Incidents", String::new(), vec![empty]);
    }
    let lines = record.incidents.iter().enumerate().map(|(i, incident)| happening(skin, i, incident));
    section(skin, "incidents", "Incidents", String::new(), vec![col().key("list").w_full().children(lines)])
}

fn happening(skin: &Skin, at: usize, incident: &Incident) -> El {
    let Incident { trouble, began, secs, peak, culprit, ongoing } = incident;
    let sign = if *ongoing { mark(Mark::Alert, skin.bad) } else { mark(Mark::Dot, skin.dim.alpha(0.5)) };
    let mut detail = skin.say(&format!("{} · peak {}", duration(*secs), trouble.peak(known(*peak).unwrap_or(f32::NAN))));
    detail.extend(culprit.iter().map(|name| format!(" · {name}")));
    let when = skin.say(&if *ongoing { format!("Since {}", short_time(*began)) } else { short_time(*began) });
    row()
        .key(format!("incident{at}"))
        .w_full()
        .h(24.0)
        .center_y()
        .gap(8.0)
        .child(sign)
        .child(text(skin.say(trouble.words()[2])).key("what").w(100.0).font(skin.strong()).color(skin.text))
        .child(text(detail).key("detail").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.dim))
        .child(text(when).key("when").font(skin.body()).color(if *ongoing { skin.text } else { skin.dim }))
}
