//! The pages as a Tiger app laid them out: Activity Monitor's table over a box of tabs, plain
//! labels ending in colons, and preferences down the middle of the window.

use std::rc::Rc;

use rune::{Color, El, Shape, ShapeGradient, Tx, col, el, row, text};

use super::aqua::{self, ROW};
use super::charts::{Fit, graph};
use super::pages::{app_key, by_cpu, disclosure, glance, memory_parts, more_count, series, server_meta, verdict};
use super::panel::{FOLD, gives_way, unfold};
use super::parts::{button, note, swatch, toggle};
use super::platinum::dent;
use super::skin::{Skin, hex};
use super::{Page, Ui, general, icons};
use crate::config::{HISTORY_HOURS, INTERVALS, Theme};
use crate::connections::{AppSummary, traffic};
use crate::engine::{Snapshot, Task, known};
use crate::frame::{Series, degrees, duration, ghz, hours, memory, percent, rate, rpm, storage, watts};

/// Greens and reds that can be read on grey, for readings a graph shows in brighter ones.
const GREEN: u32 = 0x0b7a0b;
const RED: u32 = 0xb01e12;

/// A reading: its name, what it says, and the colour that stands for it in the picture beside it,
/// as text and as a swatch.
type Fact = (&'static str, String, Option<(u32, Color)>);

fn per_second(v: f32) -> String { rate(v) + "/sec" }

/// What a page's box says beside its graph, in two columns.
fn facts(skin: &Skin, page: Page, s: &Snapshot) -> [Vec<Fact>; 2] {
    let [green, red, _] = aqua::INKS.map(hex);
    let plain = |name, value| (name, value, None);
    match page {
        Page::Cpu => [
            vec![("% User", percent(s.cpu_user), Some((GREEN, green))), ("% System", percent(s.cpu_system), Some((RED, red))), ("% Idle", percent(100.0 - s.cpu_usage), Some((0, Color::BLACK)))],
            vec![plain("Processes", s.task_total.to_string()), plain("Load", s.load.map(|v| format!("{v:.1}")).join("  ")), plain("Clock", ghz(s.cpu_mhz().unwrap_or(f32::NAN)))],
        ],
        Page::Gpu => [
            vec![("% In use", percent(s.gpu_usage), Some((GREEN, green))), plain("Clock", if s.gpu_usage == 0.0 { "Off".into() } else { ghz(s.gpu_mhz) })],
            vec![plain("Memory", memory(s.gpu_memory)), plain("Temperature", degrees(s.gpu_temp)), plain("Power", watts(s.gpu_watts))],
        ],
        Page::Memory => [
            vec![("App", memory(s.memory_app), Some((0, skin.series[0]))), ("Wired", memory(s.memory_wired), Some((0, skin.series[1]))), ("Compressed", memory(s.memory_compressed), Some((0, skin.series[2])))],
            vec![plain("Used", format!("{} of {}", memory(s.memory_used), memory(s.memory_total))), plain("Cached files", memory(s.memory_cached)), plain("Swap used", memory(s.swap_used))],
        ],
        Page::Sensors => [
            vec![("CPU", degrees(s.cpu_temp), Some((GREEN, green))), plain("GPU", degrees(s.gpu_temp))],
            vec![plain("Whole Mac", watts(s.system_watts)), plain("Fan", s.fans().iter().copied().reduce(f32::max).map_or("None".into(), |v| if v < 1.0 { "Off".into() } else { rpm(v) }))],
        ],
        Page::Network => [vec![("Data received", per_second(s.net_down), Some((GREEN, green))), ("Data sent", per_second(s.net_up), Some((RED, red)))], vec![]],
        Page::Disk => [
            vec![("Data read", per_second(s.disk_read), Some((GREEN, green))), ("Data written", per_second(s.disk_write), Some((RED, red)))],
            vec![plain("Available", storage(s.disk_free)), plain("Capacity", storage(s.disk_total))],
        ],
        Page::Battery => {
            let (charge, [state, left]) = glance(page, s);
            [vec![plain("Charge", charge), plain("Status", state), plain("Time", if left.is_empty() { "–".into() } else { left })], vec![]]
        }
        Page::Overview | Page::Recorder | Page::Servers | Page::MenuBar | Page::General => Default::default(),
    }
}

/// A name and its colon, ending where every other one does.
fn label(skin: &Skin, name: &str, wide: f32) -> El {
    row().key("label").w(wide).justify_end().child(text(format!("{name}:")).key("words").font(skin.body()).color(Color::BLACK))
}

fn column(skin: &Skin, key: &'static str, facts: Vec<Fact>, [name, value]: [f32; 2]) -> El {
    col().key(key).gap(3.0).children(facts.into_iter().map(|(title, words, mark)| {
        let ink = mark.map_or(Color::BLACK, |(ink, _)| hex(ink));
        row()
            .key(title)
            .h(19.0)
            .center_y()
            .gap(8.0)
            .child(label(skin, title, name))
            .child(row().key("value").w(value).child(text(words).key("words").font(skin.body()).color(ink)))
            .children(mark.map(|(_, color)| swatch(skin, color)))
    }))
}

/// A page's readings with its picture at the far end.
fn readings(skin: &Skin, page: Page, s: &Snapshot, picture: El) -> El {
    let [first, second] = facts(skin, page, s);
    row()
        .key("readings")
        .w_full()
        .center_y()
        .gap(18.0)
        .child(column(skin, "first", first, [92.0, 78.0]))
        .children((!second.is_empty()).then(|| column(skin, "second", second, [80.0, 86.0])))
        .child(el().key("picture-cell").grow(1.0).flex_basis(0.0).min_w(0.0).child(picture))
}

/// The top of a metric's own page: what it reads, then its graph across the whole box.
pub fn hero(skin: &Skin, page: Page, s: &Snapshot, picture: El) -> El {
    let [first, second] = facts(skin, page, s);
    let both = row()
        .key("facts")
        .w_full()
        .center()
        .gap(36.0)
        .child(column(skin, "first", first, [92.0, 78.0]))
        .children((!second.is_empty()).then(|| column(skin, "second", second, [84.0, 90.0])))
        .children((page == Page::Memory).then(|| aqua::pie(70.0, memory_parts(skin, s))));
    col().key("hero").w_full().gap(14.0).child(both).child(picture)
}

/// What the foot of the window says: how the Mac is, and what is being measured.
pub fn status(ui: &Ui) -> String {
    let Some(frame) = &ui.frame else { return String::new() };
    if let Some(secs) = ui.ago_secs() {
        return format!("Showing {} ago", duration(secs as f32));
    }
    let (_, words, detail) = verdict(frame);
    let run = frame.record.run.as_ref().map_or(String::new(), |run| format!(". Measuring run {} for {}", run.number, duration(run.secs)));
    format!("{words}. {detail}{run}")
}

/// Activity Monitor, in metal.
pub fn overview(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    col().key("overview").child(table(ui, skin, s)).child(el().key("air").h(10.0)).child(tabs(ui, skin, s))
}

const COLUMNS: [f32; 2] = [96.0, 118.0];
const ID: f32 = 84.0;

fn table(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    let by_memory = ui.by_memory;
    let [gone, bar] = aqua::scrolling(ui, "processes");
    let tasks = if by_memory { s.top_memory() } else { s.top_cpu() };
    let head = |name: &'static str, sorts: Option<bool>| {
        let on = sorts == Some(by_memory);
        let cell = aqua::head(skin, name, on);
        match sorts {
            Some(to) => dent(cell, [0.0; 4], 0.3).justify_end().role("button").label(format!("Sort by {name}")).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.by_memory = to),
            None => cell,
        }
    };
    let header = row()
        .key("head")
        .w_full()
        .h(17.0)
        .child(head("Process ID", None).w(ID))
        .child(head("Process Name", None).grow(1.0).flex_basis(0.0).min_w(0.0))
        .child(head("% CPU", Some(false)).w(COLUMNS[0]))
        .child(head("Real Memory", Some(true)).w(COLUMNS[1]))
        .children((bar > 0.0).then(|| head("", None).w(bar)));
    let words = |key: &'static str, words: String| text(words).key(key).truncate().font(skin.body()).color(Color::BLACK);
    let rows = tasks.iter().enumerate().map(|(i, task)| {
        row()
            .key(format!("task{i}"))
            .role("row")
            .label(format!("{}, {}, {}", task.name(), by_cpu(task), memory(task.memory)))
            .w_full()
            .h(ROW)
            .center_y()
            .child(row().key("id").w(ID).px(8.0).child(words("words", task.pid.to_string())))
            .child(
                row()
                    .key("name")
                    .grow(1.0)
                    .flex_basis(0.0)
                    .min_w(0.0)
                    .px(8.0)
                    .center_y()
                    .gap(6.0)
                    .child(icons::process(task, true))
                    .child(words("words", task.name()).grow(1.0).flex_basis(0.0).min_w(0.0)),
            )
            .child(row().key("cpu").w(COLUMNS[0]).px(8.0).justify_end().child(words("words", format!("{:.2}", task.cpu))))
            .child(row().key("memory").w(COLUMNS[1]).px(8.0).justify_end().child(words("words", memory(task.memory))))
    });
    let rows = aqua::scrolled(ui, "processes", false, col().key("rows").w_full().children(rows)).shape_with(move |size, _| {
        let name = size[0] - ID - COLUMNS[0] - COLUMNS[1] - bar;
        aqua::striped(Shape::new(), size, ROW, gone, &[bar + COLUMNS[1], COLUMNS[0], name])
    });
    aqua::list_box(col().key("table").role("table").label("Busiest processes").w_full().grow(1.0).flex_basis(0.0).min_h(100.0).child(header).child(rows))
}

fn tabs(ui: &Ui, skin: &Skin, s: &Snapshot) -> El {
    const TABS: [(Page, &str, &str); 6] = [
        (Page::Cpu, "CPU", "CPU Usage"),
        (Page::Memory, "System Memory", ""),
        (Page::Gpu, "GPU", "GPU Usage"),
        (Page::Sensors, "Temperature", "CPU Temperature"),
        (Page::Disk, "Disk Activity", "Data read and written"),
        (Page::Network, "Network", "Data received and sent"),
    ];
    let at = TABS.iter().position(|t| t.0 == ui.tab).unwrap_or(0);
    let group = aqua::segments(skin, "tabs", "What to show", &TABS.map(|t| t.1), at, |ui, at, _| ui.show_tab(TABS[at].0));
    let picture = if ui.tab == Page::Memory {
        row().key("pie-cell").w_full().h(82.0).center().child(aqua::pie(82.0, memory_parts(skin, s)))
    } else {
        let caption = TABS.into_iter().find(|t| t.0 == ui.tab).map_or("", |t| t.2);
        col()
            .key("graph-cell")
            .w_full()
            .items_center()
            .gap(4.0)
            .child(text(caption).key("caption").font(skin.small()).color(Color::BLACK))
            .child(graph(ui, skin, ui.tab.name(), series(ui.tab), Fit::Tile).h(66.0))
    };
    aqua::tab_view(group, readings(skin, ui.tab, s, picture))
}

/// A list with a heading over each of its `columns`, which are a name, a width and whether to keep
/// to the right. The one without a width takes what is left.
pub fn grid(skin: &Skin, key: &'static str, label: &str, columns: &[(&str, f32, bool)], rows: Vec<Vec<(String, Color)>>) -> El {
    let place = |cell: El, &(_, wide, right): &(&str, f32, bool)| {
        let cell = if wide > 0.0 { cell.w(wide) } else { cell.grow(1.0).flex_basis(0.0).min_w(0.0) };
        if right { cell.justify_end() } else { cell }
    };
    let heads = columns.iter().map(|column| place(aqua::head(skin, column.0, false), column));
    let widths: Vec<f32> = columns.iter().rev().map(|c| c.1).take_while(|&w| w > 0.0).collect();
    let rows = rows.into_iter().enumerate().map(|(i, cells)| {
        row().key(format!("row{i}")).role("row").w_full().h(ROW).center_y().children(cells.into_iter().zip(columns).enumerate().map(|(i, ((words, ink), column))| {
            place(row().key(format!("cell{i}")).px(8.0).child(text(words).key("words").truncate().font(skin.body()).color(ink)), column)
        }))
    });
    let body = col().key("rows").w_full().children(rows).shape_with(move |size, _| aqua::striped(Shape::new(), size, ROW, 0.0, &widths));
    aqua::list_box(col().key(key).role("table").label(label.to_owned()).w_full().child(row().key("head").w_full().children(heads)).child(body))
}

/// A process list with two right-aligned readings, in a striped pane under a heading.
pub fn tasks(skin: &Skin, key: &'static str, cols: [&str; 2], list: &[Task], read: fn(&Task) -> [String; 2]) -> El {
    const WIDE: f32 = 104.0;
    let header = row()
        .key("head")
        .w_full()
        .h(17.0)
        .child(aqua::head(skin, "Process Name", false).grow(1.0).flex_basis(0.0).min_w(0.0))
        .child(aqua::head(skin, cols[0], false).w(WIDE).justify_end())
        .child(aqua::head(skin, cols[1], false).w(WIDE).justify_end());
    let words = |key: &'static str, words: String| text(words).key(key).truncate().font(skin.body()).color(Color::BLACK);
    let rows = list.iter().enumerate().map(|(i, task)| {
        let [a, b] = read(task);
        row()
            .key(format!("task{i}"))
            .role("row")
            .label(format!("{}, {a}, {b}", task.name()))
            .w_full()
            .h(ROW)
            .center_y()
            .child(
                row()
                    .key("name")
                    .grow(1.0)
                    .flex_basis(0.0)
                    .min_w(0.0)
                    .px(8.0)
                    .center_y()
                    .gap(6.0)
                    .child(icons::process(task, true))
                    .child(words("words", task.name()).grow(1.0).flex_basis(0.0).min_w(0.0)),
            )
            .child(row().key("a").w(WIDE).px(8.0).justify_end().child(words("words", a)))
            .child(row().key("b").w(WIDE).px(8.0).justify_end().child(words("words", b)))
    });
    let body = col().key("rows").w_full().children(rows).shape_with(|size, _| aqua::striped(Shape::new(), size, ROW, 0.0, &[WIDE, WIDE]));
    titled(skin, key, "Busiest processes", vec![aqua::list_box(col().key("table").role("table").label("Busiest processes").w_full().child(header).child(body))])
}

/// A heading in plain type over something that has a frame of its own.
pub fn titled(skin: &Skin, key: &'static str, title: &str, inside: Vec<El>) -> El {
    let title = text(title.to_owned()).key("title").font(skin.font(13.0, 400.0)).color(hex(0x262626));
    col().key(key).role("group").w_full().gap(6.0).child(title).children(inside)
}

/// Aqua's Apps section on the Network page: segmented period picker beside the heading, over a white pane.
pub fn apps(ui: &Ui, skin: &Skin, list: &[AppSummary], picker: Option<El>, max_apps: usize, max_servers: usize) -> El {
    const SERVERS: f32 = 84.0;
    const BYTES: f32 = 84.0;
    let head = row()
        .key("head")
        .w_full()
        .center_y()
        .gap(12.0)
        .child(text("Apps").key("title").font(skin.font(13.0, 400.0)).color(hex(0x262626)))
        .child(el().key("space").grow(1.0))
        .children(picker);
    let body = if list.is_empty() {
        aqua::list_box(row().key("empty").w_full().px(10.0).py(8.0).child(note(skin, "words", "No connections recorded in this period.")))
    } else {
        let header = row()
            .key("head")
            .w_full()
            .h(17.0)
            .child(aqua::head(skin, "App", false).grow(1.0).flex_basis(0.0).min_w(0.0))
            .child(aqua::head(skin, "Servers", false).w(SERVERS).justify_end())
            .child(aqua::head(skin, "Down", false).w(BYTES).justify_end())
            .child(aqua::head(skin, "Up", false).w(BYTES).justify_end());
        let mut rows = Vec::new();
        for (i, app) in list.iter().take(max_apps).enumerate() {
            let open = ui.open_apps.contains(&app.name);
            let name = app.name.clone();
            let servers_text = app.server_words();
            let (down, up) = (traffic(app.down), traffic(app.up));
            let label = format!("{}, {servers_text}, {down} down, {up} up", app.name);
            let stripe = if i % 2 == 1 { hex(0xedf3fe) } else { Color::WHITE };
            let app_row = row()
                .key(app_key(&app.name))
                .role("button")
                .label(label)
                .checked(open)
                .focusable(true)
                .w_full()
                .h(ROW)
                .center_y()
                .fill(stripe)
                .press(Color::BLACK.alpha(0.08))
                .press_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
                .on_press(move |ui: &mut Ui, _: &mut Tx| ui.toggle_app(name.clone()))
                .child(
                    row()
                        .key("name")
                        .grow(1.0)
                        .flex_basis(0.0)
                        .min_w(0.0)
                        .px(8.0)
                        .center_y()
                        .gap(6.0)
                        .child(disclosure(open, hex(0x4c4c4c)))
                        .child(text(app.name.clone()).key("words").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(if open { skin.strong() } else { skin.body() }).color(Color::BLACK).a11y_hidden()),
                )
                .child(row().key("servers").w(SERVERS).h_full().px(8.0).center_y().justify_end().border_sides([0.0, 0.0, 0.0, 1.0], hex(0xd9d9d9)).child(text(servers_text).key("words").font(skin.small()).color(skin.dim).a11y_hidden()))
                .child(row().key("down").w(BYTES).h_full().px(8.0).center_y().justify_end().border_sides([0.0, 0.0, 0.0, 1.0], hex(0xd9d9d9)).child(text(down).key("words").font(skin.body()).color(Color::BLACK).a11y_hidden()))
                .child(row().key("up").w(BYTES).h_full().px(8.0).center_y().justify_end().border_sides([0.0, 0.0, 0.0, 1.0], hex(0xd9d9d9)).child(text(up).key("words").font(skin.body()).color(Color::BLACK).a11y_hidden()));
            rows.push(app_row);
            if open {
                let mut sub = Vec::new();
                for (j, server) in app.servers.iter().take(max_servers).enumerate() {
                    let addr = server.address();
                    let meta = server_meta(server);
                    let (s_down, s_up) = (traffic(server.down), traffic(server.up));
                    let left = col()
                        .key("server")
                        .grow(1.0)
                        .flex_basis(0.0)
                        .min_w(0.0)
                        .pl(24.0)
                        .pr(8.0)
                        .gap(1.0)
                        .child(text(addr.clone()).key("addr").truncate().font(skin.body()).color(Color::BLACK))
                        .children((!meta.is_empty()).then(|| text(meta.clone()).key("meta").truncate().font(skin.small()).color(skin.dim)));
                    sub.push(
                        row()
                            .key(format!("srv{j}"))
                            .role("row")
                            .label(format!("{addr}, {meta}, {s_down} down, {s_up} up"))
                            .w_full()
                            .py(3.0)
                            .items_start()
                            .border_sides([if j > 0 { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0], hex(0xe3e7ee))
                            .child(left)
                            .child(row().key("down").w(BYTES).px(8.0).justify_end().child(text(s_down).key("words").font(skin.body()).color(Color::BLACK)))
                            .child(row().key("up").w(BYTES).px(8.0).justify_end().child(text(s_up).key("words").font(skin.body()).color(Color::BLACK))),
                    );
                }
                if app.servers.len() > max_servers {
                    sub.push(
                        row()
                            .key("more-servers")
                            .w_full()
                            .pl(24.0)
                            .pr(8.0)
                            .py(3.0)
                            .child(note(skin, "words", format!("and {} more", app.servers.len() - max_servers))),
                    );
                }
                rows.push(
                    col()
                        .key(format!("{}-servers", app_key(&app.name)))
                        .w_full()
                        .fill(hex(0xf5f7fa))
                        .border_sides([1.0, 0.0, 1.0, 0.0], hex(0xd9d9d9))
                        .children(sub),
                );
            }
        }
        if list.len() > max_apps {
            rows.push(
                row()
                    .key("more-apps")
                    .w_full()
                    .px(8.0)
                    .py(4.0)
                    .fill(Color::WHITE)
                    .border_sides([1.0, 0.0, 0.0, 0.0], hex(0xe0e0e0))
                    .child(note(skin, "words", more_count(list.len() - max_apps, "app", "apps"))),
            );
        }
        aqua::list_box(col().key("table").role("table").label("Apps").w_full().child(header).children(rows))
    };
    col().key("apps").role("group").label("Apps").w_full().gap(6.0).child(head).child(body)
}

/// What the run that is on has come to.
pub fn running(skin: &Skin, number: u32, lasted: String, since: String) -> El {
    col()
        .key("running")
        .gap(3.0)
        .child(text(format!("Measuring run {number}: {lasted}")).key("words").font(skin.font(13.0, 400.0)).color(Color::BLACK))
        .child(note(skin, "since", format!("Started at {since}.")))
}

/// The welcome window's switches.
pub fn set_up(ui: &Ui, skin: &Skin) -> Vec<El> {
    let (on, login) = (ui.save_choice, ui.login.is_enabled());
    let about = |key: &'static str, words: String| row().key(key).w_full().pl(21.0).child(note(skin, "words", words));
    let mut all = vec![
        check(skin, "save", "Save history on this Mac", on, move |ui, _| ui.save_choice = !on),
        about("save-about", format!("Keeps the last {}, with the names of busy processes and the servers each app connects to. Nothing leaves your Mac.", hours(ui.config.history_hours))),
        check(skin, "login", "Open SpO2 at login", login, move |ui, _| general::set_login(ui, !login)),
    ];
    all.extend(general::login_trouble(ui).map(|words| about("login-trouble", words.into())));
    all
}

/// A line of preferences: what it is about, up to the middle, and the control after it.
fn preference(skin: &Skin, key: &'static str, name: &str, control: El) -> El {
    let name = if name.is_empty() { String::new() } else { format!("{name}:") };
    row()
        .key(key)
        .w_full()
        .items_start()
        .gap(8.0)
        .child(row().key("label").w(LABELS).min_h(21.0).center_y().justify_end().child(text(name).key("words").font(skin.font(13.0, 400.0)).color(Color::BLACK)))
        .child(col().key("control").grow(1.0).flex_basis(0.0).min_w(0.0).min_h(21.0).justify_center().gap(4.0).child(control))
}

/// How far in a preference's control starts.
const LABELS: f32 = 190.0;

fn check(skin: &Skin, key: &'static str, name: &str, on: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let words = text(name.to_owned()).key("words").font(skin.font(13.0, 400.0)).color(Color::BLACK).a11y_hidden();
    // The words are part of it, so holding them holds the box.
    toggle(skin, key, name, on, act).self_start().radius(0.0).center_y().gap(7.0).child(words)
}

pub fn general(ui: &Ui, skin: &Skin) -> El {
    let small = |key: &'static str, words: String| row().key(key).w_full().pl(LABELS + 8.0).child(note(skin, "words", words).max_w(330.0));
    let line = aqua::score;
    let theme = Theme::ALL.iter().position(|&t| t == ui.config.theme).unwrap_or(0);
    let themes = aqua::popup(skin, "theme", "Appearance", Theme::ALL.map(|t| t.name().to_owned()).to_vec(), theme, 170.0, |ui, at, tx| ui.set_theme(Theme::ALL[at], tx));
    let on = ui.config.save_history == Some(true);
    // Values set in the file are on offer too.
    let with = |mut all: Vec<u32>, set: u32| {
        if !all.contains(&set) {
            all.push(set);
            all.sort_unstable();
        }
        let at = all.iter().position(|&v| v == set).unwrap_or(0);
        (all, at)
    };
    let (lengths, length) = with(HISTORY_HOURS.to_vec(), ui.config.history_hours);
    let (paces, pace) = with(INTERVALS.to_vec(), ui.config.interval_secs);
    let keep = aqua::popup(skin, "length", "Keep history for", lengths.iter().map(|&h| hours(h)).collect(), length, 170.0, move |ui, at, _| {
        ui.edit(|c| c.history_hours = lengths[at]);
        ui.rewind_day(None);
    });
    let names = paces.iter().map(|&secs| if secs == 1 { "1 second".into() } else { format!("{secs} seconds") }).collect();
    let pace = aqua::popup(skin, "pace", "Update every", names, pace, 170.0, move |ui, at, _| ui.edit(|c| c.interval_secs = paces[at]));
    let login = ui.login.is_enabled();
    let notify = general::notify_on(ui);
    let mut form = vec![
        preference(skin, "theme-row", "Appearance", themes),
        line("line1"),
        preference(skin, "save-row", "History", check(skin, "save", "Save history on this Mac", on, move |ui, _| ui.edit(|c| c.save_history = Some(!on)))),
        small("save-about", format!(
            "Includes the names of busy processes and the servers each app connects to. Nothing leaves your Mac.{}",
            if on { " Turning this off deletes what was saved." } else { "" },
        )),
        preference(skin, "keep-row", "Keep history for", keep),
        line("line2"),
        preference(skin, "pace-row", "Update every", pace),
        small("pace-about", "A slower pace uses less power.".into()),
        preference(skin, "login-row", "Startup", check(skin, "login", "Open SpO2 at login", login, move |ui, _| general::set_login(ui, !login))),
    ];
    form.extend(general::login_trouble(ui).map(|words| small("login-trouble", words.into())));
    form.push(preference(skin, "notify-row", "Notifications", check(skin, "notify", "Notify me of trouble", notify, move |ui, _| general::set_notify(ui, !notify))));
    form.push(small("notify-about", general::NOTIFY_ABOUT.into()));
    form.extend(general::notify_trouble(ui).map(|words| small("notify-trouble", words.into())));
    form.push(line("line3"));
    let version = concat!("SpO2 ", env!("CARGO_PKG_VERSION"));
    form.push(
        row()
            .key("foot")
            .w_full()
            .center_y()
            .child(text(version).key("version").font(skin.body()).color(skin.dim))
            .child(el().key("space").grow(1.0))
            .child(button(skin, "quit", "Quit SpO2", |_: &mut Ui, tx: &mut Tx| tx.quit())),
    );
    col().key("general").w(560.0).self_center().pt(14.0).gap(14.0).children(form)
}

/// How long a picked item goes out for, then is lit again, before it acts. Tiger blinked once.
const BLINK: f64 = 0.08;

/// The item of the popover's menu that was picked.
pub struct Picked {
    key: String,
    act: Rc<dyn Fn(&mut Ui)>,
    at: f64,
    out: bool,
}

impl Ui {
    /// Steps the picked item through its blink, and then does what it says. For the popover's `poll`.
    pub fn blink(&mut self, clock: f64, tx: &mut Tx) -> bool {
        if let Some(picked) = self.picked_item.take_if(|p| clock >= p.at + 2.0 * BLINK) {
            (picked.act)(self);
            return true;
        }
        let Some(picked) = &mut self.picked_item else { return false };
        let out = clock < picked.at + BLINK;
        tx.wake_at(picked.at + if out { BLINK } else { 2.0 * BLINK });
        std::mem::replace(&mut picked.out, out) != out
    }
}

/// The gel beside a reading. Its length glides to each new one and then rests.
fn gel(ui: &Ui, page: Page, s: &Snapshot) -> El {
    let total = |s: &Snapshot| series(page).iter().filter_map(|x| known(x.read(s))).sum::<f32>();
    let share = match page {
        Page::Battery => s.battery_percent / 100.0,
        Page::Sensors => (s.cpu_temp - 30.0) / 70.0,
        // Rates have no full, so theirs is the most of the last few minutes, of the samples with both.
        Page::Network | Page::Disk => {
            let both = |s: &Snapshot| known(series(page).iter().map(|x| x.read(s)).sum());
            total(s) / ui.frame.iter().flat_map(|f| (0..f.samples()).filter_map(|back| both(f.back(back)))).fold(1.0, f32::max)
        }
        _ => total(s) / 100.0,
    };
    let color = if page == Page::Sensors && s.cpu_temp > 85.0 { hex(0xd8342a) } else { hex(0x3f8fee) };
    let trough = Shape::new().rounded_rect([0.0, 0.0, 58.0, 11.0], 5.5, hex(0x858585)).rounded_rect_gradient([1.0, 1.0, 56.0, 9.0], 4.5, ShapeGradient::vertical(hex(0xc4c4c4), hex(0xfafafa)));
    let glass = Shape::new().rect_gradient([0.0, 0.0, 58.0, 11.0], ShapeGradient::linear([0.0, 0.0], [0.0, 11.0], [(0.0, color.mix(Color::WHITE, 0.45)), (0.5, color), (1.0, color.mix(Color::WHITE, 0.5))]));
    let striped = (-1..7).map(|i| 11.0 * i as f32).fold(glass, |shape, x| shape.fill(vec![[x + 6.05, 0.0], [x + 11.05, 0.0], [x + 5.0, 11.0], [x, 11.0]], Color::WHITE.alpha(0.3)));
    let drawn = striped.rect_gradient([0.0, 0.0, 58.0, 5.06], ShapeGradient::vertical(Color::WHITE.alpha(0.75), Color::WHITE.alpha(0.18)));
    let full = (56.0 * share.clamp(0.0, 1.0)).max(9.0);
    el().key("gel-bar").size(58.0, 11.0).shape(trough).child(el().key("gel").absolute(1.0, 1.0).h(9.0).animated_width(full, FOLD).clip_rounded(4.5).shape(drawn))
}

fn item(ui: &Ui, skin: &Skin, key: &str, picture: Option<El>, name: &str, value: String) -> El {
    let out = ui.picked_item.as_ref().filter(|p| p.key == key).map(|p| p.out);
    let look = |lit: bool| if lit { (hex(aqua::CHOSEN), Color::WHITE) } else { (Color::TRANSPARENT, Color::BLACK) };
    // A picked one takes no notice of the pointer.
    let ((fill, ink), (hover, hover_ink)) = (look(out == Some(false)), look(out != Some(true)));
    let words = |key: &'static str, words: String| text(words).key(key).truncate().font(skin.font(13.0, 400.0)).color(ink).group_color(hover_ink).a11y_hidden();
    row()
        .key(key.to_owned())
        .role("button")
        .label(if value.is_empty() { name.to_owned() } else { format!("{name}: {value}") })
        .focusable(true)
        .hover_group()
        .fill(fill)
        .hover_fill(hover)
        .w_full()
        .h(20.0)
        .px(14.0)
        .center_y()
        .gap(8.0)
        .children(picture)
        .child(words("name", name.to_owned()).grow(1.0).flex_basis(0.0).min_w(0.0))
        .child(words("value", value))
}

/// An item that blinks when it is picked, and then does `act`.
pub fn action(ui: &Ui, skin: &Skin, key: &str, picture: Option<El>, name: &str, value: String, act: impl Fn(&mut Ui) + 'static) -> El {
    let (id, act) = (key.to_owned(), Rc::new(act));
    item(ui, skin, key, picture, name, value).on_press(move |ui: &mut Ui, tx: &mut Tx| {
        ui.picked_item.get_or_insert_with(|| Picked { key: id.clone(), act: act.clone(), at: tx.clock(), out: true });
    })
}

/// The popover: a menu, whose readings open where they stand.
pub fn menu(ui: &Ui, skin: &Skin, body: El, s: &Snapshot) -> El {
    let grey = |key: &'static str, said: String| row().key(key).w_full().h(20.0).px(14.0).center_y().child(text(said).key("words").truncate().font(skin.font(13.0, 400.0)).color(hex(0x707070)));
    let Some(frame) = &ui.frame else { return body };
    let (_, state, detail) = verdict(frame);
    let state = ui.ago_secs().map_or(format!("{state}. {detail}"), |secs| format!("Showing {} ago", duration(secs as f32)));
    let mut pages = vec![Page::Cpu, Page::Memory, Page::Gpu, Page::Sensors, Page::Network, Page::Disk];
    pages.extend(Page::Battery.present(s).then_some(Page::Battery));
    let readings = pages.into_iter().map(|page| {
        let value = match page {
            Page::Network => format!("↓ {}   ↑ {}", rate(s.net_down), rate(s.net_up)),
            Page::Disk => format!("R {}   W {}", rate(s.disk_read), rate(s.disk_write)),
            Page::Sensors => format!("{}, {}", degrees(s.cpu_temp), watts(s.system_watts)),
            _ => glance(page, s).0,
        };
        let name = if page == Page::Sensors { "Heat" } else { page.name() };
        unfold(ui, skin, page, item(ui, skin, name, Some(aqua::icon(page, 16.0)), name, value).child(gel(ui, page, s)), s)
    });
    let tasks = s.top_cpu().iter().take(5).enumerate().filter(|(_, t)| known(t.cpu).is_some()).map(|(i, task)| {
        action(ui, skin, &format!("task{i}"), Some(icons::process(task, true)), &task.name(), by_cpu(task), |ui| (ui.open_window)(Page::Overview))
    });
    let run = frame.record.run.as_ref();
    let measuring = run.is_some();
    let measure = action(ui, skin, "measure", None, if measuring { "Stop Measuring" } else { "Start Measuring" }, run.map_or(String::new(), |r| duration(r.secs)), move |ui| ui.measure(!measuring));
    let body = body
        .child(grey("state", state))
        .child(row().key("graph-row").w_full().px(14.0).py(3.0).child(graph(ui, skin, "cpu", &[Series::Cpu], Fit::Tile).h(48.0)))
        .children(readings)
        .child(gives_way(ui, s, col().key("list").w_full().child(aqua::menu_line("line1")).child(grey("busiest", "Busiest Processes".into())).children(tasks)))
        .child(aqua::menu_line("line2"))
        .child(measure)
        .child(action(ui, skin, "open", None, "Open SpO2", String::new(), |ui| (ui.open_window)(Page::Overview)))
        .child(action(ui, skin, "settings", None, "Menu Bar Preferences…", String::new(), |ui| (ui.open_window)(Page::MenuBar)));
    aqua::menu(body)
}
