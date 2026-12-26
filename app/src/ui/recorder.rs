//! The Recorder page: runs the user measures, set side by side, and trouble noticed on its own.

use rune::{Color, El, Tx, col, el, row, text};

use super::parts::{Mark, button, figure, main_button, mark, note, section};
use super::skin::Skin;
use super::skin::hex;
use super::{Ui, aqua, aqua_pages, readout};
use crate::engine::known;
use crate::frame::{Frame, degrees, duration, energy, percent, storage};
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

pub fn page(ui: &Ui, skin: &Skin, frame: &Frame) -> El {
    let record = &frame.record;
    if ui.viewed.is_some() {
        let label = readout::viewed_label(ui);
        let kept = if ui.active_saves_history() {
            format!("The latest 30 runs and incidents are saved on {label}.")
        } else {
            readout::server_history(ui)
        };
        let mut children = Vec::new();
        if record.run.is_some() || !record.runs.is_empty() {
            children.push(runs(ui, skin, record));
        }
        children.push(incidents(skin, record, &format!("Incidents on {label}")));
        children.push(note(skin, "kept", kept));
        return col().key("recorder").w_full().gap(skin.gap()).children(children);
    }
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
        .child(incidents(skin, record, "Incidents"))
        .child(note(skin, "kept", kept))
}

/// Starts a run, or stops the one that is on. The popover's is `compact`: a quieter
/// button that says how long the run has lasted, as there is no room to say so elsewhere.
pub fn measure_button(skin: &Skin, run: Option<&Run>, compact: bool) -> El {
    let on = run.is_some();
    let words = match run {
        Some(run) if compact => format!("Stop · {}", duration(run.secs)),
        Some(_) => "Stop measuring".into(),
        None if compact => "Measure".into(),
        None => "Start measuring".into(),
    };
    let act = move |ui: &mut Ui, _: &mut Tx| ui.measure(!on);
    let made = if compact { button(skin, "measure", &words, act) } else { main_button(skin, "measure", &words, act) };
    made.label(if on { "Stop measuring" } else { "Start measuring a run" })
}

fn measure(skin: &Skin, record: &Record) -> El {
    let words = match &record.run {
        Some(run) if skin.aqua_look() => aqua_pages::running(skin, run.number, duration(run.secs), short_time(run.began)),
        Some(run) => figure(skin, 24.0, &duration(run.secs).replace(' ', "\u{a0}"), [format!("Run {}", run.number), format!("Since {}", short_time(run.began))]),
        None => note(skin, "how", 
            "Start before a build, an export or a test, and stop when it ends. A run adds up its time, CPU, heat, energy and traffic.",
        ),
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
        let empty = note(skin, "empty", "No runs yet. Measure the same work twice to see which way is faster and which uses less energy.");
        return section(skin, "runs", "Runs", String::new(), vec![empty]);
    }
    let live = record.run.as_ref().map(|r| r.number);
    let shown = ui.comparison(&all);
    let aqua = skin.aqua_look();
    let mut list = col().key("list").role("group").label("Runs to compare").w(216.0);
    for run in &all {
        let (number, on) = (run.number, shown.iter().any(|r| r.number == run.number));
        let when = &if live == Some(number) { "Now".to_owned() } else { short_time(run.began) };
        list = list.child(
            row()
                .key(format!("run{number}"))
                .role("checkbox")
                .label(format!("Compare run {number}"))
                .checked(on)
                .focusable(true)
                .w_full()
                .h(if aqua { aqua::ROW } else { 26.0 })
                .px(8.0)
                .center_y()
                .gap(8.0)
                .radius(if aqua { 0.0 } else { skin.corner().min(6.0) })
                .fill(match on {
                    true if aqua => hex(aqua::CHOSEN),
                    true => skin.track,
                    false => Color::TRANSPARENT,
                })
                .hover(if aqua { Color::TRANSPARENT } else { skin.hover })
                .on_press(move |ui: &mut Ui, _: &mut Tx| ui.compare(number))
                // The dot says a run is in the comparison; the fill only helps find it.
                .children((!aqua).then(|| if on { mark(Mark::Dot, skin.accent) } else { el().key("mark").size(10.0, 10.0) }))
                .child(text(format!("Run {number}")).key("name").font(if on && !aqua { skin.strong() } else { skin.body() }).color(if on && aqua { Color::WHITE } else { skin.text }).a11y_hidden())
                .child(row().key("when").grow(1.0).flex_basis(0.0).min_w(0.0).justify_end().child(text(format!("{when} · {}", duration(run.secs))).key("words").truncate().font(skin.small()).color(if on && aqua { Color::WHITE } else { skin.dim }).a11y_hidden())),
        );
    }
    let pick = note(skin, "pick", "Pick two runs to set them side by side.");
    if aqua {
        // As tall as the comparison beside it: a heading and ten rows.
        let tall = 19.0 + aqua::ROW * (READINGS.len() + 1) as f32;
        let list = col().key("list-rows").w_full().grow(1.0).child(list.w_full()).shape_with(|size, _| aqua::striped(rune::Shape::new(), size, aqua::ROW, 0.0, &[]));
        let list = aqua::list_box(col().key("list-box").w(230.0).grow(1.0).h(tall).child(aqua::head(skin, "Run", false).w_full()).child(list));
        // In a narrow window the comparison goes under the list, which then has the whole width.
        let body = row().key("compare").w_full().items_start().flex_wrap().gap(12.0).child(list).child(table(skin, &shown, live));
        return aqua_pages::titled(skin, "runs", "Runs", vec![body, pick]);
    }
    let body = row().key("compare").w_full().items_start().gap(18.0).child(list).child(table(skin, &shown, live));
    section(skin, "runs", "Runs", String::new(), vec![body, pick])
}

/// One reading per line, a run per column, and how the newer differs from the older.
fn table(skin: &Skin, shown: &[&Run], live: Option<u32>) -> El {
    let cell = |key: &'static str, words: &str, ink: Color, strong: bool| {
        row()
            .key(key)
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .justify_end()
            .child(text(words.to_owned()).key("words").truncate().font(if strong { skin.strong() } else { skin.body() }).color(ink))
    };
    let line = |key: String, name: &str, cells: Vec<El>| {
        row()
            .key(key)
            .w_full()
            .h(22.0)
            .center_y()
            .gap(10.0)
            .child(text(name).key("name").grow(1.4).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.dim))
            .children(cells)
    };
    let pair = (shown.len() == 2).then(|| (shown[0], shown[1]));
    let title = |run: &Run| if live == Some(run.number) { format!("Run {}, so far", run.number) } else { format!("Run {}", run.number) };
    let mut head: Vec<El> = shown.iter().zip(["a", "b"]).map(|(run, key)| cell(key, &title(run), skin.text, true)).collect();
    head.extend(pair.map(|_| cell("change", "Change", skin.dim, false)));
    if skin.aqua_look() {
        let titles: Vec<String> = shown.iter().map(|run| title(run)).collect();
        let mut columns = vec![("Reading", 0.0, false)];
        columns.extend(titles.iter().map(|title| (title.as_str(), 116.0, true)));
        columns.extend(pair.map(|_| ("Change", 100.0, true)));
        let mut rows: Vec<Vec<(String, Color)>> = READINGS
            .iter()
            .map(|&(name, read, words, change)| {
                let mut cells = vec![(name.to_owned(), skin.text)];
                cells.extend(shown.iter().map(|run| (words(read(run)), skin.text)));
                cells.extend(pair.map(|(newer, older)| {
                    let (said, good) = differ(read(newer), read(older), change);
                    (said, if good { skin.good } else { skin.dim })
                }));
                cells
            })
            .collect();
        let mut last = vec![("Busiest process".to_owned(), skin.text)];
        last.extend(shown.iter().map(|run| (run.busiest().unwrap_or_else(|| "–".into()), skin.text)));
        last.extend(pair.map(|_| (String::new(), skin.text)));
        rows.push(last);
        let table = aqua_pages::grid(skin, "table", "Runs side by side", &columns, rows);
        return col().key("table-cell").grow(1000.0).flex_basis(0.0).min_w(430.0).child(table);
    }
    let rule = if skin.classic_look() { Color::BLACK } else { skin.hairline };
    let mut lines = col().key("table").role("table").label("Runs side by side").grow(1.0).flex_basis(0.0).min_w(0.0);
    lines = lines.child(line("head".into(), "", head).border_sides([0.0, 0.0, 1.0, 0.0], rule));
    for (name, read, words, change) in READINGS {
        let mut cells: Vec<El> = shown.iter().zip(["a", "b"]).map(|(run, key)| cell(key, &words(read(run)), skin.text, false)).collect();
        if let Some((newer, older)) = pair {
            let (said, good) = differ(read(newer), read(older), change);
            cells.push(cell("change", &said, if good { skin.good } else { skin.dim }, false));
        }
        lines = lines.child(line(name.into(), name, cells));
    }
    let busiest = |run: &Run| run.busiest().unwrap_or_else(|| "–".into());
    let mut cells: Vec<El> = shown.iter().zip(["a", "b"]).map(|(run, key)| cell(key, &busiest(run), skin.text, false)).collect();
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

fn incidents(skin: &Skin, record: &Record, title: &str) -> El {
    if record.incidents.is_empty() {
        let empty = note(skin, "empty",
            "Nothing so far. An incident is written down when the CPU stays over 80%, the chip passes 90° or memory runs short, for ten seconds or more.",
        );
        return section(skin, "incidents", title, String::new(), vec![empty]);
    }
    if skin.aqua_look() {
        let rows = record.incidents.iter().map(|i| {
            let when = if i.ongoing { format!("Since {}", short_time(i.began)) } else { short_time(i.began) };
            let peak = i.trouble.peak(known(i.peak).unwrap_or(f32::NAN));
            let ink = if i.ongoing { skin.bad } else { skin.text };
            let cells = [when, i.trouble.words()[2].into(), i.culprit.clone().unwrap_or_default(), duration(i.secs), peak];
            cells.map(|words| (words, ink)).to_vec()
        });
        let columns = [("Time", 130.0, false), ("Incident", 130.0, false), ("Busiest Process", 0.0, false), ("Lasted", 110.0, true), ("Peak", 90.0, true)];
        return aqua_pages::titled(skin, "incidents", title, vec![aqua_pages::grid(skin, "list", title, &columns, rows.collect())]);
    }
    let lines = record.incidents.iter().enumerate().map(|(i, incident)| happening(skin, i, incident));
    section(skin, "incidents", title, String::new(), vec![col().key("list").w_full().children(lines)])
}

fn happening(skin: &Skin, at: usize, incident: &Incident) -> El {
    let Incident { trouble, began, secs, peak, culprit, ongoing } = incident;
    let sign = if *ongoing { mark(Mark::Alert, skin.bad) } else { mark(Mark::Dot, skin.dim.alpha(0.5)) };
    let mut detail = format!("{} · peak {}", duration(*secs), trouble.peak(known(*peak).unwrap_or(f32::NAN)));
    detail.extend(culprit.iter().map(|name| format!(" · {name}")));
    let when = &if *ongoing { format!("Since {}", short_time(*began)) } else { short_time(*began) };
    row()
        .key(format!("incident{at}"))
        .w_full()
        .h(24.0)
        .center_y()
        .gap(8.0)
        .child(sign)
        .child(text(trouble.words()[2]).key("what").w(100.0).font(skin.strong()).color(skin.text))
        .child(text(detail).key("detail").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.dim))
        .child(text(when).key("when").font(skin.body()).color(if *ongoing { skin.text } else { skin.dim }))
}
