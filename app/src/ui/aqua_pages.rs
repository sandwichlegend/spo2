//! The pages as a Tiger app laid them out: iTunes' screen over its lists, and preferences down the
//! middle of the window.

use rune::{Color, Cx, El, Shape, Tx, col, el, row, text};

use super::aqua::{self, ROW};
use super::charts::{Fit, graph};
use super::pages::{app_key, disclosure, more_count, server_meta, waiting};
use super::parts::{Mark, button, mark, note, toggle};
use super::readout::{self, APP_PAGES, DISK, Leads, Line, Moment, NET, Reach, Seat, Sign, chooses, lets_down, moment, seats, that_fit, viewed_label};
use super::skin::{Skin, hex};
use super::{Page, Ui, aqua_lcd, general, icons, menu};
use crate::config::{HISTORY_HOURS, INTERVALS, MemoryView, Theme};
use crate::connections::{AppSummary, traffic};
use crate::engine::{Snapshot, Task};
use crate::frame::{Frame, Series, duration, hours, memory, per_second};
use crate::times::clock_time;

/// The room at the sides of the window's pages.
const EDGE: f32 = 16.0;
/// The line between the screen and the lists, and the least room those have.
const LINE: f32 = 45.0;
const LISTS: f32 = 208.0;
/// The metal under the lists.
const FOOT: f32 = 23.0;
/// A row of the overview's process list, and the heading over it.
const TASK: f32 = 21.0;
const HEADING: f32 = 17.0;

/// Words pressed into the metal.
fn pressed(words: El) -> El { words.text_shadow(0.0, 1.0, 0.0, Color::WHITE.alpha(0.6)) }

pub fn plain(skin: &Skin, words: &str) -> El { text(words.to_owned()).key("words").font(skin.font(11.0, 400.0)).color(Color::BLACK).a11y_hidden() }

/// The computers to choose from: a pill of segments, or this Mac's name when it is the only one.
fn switcher(ui: &Ui, skin: &Skin, compact: bool, room: f32) -> El {
    let this = (!compact).then(|| aqua::icon(Page::Overview, 16.0));
    let total = ui.config.servers.len();
    if total == 0 {
        return row().key("computer").center_y().gap(6.0).children(this).child(pressed(text("This Mac").key("name").font(skin.font(13.0, 700.0)).color(Color::BLACK)));
    }
    let pad = if compact { 9.0 } else { 13.0 };
    let longest = if compact { 58.0 } else { 90.0 };
    let most = match compact {
        true if total > 3 => 2,
        true => total,
        false => that_fit(ui, room, [104.0, pad * 2.0 + 15.0, 6.6, longest]),
    };
    let (shown, rest) = seats(ui, most);
    let gap = if compact { 5.0 } else { 6.0 };
    let last = shown.len();
    let on = ui.viewed.is_none();
    let mac = row().key("seg-mac").px(pad).gap(gap).children(this.map(|icon| icon.ml(-3.0))).child(plain(skin, "This Mac"));
    let mut pill = row().key("switcher").role("radiogroup").label("Computer").center_y().child(chooses(aqua::segment(mac, [true, false], on), None, on, "This Mac".into()));
    for (at, Seat { name, label, help, color, reach, on }) in shown.into_iter().enumerate() {
        let ball = aqua::orb(if compact { 8.0 } else { 9.0 }, (reach != Reach::Offline).then(|| color.unwrap_or(hex(0x9a9a9a)))).opacity(if reach == Reach::Connecting { 0.45 } else { 1.0 });
        let words = plain(skin, &label).max_w(longest).truncate().color(hex(if reach == Reach::Offline && !on { 0x5e5e5e } else { 0 }));
        let made = row().key(format!("seg-{name}")).help(help.clone()).px(pad).gap(gap).child(ball).child(words);
        pill = pill.child(chooses(aqua::segment(made, [false, at + 1 == last && rest.is_empty()], on), Some(name), on, help));
    }
    if !rest.is_empty() {
        let made = row().key("seg-more").px(pad).gap(5.0).child(plain(skin, "More")).child(aqua::lets_down());
        pill = pill.child(lets_down(aqua::segment(made, [false, true], false), rest));
    }
    pill
}

/// The pages about the app itself, in the same place.
fn app_pages(ui: &Ui, skin: &Skin) -> El {
    let all = APP_PAGES.into_iter().enumerate().map(|(at, page)| {
        let on = ui.page == page;
        aqua::segment(row().key(page.name()).px(13.0).child(plain(skin, page.name())), [at == 0, at + 1 == APP_PAGES.len()], on)
            .role("tab")
            .label(page.name())
            .checked(on)
            .focusable(true)
            .on_press(move |ui: &mut Ui, _: &mut Tx| ui.go(page))
    });
    row().key("app-pages").role("tablist").label("App pages").center_y().children(all)
}

pub fn status(ui: &Ui, skin: &Skin, compact: bool) -> El {
    let words = |words: String| pressed(text(words).key("words").font(skin.font(11.0, 400.0)).color(Color::BLACK));
    let made = row().key("status").role("status").center_y().gap(6.0);
    match moment(ui) {
        Moment::Offline => made.label("Offline").child(words("Offline".into())),
        Moment::Connecting => made.label("Connecting").child(words("Connecting…".into())),
        Moment::Live => made.label("Live").child(aqua::orb(if compact { 8.0 } else { 9.0 }, Some(hex(0x3dbb2f)))).child(words("Live".into())),
        Moment::Past(at) => {
            let at = clock_time(at, !compact);
            let made = made.label(format!("Showing {at}")).children((!compact).then(|| aqua::icon(Page::Recorder, 16.0))).child(words(at));
            if ui.held.is_some() { made.role("button").focusable(true).on_press(|ui: &mut Ui, _: &mut Tx| ui.hold(None)) } else { made }
        }
    }
}

fn measure(ui: &Ui, skin: &Skin) -> El {
    let run = ui.frame.as_ref().and_then(|f| f.record.run.as_ref());
    let on = run.is_some();
    let words = run.map_or_else(|| "Measure".into(), |r| format!("Stop · {}", duration(r.secs)));
    let made = aqua::push(row().key("measure").center().gap(6.0), false).role("button").label(if on { "Stop measuring" } else { "Measure" }).child(aqua::orb(9.0, Some(hex(0xf0382e)))).child(plain(skin, &words));
    if ui.viewed.is_some() {
        made.opacity(0.45).disabled(true).help("Measure runs on this Mac only")
    } else {
        made.focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.measure(!on))
    }
}

/// Tiger's Action button: lets down the pages about the app.
fn gear(compact: bool) -> El {
    aqua::push(row().key("settings").center().gap(4.0), false)
        .px(9.0)
        .role("button")
        .label("Settings")
        .help("Settings")
        .focusable(true)
        .child(icons::symbol("gearshape.fill", 12.0, hex(0x444444)))
        .child(aqua::lets_down())
        .on_press(move |ui: &mut Ui, tx: &mut Tx| {
            menu::open(ui, tx, "settings", APP_PAGES.map(|page| page.name().to_owned()).into(), None, move |ui, at, _| {
                if compact { ui.open_in_window(APP_PAGES[at]) } else { ui.go(APP_PAGES[at]) }
            });
        })
}

/// What stands beside the window's buttons.
pub fn header(ui: &Ui, skin: &Skin, cx: &Cx<Ui>) -> El {
    let app_page = APP_PAGES.contains(&ui.page);
    let back = (ui.page != Page::Overview).then(|| {
        let arrow = el().key("arrow").size(6.0, 9.0).mx(1.0).a11y_hidden().shape(Shape::new().fill(vec![[6.0, 0.0], [6.0, 9.0], [0.0, 4.5]], hex(0x333333)));
        aqua::segment(row().key("back").w(29.0).child(arrow), [true, true], false).role("button").label("Overview").help("Overview").focusable(true).on_press(|ui: &mut Ui, _: &mut Tx| ui.go(Page::Overview))
    });
    let room = cx.window_size().0 - 400.0 - if back.is_some() { 42.0 } else { 0.0 };
    row()
        .key("header")
        .pl(88.0)
        .pr(EDGE)
        .gap(13.0)
        .children(back)
        .child(if app_page { app_pages(ui, skin) } else { switcher(ui, skin, false, room) })
        .child(el().key("drag").grow(1.0).h_full().window_drag_only().on_double_press(|_: &mut Ui, tx: &mut Tx| tx.minimize()))
        .children((!app_page).then(|| status(ui, skin, false).mr(3.0)))
        .child(measure(ui, skin))
        .child(gear(false))
}

/// The name of a window with nothing else beside its buttons.
pub fn title(skin: &Skin, name: &str) -> El {
    row().key("header").justify_center().window_drag_only().child(pressed(text(name.to_owned()).key("name").font(skin.font(13.0, 400.0)).color(if skin.active { Color::BLACK } else { hex(0x6e6e6e) })))
}

/// The line between the screen and the lists.
fn line(ui: &Ui, skin: &Skin, frame: &Frame, compact: bool) -> El {
    let Line { sign, what, detail, leads } = readout::line(ui, frame);
    let next = leads.map(|leads| {
        let words = if matches!(leads, Leads::Live) { if compact { "Live" } else { "Back to Live" } } else { "Review" };
        aqua::push(row().key("review").center(), false).px(if compact { 10.0 } else { 14.0 }).role("button").label(words).focusable(true).child(plain(skin, words)).on_press(move |ui: &mut Ui, _: &mut Tx| leads.go(ui, compact))
    });
    let side = if compact { 17.0 } else { 20.0 };
    row()
        .key("line")
        .w_full()
        .h(if compact { 36.0 } else { LINE })
        .px(if compact { 2.0 } else { 7.0 })
        .center_y()
        .gap(if compact { 6.0 } else { 8.0 })
        .child(match sign {
            Sign::Clock => aqua::icon(Page::Recorder, side),
            Sign::Alert => mark(Mark::Alert, skin.bad),
            Sign::Check => aqua::orb(9.0, Some(hex(0x3dbb2f))),
        })
        .children(what.map(|words| pressed(text(words).key("what").font(skin.font(11.0, 700.0)).color(Color::BLACK))))
        .child(pressed(text(detail).key("detail").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.font(11.0, 400.0)).color(hex(0x2a2a2a))))
        .children(next)
}

/// The line on a server's pages where this Mac's have the saved history.
pub fn server_history(ui: &Ui, skin: &Skin) -> El { row().key("server-note").w_full().px(1.0).child(note(skin, "words", readout::server_history(ui))) }

/// Network or disk: its last minutes on white, and both rates.
pub fn traffic_part(ui: &Ui, skin: &Skin, page: Page, series: &'static [Series], [a, b]: [(&'static str, f32); 2], compact: bool) -> El {
    let inks = [hex(0x1c5fb8), hex(0xa34a00)];
    let size = if compact { 10.0 } else { 12.0 };
    let rate = |key: &'static str, (sign, value): (&'static str, f32), ink: Color| {
        let said = |key: &'static str, words: String, ink: Color| text(words).key(key).font(skin.font(size, 400.0)).color(ink).a11y_hidden();
        let made = row().key(key).center_y().gap(3.0).child(said("sign", sign.to_owned(), ink)).child(said("value", per_second(value), Color::BLACK));
        if compact { made } else { made.w_full().h(22.0).justify_between() }
    };
    let rates = [rate("a", a, inks[0]), rate("b", b, inks[1])];
    let well = graph(ui, skin, "graph", series, Fit::Tile);
    let name = row().key("title").h(if compact { 22.0 } else { 24.0 }).center_y().gap(7.0).child(aqua::icon(page, 20.0)).child(pressed(text(page.name()).key("words").font(skin.font(11.0, 700.0)).color(Color::BLACK)));
    let label = format!("Open {} page, {} {}, {} {}", page.name(), a.0, per_second(a.1), b.0, per_second(b.1));
    let part = col().key(page.name()).role("button").label(label).focusable(true).min_w(0.0).grow(1.0).flex_basis(0.0).on_press(move |ui: &mut Ui, _: &mut Tx| if compact { ui.open_in_window(page) } else { ui.go(page) }).child(name);
    if compact {
        return part.child(well.h(28.0).mt(3.0)).child(row().key("rates").w_full().h(17.0).center_y().justify_between().children(rates));
    }
    let cell = |key: &'static str, inside: El| el().key(key).h_full().child(inside);
    part.min_h(0.0).py(8.0).child(
        row()
            .key("body")
            .w_full()
            .grow(1.0)
            .flex_basis(0.0)
            .min_h(0.0)
            .pt(5.0)
            .pb(6.0)
            .gap(18.0)
            .items_stretch()
            .child(cell("well", well.h_full()).grow(1.0).flex_basis(0.0).min_w(0.0))
            .child(col().key("rates").w(138.0).justify_center().children(rates)),
    )
}

/// The busiest processes, in rows of two colours to the foot of their pane.
pub fn busiest(ui: &Ui, skin: &Skin, s: &Snapshot, tall: f32) -> El {
    let by_memory = readout::lead(ui, s).page() == Page::Memory;
    let remote = ui.viewed.is_some();
    let tasks = if by_memory { s.top_memory() } else { s.top_cpu() };
    let (name, wide) = if by_memory { ("Real Memory", 104.0) } else { ("% CPU", 78.0) };
    let head = row()
        .key("head")
        .w_full()
        .h(HEADING)
        .child(aqua::head(skin, "Process Name", false).grow(1.0).flex_basis(0.0).min_w(0.0))
        .child(aqua::head(skin, name, true).w(wide).justify_end());
    let words = |key: &'static str, words: String| text(words).key(key).truncate().font(skin.body()).color(Color::BLACK);
    let most = ((tall - 2.0 - HEADING) / TASK) as usize;
    let rows = tasks.iter().take(most).enumerate().map(|(i, task)| {
        let used = if by_memory { memory(task.memory) } else { format!("{:.1}", task.cpu) };
        // Only this Mac can say what a process looks like.
        let icon = if remote { el().key("icon").size(16.0, 16.0) } else { icons::process(task, true) };
        row()
            .key(format!("task{i}"))
            .role("row")
            .label(format!("{}, {used}", task.name()))
            .w_full()
            .h(TASK)
            .px(8.0)
            .center_y()
            .gap(7.0)
            .child(icon)
            .child(words("name", task.name()).grow(1.0).flex_basis(0.0).min_w(0.0))
            .child(words("used", used))
    });
    let none = (remote && tasks.is_empty()).then(|| {
        let told = text(format!("{} doesn’t send its processes", viewed_label(ui))).key("words").font(skin.body()).color(hex(0x5e5e5e));
        row().key("none").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().child(told)
    });
    let body = col().key("rows").w_full().grow(1.0).flex_basis(0.0).min_h(0.0).children(rows).children(none).shape_with(|size, _| aqua::striped(Shape::new(), size, TASK, 0.0, &[]));
    aqua::list_box(col().key("processes").role("table").label("Busiest processes").w_full().h(tall).child(head).child(body))
}

/// The overview: the screen, what happened last, and who is behind it.
pub fn overview(ui: &Ui, skin: &Skin, cx: &Cx<Ui>) -> El {
    let h = cx.window_size().1;
    let page = col().key("overview").w_full().px(EDGE);
    if ui.viewed.is_some() && ui.source().is_none() {
        return page.child(aqua_lcd::quiet(ui, skin, (h - aqua::HEAD - FOOT).max(330.0), false));
    }
    let (Some(frame), Some(s)) = (ui.source(), ui.shown()) else { return page.child(waiting(skin)) };
    // A tall window gives the lists what is left.
    let tall = (h - aqua::HEAD - aqua_lcd::TALL[0] - LINE - FOOT).max(LISTS);
    let traffic = col()
        .key("traffic")
        .w_full()
        .h(tall - 1.0)
        .px(14.0)
        .shape_with(|[w, h], _| aqua::box_face([0.0, 0.0, w, h]))
        .child(traffic_part(ui, skin, Page::Network, NET, [("↓", s.net_down), ("↑", s.net_up)], false))
        .child(aqua::score("score"))
        .child(traffic_part(ui, skin, Page::Disk, DISK, [("Read", s.disk_read), ("Write", s.disk_write)], false));
    let half = |key: &'static str, share: f32, inside: El| el().key(key).grow(share).flex_basis(0.0).min_w(0.0).child(inside);
    page.child(aqua_lcd::overview(ui, skin, s, page_width(ui), false))
        .child(line(ui, skin, frame, false))
        .child(row().key("lists").w_full().gap(14.0).child(half("left", 1.08, traffic)).child(half("right", 1.0, busiest(ui, skin, s, tall))))
}

/// A page's content, between the edges of the window.
pub fn page(inside: El) -> El { col().key("page").w_full().px(EDGE).pb(14.0).child(inside) }

/// The width of a page's content.
pub fn page_width(ui: &Ui) -> f32 { ui.size.get().0 - 2.0 * EDGE - aqua::bar_room(ui, ui.page.name()) }

/// The popover: a menu with the overview in it.
pub fn popover(ui: &Ui, skin: &Skin, wide: f32) -> El {
    const PAD: f32 = 12.0;
    let head = row().key("pop-header").w_full().h(42.0).px(1.0).center_y().child(switcher(ui, skin, true, 0.0)).child(el().key("space").grow(1.0)).child(status(ui, skin, true));
    let foot = row()
        .key("pop-foot")
        .w_full()
        .h(44.0)
        .center_y()
        .gap(8.0)
        .child(measure(ui, skin))
        .child(el().key("space").grow(1.0))
        .child(gear(true))
        .child(aqua::push(row().key("open").center(), true).role("button").label("Open SpO2").focusable(true).default_button().child(plain(skin, "Open SpO2")).on_press(|ui: &mut Ui, _: &mut Tx| ui.open_in_window(Page::Overview)));
    let body = col().key("panel").role("dialog").label("SpO2").w_full().px(PAD).child(head);
    let list = 2.0 + HEADING + 5.0 * TASK;
    let body = if ui.viewed.is_some() && ui.source().is_none() {
        body.child(aqua_lcd::quiet(ui, skin, aqua_lcd::TALL[1] + 36.0 + 79.0 + list, true))
    } else if let (Some(frame), Some(s)) = (ui.source(), ui.shown()) {
        let traffic = row()
            .key("traffic")
            .w_full()
            .h(79.0)
            .pt(5.0)
            .gap(24.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], hex(0xcccccc))
            .child(traffic_part(ui, skin, Page::Network, NET, [("↓", s.net_down), ("↑", s.net_up)], true))
            .child(traffic_part(ui, skin, Page::Disk, DISK, [("R", s.disk_read), ("W", s.disk_write)], true));
        body.child(aqua_lcd::overview(ui, skin, s, wide - 2.0 * PAD, true)).child(line(ui, skin, frame, true)).child(traffic).child(busiest(ui, skin, s, list))
    } else {
        body.child(waiting(skin).py(16.0))
    };
    aqua::menu(body.child(foot), false)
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
    titled(skin, key, "Busiest processes", vec![task_table(skin, cols, list, read)])
}

/// The pane itself.
pub fn task_table(skin: &Skin, cols: [&str; 2], list: &[Task], read: fn(&Task) -> [String; 2]) -> El {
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
    aqua::list_box(col().key("table").role("table").label("Busiest processes").w_full().child(header).child(body))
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
        about("save-about", format!("Keeps the last {}, with the names of busy processes and the servers each app connects to. Nothing leaves your Mac unless you let another computer read it.", hours(ui.config.history_hours))),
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
    let themes = aqua::popup(skin, "theme", "Appearance", Theme::ALL.map(|t| t.name().to_owned()).to_vec(), theme, |ui, at, _| ui.set_theme(Theme::ALL[at]));
    let view = MemoryView::ALL.iter().position(|&v| v == ui.config.memory_view).unwrap_or(0);
    let views = aqua::popup(skin, "memory-view", "Memory page", MemoryView::ALL.map(|v| v.name().to_owned()).to_vec(), view, |ui, at, _| ui.edit(|c| c.memory_view = MemoryView::ALL[at]));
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
    let keep = aqua::popup(skin, "length", "Keep history for", lengths.iter().map(|&h| hours(h)).collect(), length, move |ui, at, _| {
        ui.edit(|c| c.history_hours = lengths[at]);
        ui.rewind_day(None);
    });
    let names = paces.iter().map(|&secs| if secs == 1 { "1 second".into() } else { format!("{secs} seconds") }).collect();
    let pace = aqua::popup(skin, "pace", "Update every", names, pace, move |ui, at, _| ui.edit(|c| c.interval_secs = paces[at]));
    let login = ui.login.is_enabled();
    let notify = general::notify_on(ui);
    let mut form = vec![
        preference(skin, "theme-row", "Appearance", themes),
        preference(skin, "memory-row", "Memory page", views),
        line("line1"),
        preference(skin, "save-row", "History", check(skin, "save", "Save history on this Mac", on, move |ui, _| ui.edit(|c| c.save_history = Some(!on)))),
        small("save-about", format!(
            "Includes the names of busy processes and the servers each app connects to. Nothing leaves your Mac unless you let another computer read it.{}",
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
