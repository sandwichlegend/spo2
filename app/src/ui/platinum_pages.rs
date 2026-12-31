//! The pages in Mac OS 8's windows: the box of About This Computer over the lists, with its white
//! page, its bars and its plain figures.

use rune::{Align, Color, Cx, El, Shape, Tx, col, el, row, text};

use super::charts::{self, Fit};
use super::memory::pressure_ink;
use super::pages::{glance, series, waiting};
use super::parts::{Mark, button, main_button, mark, meter, press};
use super::platinum::{BODY, TITLE, bevel, dent, group_box, list_head, push, sunken, windoid};
use super::readout::{self, APP_PAGES, DISK, Kind, Leads, Line, Moment, NET, Reach, Seat, Sign, Silence, chooses, lets_down, moment, sample_time, seats, silence, TOUCH, part, that_fit, tracked, viewed_label};
use super::skin::{Skin, hex};
use super::{Channel, Page, Ui, icons, menu};
use crate::engine::{Snapshot, known};
use crate::frame::{Frame, HISTORY, Series, duration, memory, per_second, scale};
use crate::times::clock_time;

/// The room at the sides of the window's pages and at their foot, and the air over them.
pub const EDGE: f32 = 14.0;
pub const TOP: f32 = 12.0;
/// The row of controls under the title bar, with the line under it.
const HEADER: f32 = 44.0;
/// The overview's box in the window and in the popover.
const TALL: [f32; 2] = [296.0, 192.0];
/// The bar along the top of the box, and the one along its foot.
const CAP: f32 = 27.0;
const STRIP: [f32; 2] = [30.0, 27.0];
/// The room at the sides of the box, within its frame.
const SIDE: [f32; 2] = [14.0, 9.0];
/// The line between the box and the lists, and the least room those have.
const LINE: [f32; 2] = [40.0, 38.0];
const LISTS: f32 = 208.0;
/// A row of the overview's process list, and the heading over it.
const TASK: f32 = 20.0;
const HEADING: f32 = 18.0;
/// The two series in words, dark enough to read.
const INKS: [u32; 2] = [0x333399, 0x994400];

fn plain(skin: &Skin, size: f32, words: impl Into<String>) -> El { text(words.into()).font(skin.font(size, 400.0)).color(skin.text).a11y_hidden() }

fn quieter(skin: &Skin, size: f32, words: impl Into<String>) -> El { plain(skin, size, words).color(skin.dim) }

pub fn title(skin: &Skin, words: impl Into<String>) -> El { text(words.into()).font(skin.display(12.0, 400.0)).color(skin.text).a11y_hidden() }

/// A small lamp. One that is `None` is only a ring.
pub fn lamp(color: Option<Color>) -> El {
    el().key("lamp").size(8.0, 8.0).radius(3.0).fill(color.unwrap_or(Color::TRANSPARENT)).border(1.0, Color::BLACK).a11y_hidden()
}

/// One of a row of joined buttons. The chosen one is held in.
pub fn segment(body: El, first: bool, on: bool) -> El {
    dent(body, [0.0; 4], 0.27).center().ml(if first { 0.0 } else { -1.0 }).shape_with(move |[w, h], _| {
        // Words end between points, and the outline must not. The next one covers what this leaves.
        let w = w.floor();
        let (face, lit, shaded) = if on { (0x737373, 0x4c4c4c, 0xa0a0a0) } else { (0xdddddd, 0xffffff, 0x999999) };
        let inside = [1.0, 1.0, w - 2.0, h - 2.0];
        bevel(Shape::new().rect([0.0, 0.0, w, h], Color::BLACK).rect(inside, hex(face)), inside, hex(lit), hex(shaded))
    })
}

pub fn segment_ink(on: bool) -> Color { if on { Color::WHITE } else { Color::BLACK } }

/// The computers to choose from, or this Mac's name when it is the only one.
fn switcher(ui: &Ui, skin: &Skin, compact: bool, room: f32) -> El {
    let this = (!compact).then(|| icons::art(Page::Overview, 16.0));
    let total = ui.config.servers.len();
    if total == 0 {
        return row().key("computer").center_y().gap(7.0).children(this).child(title(skin, "This Mac").key("name").a11y_hidden());
    }
    let (size, tall, pad, gap, longest) = if compact { (11.0, 22.0, 8.0, 5.0, 58.0) } else { (12.0, 24.0, 11.0, 6.0, 90.0) };
    let most = match compact {
        true if total > 3 => 2,
        true => total,
        false => that_fit(ui, room, [100.0, pad * 2.0 + 15.0, 7.0, longest]),
    };
    let (shown, rest) = seats(ui, most);
    let on = ui.viewed.is_none();
    let words = |label: &str, on: bool| plain(skin, size, label).key("words").color(segment_ink(on));
    let mac = row().key("seg-mac").h(tall).px(pad).gap(gap).children(this).child(words("This Mac", on));
    let mut all = row().key("switcher").role("radiogroup").label("Computer").center_y().child(chooses(segment(mac, true, on), None, on, "This Mac".into()));
    for Seat { name, label, help, color, reach, on } in shown {
        let light = match reach {
            Reach::Offline => lamp(None).border(1.0, if on { Color::WHITE } else { hex(0x777777) }),
            Reach::Connecting => lamp(Some(color.unwrap_or(hex(0x9a9a9a)))).opacity(0.45),
            Reach::Online => lamp(Some(color.unwrap_or(hex(0x9a9a9a)))),
        };
        let said = words(&label, on).max_w(longest).truncate();
        let said = if reach == Reach::Offline && !on { said.color(hex(0x5e5e5e)) } else { said };
        let made = row().key(format!("seg-{name}")).help(help.clone()).h(tall).px(pad).gap(gap).child(light).child(said);
        all = all.child(chooses(segment(made, false, on), Some(name), on, help));
    }
    if !rest.is_empty() {
        let down = el().key("down").size(7.0, 4.0).a11y_hidden().shape((0..4).fold(Shape::new(), |shape, i| shape.rect([i as f32, i as f32, 7.0 - 2.0 * i as f32, 1.0], Color::BLACK)));
        all = all.child(lets_down(segment(row().key("seg-more").h(tall).px(pad).gap(5.0).child(words("More", false)).child(down), false, false), rest));
    }
    all
}

/// The pages about the app itself, in the same place.
fn app_pages(ui: &Ui, skin: &Skin) -> El {
    let all = APP_PAGES.into_iter().enumerate().map(|(at, page)| {
        let on = ui.page == page;
        let words = plain(skin, 12.0, page.name()).key("words").color(segment_ink(on));
        segment(row().key(page.name()).h(24.0).px(11.0).gap(6.0).child(icons::art(page, 16.0)).child(words), at == 0, on)
            .role("tab")
            .label(page.name())
            .checked(on)
            .focusable(true)
            .on_press(move |ui: &mut Ui, _: &mut Tx| ui.go(page))
    });
    row().key("app-pages").role("tablist").label("App pages").center_y().children(all)
}

pub fn status(ui: &Ui, skin: &Skin, compact: bool) -> El {
    let words = |words: String| plain(skin, if compact { 11.0 } else { 12.0 }, words).key("words");
    let made = row().key("status").role("status").center_y().gap(6.0);
    match moment(ui) {
        Moment::Offline => made.label("Offline").child(words("Offline".into())),
        Moment::Connecting => made.label("Connecting").child(words("Connecting…".into())),
        Moment::Live => made.label("Live").child(lamp(Some(hex(0x33bb33)))).child(words("Live".into())),
        Moment::Past(at) => {
            let at = clock_time(at, !compact);
            let made = made.label(format!("Showing {at}")).children((!compact).then(|| icons::art(Page::Recorder, 16.0))).child(words(at));
            if ui.held.is_some() { made.role("button").focusable(true).on_press(|ui: &mut Ui, _: &mut Tx| ui.hold(None)) } else { made }
        }
    }
}

fn measure(ui: &Ui, skin: &Skin) -> El {
    let run = ui.frame.as_ref().and_then(|f| f.record.run.as_ref());
    let on = run.is_some();
    let words = run.map_or_else(|| "Measure".into(), |r| format!("Stop · {}", duration(r.secs)));
    let made = push(row().key("measure").center().gap(6.0), false, false).role("button").label(if on { "Stop measuring" } else { "Measure" }).child(lamp(Some(hex(0xee3333)))).child(title(skin, words).key("words"));
    if ui.viewed.is_some() {
        made.opacity(0.45).disabled(true).help("Measure runs on this Mac only")
    } else {
        made.focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.measure(!on))
    }
}

/// Lets down the pages about the app.
fn settings(compact: bool) -> El {
    segment(row().key("settings").size(24.0, 24.0), true, false)
        .role("button")
        .label("Settings")
        .help("Settings")
        .focusable(true)
        .child(icons::art(Page::General, 16.0))
        .on_press(move |ui: &mut Ui, tx: &mut Tx| {
            menu::open(ui, tx, "settings", APP_PAGES.map(|page| page.name().to_owned()).into(), None, move |ui, at, _| go(ui, APP_PAGES[at], compact));
        })
}

fn go(ui: &mut Ui, page: Page, compact: bool) { if compact { ui.open_in_window(page) } else { ui.go(page) } }

fn opens(page: Page, compact: bool) -> impl Fn(&mut Ui, &mut Tx) + 'static { move |ui: &mut Ui, _: &mut Tx| go(ui, page, compact) }

/// The row of controls under the title bar.
pub fn header(ui: &Ui, skin: &Skin, cx: &Cx<Ui>) -> El {
    let app_page = APP_PAGES.contains(&ui.page);
    let back = (ui.page != Page::Overview).then(|| {
        let arrow = el().key("arrow").size(4.0, 7.0).a11y_hidden().shape((0..4).fold(Shape::new(), |shape, i| shape.rect([i as f32, 3.0 - i as f32, 1.0, 1.0 + 2.0 * i as f32], Color::BLACK)));
        segment(row().key("back").size(24.0, 24.0).child(arrow), true, false).role("button").label("Overview").help("Overview").focusable(true).on_press(|ui: &mut Ui, _: &mut Tx| ui.go(Page::Overview))
    });
    let room = cx.window_size().0 - 330.0 - if back.is_some() { 36.0 } else { 0.0 };
    row()
        .key("header")
        .w_full()
        .h(HEADER)
        .px(EDGE)
        .pb(2.0)
        .center_y()
        .gap(12.0)
        .shape_with(|[w, h], _| Shape::new().rect([0.0, h - 2.0, w, 1.0], hex(0x999999)).rect([0.0, h - 1.0, w, 1.0], Color::WHITE))
        .children(back)
        .child(if app_page { app_pages(ui, skin) } else { switcher(ui, skin, false, room) })
        .child(el().key("space").grow(1.0))
        .children((!app_page).then(|| status(ui, skin, false)))
        .child(measure(ui, skin))
        .child(settings(false))
}

/// The box itself, `tall` points high with its frame.
pub fn screen(tall: f32, inside: El) -> El { sunken(inside.key("inside").w_full().h_full()).key("screen").w_full().h(tall) }

/// A grey bar across the box, lit along its top.
pub fn bar(key: &'static str, tall: f32, foot: bool) -> El {
    row().key(key).w_full().h(tall).center_y().shape_with(move |[w, h], _| {
        let (rule, face) = if foot { (0.0, [0.0, 1.0, w, h - 1.0]) } else { (h - 1.0, [0.0, 0.0, w, h - 1.0]) };
        bevel(Shape::new().rect([0.0, rule, w, 1.0], Color::BLACK).rect(face, hex(0xdddddd)), face, Color::WHITE, hex(0x999999))
    })
}

/// The bar along the top: whose box it is, how often it reads, and the time.
fn cap(ui: &Ui, skin: &Skin, readings: bool) -> El {
    bar("cap", CAP, false)
        .px(SIDE[0])
        .pb(1.0)
        .gap(18.0)
        .child(title(skin, "SpO2").key("brand"))
        .child(el().key("space").grow(1.0))
        .children(readings.then(|| quieter(skin, 10.0, format!("{} s / sample", ui.interval_secs())).key("rate")))
        .children(readings.then(|| quieter(skin, 10.0, clock_time(sample_time(ui, ui.back_pos().unwrap_or(0)), true)).key("time")))
}

/// A graph on the box's own white, with its scale at the left and the time along its foot.
fn scope(ui: &Ui, skin: &Skin, all: &'static [Series], [w, h]: [f32; 2], gutter: f32, compact: bool, opens: Option<Page>) -> El {
    let size = if compact { 9.0 } else { 10.0 };
    let lines: Vec<Vec<f32>> = ui.source().into_iter().flat_map(|f| all.iter().map(|&s| f.line(s, HISTORY))).collect();
    let bounds = scale(all, lines.iter().flatten().copied());
    let back = ui.back_pos();
    let colors = pressure_inks(ui, skin, all);
    // Each number is centred on its line, so the first and last reach past the graph.
    let marks = col()
        .key("scale")
        .pin(Some(-gutter), Some(-6.0), None, Some(-6.0))
        .w(gutter - if compact { 4.0 } else { 7.0 })
        .justify_between()
        .items_end()
        .children(readout::marks(all[0], bounds).into_iter().enumerate().map(|(i, words)| quieter(skin, size, words).key(format!("y{i}"))));
    let plot = el().key("scope").size(w, h).child(marks).shape_with(move |[w, h], _| {
        charts::stepped(Shape::new(), [1.0, 0.0, w - 1.0, h], &lines, colors.as_deref(), bounds, HISTORY, back).rect([0.0, 0.0, 1.0, h], Color::BLACK)
    });
    let times = readout::times(ui, compact).into_iter().enumerate().map(|(i, words)| quieter(skin, size, words).key(format!("t{i}")));
    col().key("scope-cell").pl(gutter).gap(if compact { 3.0 } else { 5.0 }).child(tracked(ui, plot, all, opens)).child(row().key("times").w(w).justify_between().children(times))
}

/// A reading in large figures, its sign smaller.
pub fn figure(skin: &Skin, (number, unit): (String, &str), sizes: [f32; 4]) -> El { figure_in(skin, (number, unit), sizes, skin.text) }

pub fn figure_in(skin: &Skin, (number, unit): (String, &str), [size, line, small, gap]: [f32; 4], ink: Color) -> El {
    let words = |key: &'static str, words: &str, size: f32| text(words.to_owned()).key(key).font(skin.display(size, 400.0).lh(line)).color(ink).a11y_hidden();
    row().key("value").h(line).ml(-size / 16.0).items_baseline().child(words("number", &number, size)).children((!unit.is_empty()).then(|| words("unit", unit, small).pl(gap)))
}

/// The overview's box: one channel large, the others as bars under it, and the sensors along its foot.
pub fn overview_box(ui: &Ui, skin: &Skin, s: &Snapshot, wide: f32, compact: bool) -> El {
    let at = usize::from(compact);
    let lead = readout::lead(ui, s);
    let inner = wide - 4.0 - 2.0 * SIDE[at];
    let (gutter, reading, air) = if compact { (22.0, 76.0, 8.0) } else { (34.0, 208.0, 46.0) };
    let page = lead.page();
    let long = lead.parts(s).0.len() >= 3;
    let sizes = match (compact, long) {
        (true, true) => [24.0, 42.0, 12.0, 2.0],
        (true, false) => [36.0, 42.0, 18.0, 3.0],
        (false, true) => [72.0, 92.0, 24.0, 6.0],
        (false, false) => [84.0, 92.0, 36.0, 8.0],
    };
    let bar_of = |key: &'static str, channel: Channel, tall: f32| meter(skin, key, vec![(channel.fraction(s), if channel == Channel::Pressure { pressure_ink(skin, s.memory_pressure) } else { skin.series[0] })]).h(tall);
    let read = col()
        .key("lead-figure")
        .label(format!("Open {} page, {} {}", lead.page().name(), lead.name(), lead.value(s)))
        .w(reading)
        .child(title(skin, lead.name()).key("caption"))
        .child(figure_in(skin, lead.parts(s), sizes, readout::lead_busy(ui, s).unwrap_or(skin.text)))
        .child(bar_of("gauge", lead, if compact { 11.0 } else { 15.0 }).mt(if compact { 1.0 } else { 0.0 }));
    let (band, graph) = if compact { (98.0, 60.0) } else { (158.0, 122.0) };
    let primary = row()
        .key("primary")
        .w_full()
        .h(band)
        .px(SIDE[at])
        .pt(if compact { 10.0 } else { 11.0 })
        .items_start()
        .justify_between()
        .child(scope(ui, skin, lead.plotted(), [inner - gutter - reading - air, graph], gutter, compact, compact.then_some(page)))
        .child(readout::lead_part(ui, read, s, opens(page, compact)));

    let [name, value, gap, side] = if compact { [54.0, 34.0, 7.0, 16.0] } else { [200.0, 60.0, 10.0, 16.0] };
    let others = Channel::available(ui, s).into_iter().filter(|&c| c != lead).enumerate().map(|(n, channel)| {
        // The name and its number open the page. The bar makes this the one that leads.
        let open = row()
            .key("readout")
            .label(format!("Open {} page", channel.page().name()))
            .h_full()
            .center_y()
            .gap(gap)
            .child(icons::art(channel.page(), side))
            .child(plain(skin, 12.0, channel.name()).key("name").w(name))
            .child(row().key("value").w(value).justify_end().child(plain(skin, 12.0, channel.value(s)).key("words")));
        let line = row()
            .key(format!("channel-{}", channel.name()))
            .role("button")
            .label(format!("Enlarge {}, {}", channel.name(), channel.value(s)))
            .help(format!("Enlarge {}", channel.name()))
            .focusable(true)
            .w_full()
            .h_full()
            .center_y()
            .gap(if compact { 11.0 } else { 24.0 })
            .on_press(move |ui: &mut Ui, _: &mut Tx| ui.set_lead(channel))
            .child(part(ui, open, opens(channel.page(), compact)))
            .child(el().key("bar-cell").grow(1.0).flex_basis(0.0).min_w(0.0).child(bar_of("bar", channel, if compact { 12.0 } else { 15.0 })));
        el().key(format!("half{n}")).w_full().h(if ui.touch() { TOUCH } else if compact { 28.0 } else { 33.0 }).border_sides([if n > 0 { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0], hex(0xdddddd)).child(line)
    });
    let secondary = col().key("secondary").w_full().grow(1.0).justify_center().border_sides([1.0, 0.0, 0.0, 0.0], hex(0xbbbbbb)).children(others);
    let secondary = el().key("second-cell").w_full().grow(1.0).flex_basis(0.0).min_h(0.0).px(SIDE[at]).child(secondary.h_full());

    let inside = col().children((!compact).then(|| cap(ui, skin, true))).child(primary).child(secondary).children(strip(ui, skin, s, compact));
    screen(if ui.touch() { 224.0 } else { TALL[at] }, inside)
}

/// The sensors along the foot of the box.
fn strip(ui: &Ui, skin: &Skin, s: &Snapshot, compact: bool) -> Option<El> {
    let all = readout::sensors(ui, s, compact);
    if all.is_empty() {
        return None;
    }
    let many = all.len() > 3;
    let size = if compact { 10.0 } else { 12.0 };
    let cells = all.into_iter().map(|one| {
        let picture = match one.kind {
            Kind::Heat => Some(Page::Sensors),
            Kind::Memory => Some(Page::Memory),
            Kind::Battery { .. } => Some(Page::Battery),
            _ => None,
        };
        let charging = one.kind == Kind::Battery { charging: true };
        // In the popover a picture does for a name.
        let named = !compact || picture.is_none() || (!many && one.kind != Kind::Memory);
        let cell = row()
            .key(one.label.to_owned() + if one.kind == Kind::Heat { "-heat" } else { "" })
            .label(one.spoken())
            .h(22.0)
            .center_y()
            .gap(if compact { 4.0 } else { 6.0 })
            .children(picture.map(|page| if charging { icons::charging(icons::art(page, 16.0), 16.0) } else { icons::art(page, 16.0) }))
            .children(named.then(|| quieter(skin, size, one.label).key("name")))
            .child(plain(skin, size, one.value).key("value"));
        part(ui, cell, opens(one.page, compact))
    });
    let at = usize::from(compact);
    let strip = readout::whole_strip(ui, bar("sensors-strip", if ui.touch() { TOUCH } else { STRIP[at] }, true));
    Some(strip.px(SIDE[at] - if compact { 2.0 } else { 0.0 }).pt(1.0).justify_between().children(cells))
}

/// The box with nothing to show: a server that is off, connecting or shut to us.
pub fn quiet(ui: &Ui, skin: &Skin, tall: f32, compact: bool) -> El {
    let Silence { title: head, reason, action, last } = silence(ui);
    let said = |key: &'static str, words: String| quieter(skin, if compact { 11.0 } else { 12.0 }, words).key(key).max_w(if compact { 250.0 } else { 420.0 }).wrap().align(Align::Center);
    let middle = col()
        .key("quiet")
        .w_full()
        .grow(1.0)
        .center()
        .gap(6.0)
        .child(text(head).key("title").font(skin.display(if compact { 12.0 } else { 18.0 }, 400.0)).color(skin.text))
        .children(reason.map(|words| said("reason", words)))
        .children(action.map(|remedy| {
            let (words, touch) = (remedy.words(), ui.touch());
            let act = move |ui: &mut Ui, _: &mut Tx| remedy.act(ui, compact);
            if touch { press(skin, "remedy", words, false, act) } else { button(skin, "remedy", words, act) }.mt(10.0)
        }))
        .children(last.map(|words| said("last-reading", words).mt(10.0)));
    screen(tall, col().children((!compact).then(|| cap(ui, skin, false))).child(middle))
}

/// The room inside a page's box that is `wide` points across.
pub fn inner(wide: f32) -> f32 { wide - 4.0 - 2.0 * SIDE[0] }

/// A page's box with `right` beside its reading, and a `body` that is `tall` points high under them.
pub fn readings(ui: &Ui, skin: &Skin, name: &str, [value, about]: [String; 2], right: El, body: El, tall: f32) -> El {
    const HEAD: f32 = 82.0;
    let (number, unit) = readout::split(value);
    let about = quieter(skin, 12.0, about).key("about").truncate().grow(1.0).flex_basis(0.0).min_w(0.0);
    let line = row().key("line").w_full().items_baseline().gap(14.0).child(figure(skin, (number, &unit), [36.0, 42.0, 18.0, 5.0])).child(about);
    let reading = col().key("reading").grow(1.0).flex_basis(0.0).min_w(0.0).gap(2.0).child(title(skin, name).key("caption")).child(line);
    let head = row().key("metric-headline").w_full().h(HEAD).px(SIDE[0]).pt(10.0).gap(14.0).child(reading).child(right.h_full().items_end().pb(17.0));
    screen(4.0 + CAP + HEAD + tall, col().child(cap(ui, skin, true)).child(head).child(el().key("body-cell").w_full().px(SIDE[0]).child(body)))
}

/// One share's graph for the body of [`readings`], in `room` points across.
pub fn share_scope(ui: &Ui, skin: &Skin, one: &'static [Series], room: f32, plot: f32) -> El { scope(ui, skin, one, [room - 34.0, plot], 34.0, false, None) }

/// The last minutes in small, for beside a reading.
pub fn sparkline(ui: &Ui, skin: &Skin, one: &'static [Series], wide: f32) -> El {
    let line = ui.source().map(|f| f.line(one[0], HISTORY)).unwrap_or_default();
    let bounds = scale(one, line.iter().copied());
    let (lines, colors, back) = ([line], pressure_inks(ui, skin, one), ui.back_pos());
    el().key("sparkline").size(wide, 28.0).a11y_hidden().shape_with(move |[w, h], _| {
        charts::stepped(Shape::new(), [1.0, 0.0, w - 1.0, h - 1.0], &lines, colors.as_deref(), bounds, HISTORY, back).rect([0.0, 0.0, 1.0, h], Color::BLACK).rect([0.0, h - 1.0, w, 1.0], Color::BLACK)
    })
}

/// The colour of each reading on a graph of pressure, by its level.
fn pressure_inks(ui: &Ui, skin: &Skin, all: &[Series]) -> Option<Vec<Color>> {
    (all == [Series::Pressure]).then(|| ui.source().map(|f| f.pressure_levels(HISTORY).into_iter().map(|level| pressure_ink(skin, level)).collect()).unwrap_or_default())
}

/// The box at the top of a metric's page. Two rates share a graph, and each figure has its line's colour.
pub fn metric(ui: &Ui, skin: &Skin, page: Page, s: &Snapshot) -> El {
    const PLOT: f32 = 118.0;
    let plotted = series(page);
    let reading = |name: &str, value: String, ink: Color| {
        let (number, unit) = readout::split(value);
        col().key(format!("reading-{name}")).gap(2.0).child(title(skin, name).key("caption").color(ink)).child(figure(skin, (number, &unit), [36.0, 42.0, 18.0, 5.0]))
    };
    let head = row().key("head").w_full().h(74.0).px(SIDE[0]).pt(10.0).items_start();
    let head = match page {
        Page::Network | Page::Disk => {
            let names = if page == Page::Network { ["Down", "Up"] } else { ["Read", "Write"] };
            head.gap(46.0).children(plotted.iter().zip(names).zip(INKS).map(|((one, name), ink)| reading(name, one.words(one.read(s)), hex(ink))))
        }
        _ => {
            let about = readout::about(page, s).into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" · ");
            let about = quieter(skin, 12.0, about).key("about").truncate().grow(1.0).flex_basis(0.0).min_w(0.0);
            head.gap(16.0).child(reading(page.name(), glance(page, s).0, skin.text)).child(row().key("about-cell").grow(1.0).flex_basis(0.0).min_w(0.0).pt(33.0).child(about))
        }
    };
    let inside = col().child(cap(ui, skin, true)).child(head);
    if plotted.is_empty() {
        let charge = meter(skin, "charge", vec![(known(s.battery_percent).unwrap_or(0.0) / 100.0, skin.series[0])]).h(15.0);
        return screen(4.0 + CAP + 74.0 + 31.0, inside.child(el().key("charge-cell").w_full().px(SIDE[0]).child(charge)));
    }
    let gutter = if matches!(plotted[0], Series::Cpu | Series::Gpu | Series::Memory) { 34.0 } else { 62.0 };
    let graph = scope(ui, skin, plotted, [page_width(ui) - 4.0 - 2.0 * SIDE[0] - gutter, PLOT], gutter, false, None);
    screen(4.0 + CAP + 74.0 + 8.0 + PLOT + 27.0, inside.child(el().key("graph-cell").px(SIDE[0]).pt(8.0).child(graph)))
}

/// The line between the box and the lists.
fn line(ui: &Ui, skin: &Skin, frame: &Frame, compact: bool) -> El {
    let Line { sign, what, detail, leads } = readout::line(ui, frame);
    let next = leads.map(|leads| {
        let words = if matches!(leads, Leads::Live) { if compact { "Live" } else { "Back to Live" } } else { "Review" };
        button(skin, "review", words, move |ui: &mut Ui, _: &mut Tx| leads.go(ui, compact))
    });
    let size = if compact { 11.0 } else { 12.0 };
    row()
        .key("line")
        .w_full()
        .h(LINE[usize::from(compact)])
        .px(1.0)
        .center_y()
        .gap(if compact { 6.0 } else { 8.0 })
        .child(match sign {
            Sign::Clock => icons::art(Page::Recorder, 16.0),
            Sign::Alert => mark(Mark::Alert, skin.bad),
            Sign::Check => lamp(Some(hex(0x33bb33))),
        })
        .children(what.map(|words| text(words).key("what").font(skin.font(size, 400.0)).color(skin.text)))
        .child(text(detail).key("detail").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.font(size, 400.0)).color(skin.dim))
        .children(next)
}

/// Network or disk: its last minutes, and both rates.
pub fn traffic_part(ui: &Ui, skin: &Skin, page: Page, plotted: &'static [Series], [a, b]: [(&'static str, f32); 2], compact: bool) -> El {
    let size = if compact { 11.0 } else { 12.0 };
    let rate = |key: &'static str, (sign, value): (&'static str, f32), ink: u32| {
        let made = row().key(key).center_y().gap(3.0).child(plain(skin, size, sign).key("sign").color(hex(ink))).child(plain(skin, size, per_second(value)).key("value"));
        if compact { made } else { made.w_full().h(22.0).justify_between() }
    };
    let rates = [rate("a", a, INKS[0]), rate("b", b, INKS[1])];
    let graph = charts::graph(ui, skin, "graph", plotted, Fit::Tile);
    let name = row().key("title").center_y().gap(6.0).child(icons::art(page, 16.0)).child(title(skin, page.name()).key("words"));
    let label = format!("Open {} page, {} {}, {} {}", page.name(), a.0, per_second(a.1), b.0, per_second(b.1));
    let part = |el: El| el.role("button").label(label).focusable(true).on_press(opens(page, compact));
    if compact {
        let rates = row().key("rates").w_full().h(17.0).center_y().justify_between().children(rates);
        return part(col().key(page.name()).min_w(0.0).grow(1.0).flex_basis(0.0)).child(name.h(16.0)).child(graph.h(34.0).mt(5.0)).child(rates);
    }
    let body = row()
        .key("body")
        .w_full()
        .h_full()
        .pt(3.0)
        .gap(16.0)
        .items_stretch()
        .child(el().key("graph-cell").h_full().grow(1.0).flex_basis(0.0).min_w(0.0).child(graph.h_full()))
        .child(col().key("rates").w(138.0).justify_center().children(rates));
    part(group_box(skin, Some(name), body).key(page.name())).w_full().grow(1.0).flex_basis(0.0).min_h(0.0)
}

/// The busiest processes, as many as there is room for.
pub fn busiest(ui: &Ui, skin: &Skin, s: &Snapshot, tall: f32) -> El {
    let by_memory = readout::lead(ui, s).page() == Page::Memory;
    let remote = ui.viewed.is_some();
    let tasks = if by_memory { s.top_memory() } else { s.top_cpu() };
    let (name, wide) = if by_memory { ("Memory", 84.0) } else { ("CPU", 72.0) };
    let head = row()
        .key("head")
        .w_full()
        .h(HEADING)
        .border_sides([0.0, 0.0, 1.0, 0.0], Color::BLACK)
        .child(list_head(skin, "Name", false, false).grow(1.0).flex_basis(0.0).min_w(0.0))
        .child(list_head(skin, name, true, true).w(wide));
    let most = ((tall - 4.0 - HEADING) / TASK) as usize;
    let rows = tasks.iter().take(most).enumerate().map(|(i, task)| {
        let used = if by_memory { memory(task.memory) } else { format!("{:.1}%", task.cpu) };
        row()
            .key(format!("task{i}"))
            .role("row")
            .label(format!("{}, {used}", task.name()))
            .w_full()
            .h(TASK)
            .px(7.0)
            .center_y()
            .gap(7.0)
            .child(plain(skin, 12.0, task.name()).key("name").truncate().grow(1.0).flex_basis(0.0).min_w(0.0))
            .child(plain(skin, 12.0, used).key("used"))
    });
    let none = (remote && tasks.is_empty()).then(|| {
        row().key("none").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().child(quieter(skin, 11.0, format!("{} doesn’t send its processes", viewed_label(ui))).key("words"))
    });
    let body = col().key("rows").w_full().grow(1.0).flex_basis(0.0).min_h(0.0).children(rows).children(none);
    sunken(col().key("processes").role("table").label("Busiest processes").w_full().h(tall).child(head).child(body))
}

/// The overview: the box, what happened last, and who is behind it.
pub fn overview(ui: &Ui, skin: &Skin, cx: &Cx<Ui>) -> El {
    // What the frame, the controls and the page's own edges leave.
    let room = cx.window_size().1 - TITLE - BODY - 2.0 - HEADER - TOP - EDGE;
    let page = col().key("overview").w_full();
    if ui.viewed.is_some() && ui.source().is_none() {
        return page.child(quiet(ui, skin, room.max(TALL[0]), false));
    }
    let (Some(frame), Some(s)) = (ui.source(), ui.shown()) else { return page.child(waiting(skin)) };
    // A tall window gives the lists what is left.
    let tall = (room - TALL[0] - LINE[0]).max(LISTS);
    let traffic = col()
        .key("traffic")
        .w_full()
        .h(tall)
        .gap(5.0)
        .child(traffic_part(ui, skin, Page::Network, NET, [("↓", s.net_down), ("↑", s.net_up)], false))
        .child(traffic_part(ui, skin, Page::Disk, DISK, [("Read", s.disk_read), ("Write", s.disk_write)], false));
    let half = |key: &'static str, share: f32, inside: El| el().key(key).grow(share).flex_basis(0.0).min_w(0.0).child(inside);
    page.child(overview_box(ui, skin, s, page_width(ui), false))
        .child(line(ui, skin, frame, false))
        .child(row().key("lists").w_full().gap(16.0).child(half("left", 1.08, traffic)).child(half("right", 1.0, busiest(ui, skin, s, tall))))
}

/// The width of a page's content.
pub fn page_width(ui: &Ui) -> f32 { ui.size.get().0 - 2.0 * (BODY + 1.0 + EDGE) }

/// The popover: a floating window with the overview in it.
pub fn popover(ui: &Ui, skin: &Skin, wide: f32) -> El {
    const PAD: f32 = 10.0;
    let head = row().key("pop-header").w_full().h(42.0).center_y().child(switcher(ui, skin, true, 0.0)).child(el().key("space").grow(1.0)).child(status(ui, skin, true));
    let foot = row()
        .key("pop-foot")
        .w_full()
        .h(48.0)
        .px(4.0)
        .center_y()
        .gap(12.0)
        .child(measure(ui, skin))
        .child(el().key("space").grow(1.0))
        .child(settings(true))
        .child(main_button(skin, "open", "Open SpO2", |ui: &mut Ui, _: &mut Tx| ui.open_in_window(Page::Overview)));
    let body = col().key("panel").role("dialog").label("SpO2").w_full().px(PAD).child(head);
    let (traffic, list) = (81.0, 4.0 + HEADING + 5.0 * TASK);
    let body = if ui.viewed.is_some() && ui.source().is_none() {
        body.child(quiet(ui, skin, TALL[1] + LINE[1] + traffic + list, true))
    } else if let (Some(frame), Some(s)) = (ui.source(), ui.shown()) {
        let traffic = row()
            .key("traffic")
            .w_full()
            .h(traffic)
            .gap(18.0)
            .child(traffic_part(ui, skin, Page::Network, NET, [("↓", s.net_down), ("↑", s.net_up)], true))
            .child(traffic_part(ui, skin, Page::Disk, DISK, [("R", s.disk_read), ("W", s.disk_write)], true));
        // The floating window's own frame is five points on each side.
        body.child(overview_box(ui, skin, s, wide - 2.0 * (4.0 + PAD), true)).child(line(ui, skin, frame, true)).child(traffic).child(busiest(ui, skin, s, list))
    } else {
        body.child(waiting(skin).py(16.0))
    };
    windoid(skin, body.child(foot))
}
