//! The iPhone app: every paired server at once, or one of them as the popover shows it, the app's settings,
//! and pairing. What the finger presses is at least 44 of the screen's points each way.

use rune::{Align, Color, Cx, Drag, Edge, El, LiveRegion, Phase, ScrollSpec, Shape, Side, SwipeEdge, Transition, Tx, col, el, row, text, text_input};

use super::aqua_lcd::{self, INK, MUTED, Place};
use super::instrument::{self, display::{self, Trace, mono, screen_box}, glyphs};
use super::pages::{DaySpec, day_for, series};
use super::parts::{note, press, switch_face, quiet_fill, section};
use super::readout::{self, DISK, NET, Reach, TOUCH};
use super::servers::trouble_reason;
use super::skin::{Skin, hex};
use super::{Channel, Page, Ui, aqua, aqua_pages, charts, icons, platinum, platinum_pages};
use crate::config::{Activity, Alert, Metric, Theme};
use crate::engine::Snapshot;
use crate::fleet::{ServerSnapshot, ServerState};
use crate::frame::{Frame, HISTORY, MISSING, hours, per_second, scale};
use crate::monitor::Command;
use crate::times::short_time;

/// An iPhone's screen, for pictures and tests.
pub const SIZE: (f32, f32) = (402.0, 874.0);
/// Every iPhone gets the same layout, this many of our points across. [`Ui::zoom`] makes up the difference.
pub const ACROSS: f32 = 335.0;
const PAD: f32 = 12.0;
const WIDE: f32 = ACROSS - 2.0 * PAD;

pub fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    cx.zoom(ui.zoom);
    let [top, _, bottom, _] = cx.safe_area().map(|inset| inset / ui.zoom);
    let keyboard = cx.keyboard_inset() / ui.zoom;
    let skin = ui.skin(cx);
    let skin = if skin.framed() { skin } else { skin.floating() };
    let root = col().key("phone").w_full().h_full();
    let root = match skin.theme {
        Theme::Instrument => root.fill(hex(if skin.dark { 0x1e1e20 } else { 0xf2f2f4 })),
        Theme::Aqua => root.children(aqua::sheet(true)),
        Theme::Classic => root.fill(hex(0xdddddd)),
    };
    let (place, inside) = match ui.page {
        Page::General => ("settings", settings(ui, &skin)),
        Page::Servers => ("pairing", pairing(ui, &skin)),
        _ if ui.viewed.is_some() => ("server", server(ui, &skin)),
        _ => ("all", all(ui, &skin)),
    };
    // Each keeps its own scroll position.
    let list = col().key(place).w_full().grow(1.0).flex_basis(0.0).min_h(0.0).scroll(ScrollSpec::default()).px(PAD).pb(10.0).children(inside);
    let foot = el().key("foot").h(bottom.max(keyboard));
    let way = if ui.pulled == 0.0 { ui.slid } else { ui.pulled };
    let body = col().key(format!("{place} {}", ui.viewed.as_deref().unwrap_or_default())).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pt(top)
        .offset(ui.pulled, 0.0)
        .transition(if way == 0.0 { Transition::none() } else { Transition::push(if way > 0.0 { Edge::Leading } else { Edge::Trailing }) })
        .child(title(ui, &skin)).child(list).child(foot);
    // A graph under the finger keeps its own drag, but not one from the edge.
    let screens = el().key("screens").w_full().h_full().clip_x()
        .on_drag(|ui: &mut Ui, drag, _: &mut Tx| pull(ui, drag)).claims_drag_axis(true).touch_drag_axis(true)
        .on_edge_drag(SwipeEdge::Left, 20.0, |ui: &mut Ui, drag, _: &mut Tx| pull(ui, drag))
        .child(body);
    root.child(screens).children(ui.choosing.then(|| computers(ui, &skin)))
}

/// The screen that a swipe to the right (`back`) or left leads to: the settings lead back, and the servers follow each
/// other after the page with all of them, to which one from the screen's edge always leads.
fn beside(ui: &Ui, back: bool, edge: bool) -> Option<Option<String>> {
    if about_app(ui) {
        return back.then(|| ui.viewed.clone());
    }
    let servers = &ui.config.servers;
    let at = ui.viewed.as_ref().and_then(|name| servers.iter().position(|s| s.name == *name));
    match (at, back) {
        (None, true) => None,
        (None, false) => servers.first().map(|s| Some(s.name.clone())),
        (Some(at), true) => Some(if edge { None } else { at.checked_sub(1).map(|i| servers[i].name.clone()) }),
        (Some(at), false) => servers.get(at + 1).map(|s| Some(s.name.clone())),
    }
}

/// Moves the screen with the finger, and goes on to the next once it lets go far enough or fast enough.
fn pull(ui: &mut Ui, drag: &Drag) {
    let by = drag.dx / ui.zoom;
    let to = beside(ui, by > 0.0, drag.edge().is_some());
    if drag.phase != Phase::Up {
        ui.pulled = if to.is_some() { by } else { by * 0.2 };
        return;
    }
    ui.pulled = 0.0;
    let flicked = drag.velocity[0] * by.signum() > 400.0 && by.abs() > 15.0;
    if !drag.cancelled() && (flicked || by.abs() > ACROSS * 0.35) && let Some(server) = to {
        ui.view(server);
        ui.go(Page::Overview);
        ui.slid = by;
    }
}

/// The camera read a pairing code, or a widget about one server was pressed.
#[cfg(any(test, target_os = "ios"))]
pub fn opened(ui: &mut Ui, link: &str) {
    if let Some(name) = link.strip_prefix("spo2://computer/").map(unescaped) {
        if ui.config.server(&name).is_some() {
            ui.choosing = false;
            ui.view(Some(name));
            ui.go(Page::Overview);
        }
        return;
    }
    ui.go(Page::Servers);
    pair(ui, link);
}

/// Undoes the `%40` and the like of a link.
#[cfg(any(test, target_os = "ios"))]
fn unescaped(text: &str) -> String {
    let mut parts = text.split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let (code, rest) = part.split_at_checked(2).unwrap_or((part, ""));
        bytes.extend(u8::from_str_radix(code, 16));
        bytes.extend(rest.as_bytes());
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A code was used, so its server is in the list now.
#[cfg(target_os = "ios")]
pub fn paired(ui: &mut Ui) {
    ui.server_draft.clear();
    ui.view(None);
    ui.go(Page::Overview);
}

fn about_app(ui: &Ui) -> bool { matches!(ui.page, Page::General | Page::Servers) }

/// A button of one sign beside the title. One that is `on` is lit.
fn tool(skin: &Skin, key: &'static str, label: &'static str, on: bool, sign: impl Fn(Color) -> El, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let made = row().key(key).role("button").label(label).focusable(true).size(TOUCH, TOUCH).center().on_press(act);
    match skin.theme {
        Theme::Instrument if on => made.radius(TOUCH / 2.0).fill(skin.accent).child(sign(skin.on_accent)),
        Theme::Instrument => made.radius(TOUCH / 2.0).fill(quiet_fill(skin)).child(sign(skin.text)),
        Theme::Aqua => aqua::segment_of(TOUCH, made, [true, true], on).child(sign(hex(if on { 0x000000 } else { 0x444444 }))),
        Theme::Classic => platinum_pages::segment(made, true, on).child(sign(platinum_pages::segment_ink(on))),
    }
}

/// Whose readings these are, and whether they are live. A computer's page has the way back where the others have the gear.
fn title(ui: &Ui, skin: &Skin) -> El {
    let words = match (ui.page, &ui.viewed) {
        (Page::General, _) => "Settings".to_owned(),
        (Page::Servers, _) => "Pair".to_owned(),
        _ if ui.config.servers.is_empty() => "SpO2".to_owned(),
        (_, viewed) => viewed.clone().unwrap_or_else(|| ALL.to_owned()),
    };
    let font = if skin.classic_look() { skin.display(18.0, 400.0) } else { skin.font(18.0, 700.0) };
    let status = (!about_app(ui) && ui.viewed.is_some()).then(|| match skin.theme {
        Theme::Instrument => instrument::status(ui, skin, true),
        Theme::Aqua => aqua_pages::status(ui, skin, true),
        Theme::Classic => platinum_pages::status(ui, skin, true),
    });
    let on_one = !about_app(ui) && ui.viewed.is_some();
    let back = on_one.then(|| {
        let sign = |ink| el().key("sign").size(9.0, 15.0).a11y_hidden().shape(Shape::new().stroke(vec![[7.5, 1.0], [1.5, 7.5], [7.5, 14.0]], 2.0, ink));
        tool(skin, "back", "All computers", false, sign, |ui, _| {
            ui.view(None);
            ui.go(Page::Overview);
        })
    });
    let end = if about_app(ui) {
        Some(press(skin, "done", "Done", false, |ui, _| ui.go(Page::Overview)))
    } else if on_one {
        // There is nothing to put there of one that is offline.
        (ui.source().is_some() || is_followed(ui)).then(|| follow(ui, skin))
    } else {
        let sign = |ink| match skin.theme {
            Theme::Instrument => glyphs::glyph(&glyphs::GEAR, 19.0, ink),
            Theme::Aqua => icons::symbol("gearshape.fill", 15.0, ink),
            Theme::Classic => icons::art(Page::General, 16.0),
        };
        Some(tool(skin, "settings", "Settings", false, sign, |ui, _| ui.go(Page::General)))
    };
    let name = text(words.clone()).key("name").font(font).color(skin.text).truncate().min_w(0.0);
    let name = if about_app(ui) || ui.config.servers.is_empty() {
        row().key("place").child(name)
    } else {
        let arrow = el().key("arrow").size(11.0, 7.0).a11y_hidden();
        let arrow = match skin.theme {
            Theme::Instrument => arrow.shape(Shape::new().stroke(vec![[1.0, 1.0], [5.5, 5.5], [10.0, 1.0]], 1.8, skin.dim)),
            _ => arrow.shape(Shape::new().fill(vec![[0.0, 0.5], [11.0, 0.5], [5.5, 6.5]], hex(0x333333))),
        };
        row().key("computer").role("button").label(format!("Computer: {words}")).focusable(true).h(TOUCH).max_w_full().center_y().gap(7.0)
            .on_press(|ui: &mut Ui, _: &mut Tx| ui.choosing = true)
            .child(name.a11y_hidden()).child(arrow)
    };
    let name = row().key("whose").grow(1.0).flex_basis(0.0).min_w(0.0).child(name);
    row().key("title").w_full().h(48.0).px(PAD).center_y().gap(9.0).children(back).child(name).children(status).children(end)
}

/// One of a row as wide as the screen.
struct Choice {
    /// A dot before the words, and its colour if it is lit.
    dot: Option<Option<Color>>,
    words: String,
    on: bool,
}

/// Joined segments, each as wide as the next. `acts` gives each what it does.
fn choices(skin: &Skin, key: &'static str, label: &str, all: Vec<Choice>, acts: impl Fn(El, usize) -> El) -> El {
    let count = all.len();
    let segments = all.into_iter().enumerate().map(|(i, Choice { dot, words, on })| {
        let dot = dot.map(|color| match skin.theme {
            Theme::Aqua => aqua::orb(10.0, color),
            Theme::Classic => platinum_pages::lamp(color),
            Theme::Instrument => dot_of(color, skin.dim),
        });
        let ink = if skin.classic_look() { platinum_pages::segment_ink(on) } else if on || skin.framed() { skin.text } else { skin.dim };
        let said = text(words).key("words").truncate().font(skin.font(13.0, if on && !skin.framed() { 600.0 } else { 400.0 })).color(ink).a11y_hidden();
        let made = row().key(format!("seg-{i}")).h(TOUCH).grow(1.0).flex_basis(0.0).min_w(0.0).px(4.0).center().gap(6.0);
        let made = match skin.theme {
            Theme::Instrument if on => made.radius(16.0).fill(if skin.dark { hex(0x636368) } else { Color::WHITE }),
            Theme::Instrument => made.radius(16.0),
            Theme::Aqua => aqua::segment_of(TOUCH, made, [i == 0, i + 1 == count], on),
            Theme::Classic => platinum_pages::segment(made, i == 0, on),
        };
        acts(made.children(dot).child(said), i)
    });
    let bar = row().key(key).role("radiogroup").label(label).w_full().children(segments);
    if skin.framed() { bar } else { bar.padding(3.0).radius(22.0).fill(hex(0x767680).alpha(0.24)) }
}

/// A small light. One that is `None` is only a ring.
fn dot_of(color: Option<Color>, ring: Color) -> El {
    let dot = el().key("dot").size(8.0, 8.0).radius(4.0).a11y_hidden();
    match color {
        Some(color) => dot.fill(color),
        None => dot.border(1.5, ring),
    }
}

/// The title of the page about every server.
const ALL: &str = "All computers";

/// The list that the title lets down, to go to another computer.
fn computers(ui: &Ui, skin: &Skin) -> El {
    let framed = skin.framed();
    let item = |server: Option<String>, words: String, lamp: Option<Option<Color>>, state: &'static str, on: bool| {
        let ink = if on && framed { Color::WHITE } else { skin.text };
        let lamp = lamp.map(|color| match skin.theme {
            Theme::Aqua => aqua::orb(10.0, color),
            Theme::Classic => platinum_pages::lamp(color),
            Theme::Instrument => dot_of(color, skin.dim),
        });
        let check = el().key("check").size(11.0, 11.0).a11y_hidden();
        let check = if on { check.shape(Shape::new().stroke(vec![[1.0, 6.0], [4.0, 9.5], [10.0, 1.0]], 1.8, if framed { ink } else { skin.accent })) } else { check };
        let line = row().key(format!("to-{}", server.as_deref().unwrap_or_default())).role("menuitemradio").label(format!("{words} {state}").trim_end().to_owned()).checked(on).focusable(true)
            .w_full().h(TOUCH + 2.0).px(12.0).center_y().gap(9.0);
        let line = match skin.theme {
            Theme::Aqua if on => line.fill(hex(aqua::CHOSEN)),
            Theme::Classic if on => line.fill(hex(0x333399)),
            _ => line,
        };
        line.child(check).children(lamp)
            .child(text(words).key("words").truncate().grow(1.0).flex_basis(0.0).min_w(0.0).font(skin.font(14.0, if on && !framed { 600.0 } else { 400.0 })).color(ink).a11y_hidden())
            .child(text(state).key("state").font(skin.font(11.0, 400.0)).color(if on && framed { ink } else { skin.dim }).a11y_hidden())
            .on_press(move |ui: &mut Ui, _: &mut Tx| {
                ui.choosing = false;
                ui.view(server.clone());
            })
    };
    let (seats, _) = readout::seats(ui, usize::MAX);
    let servers = seats.into_iter().map(|seat| {
        let (lamp, state) = match seat.reach {
            Reach::Online => (Some(seat.color.unwrap_or(skin.dim)), ""),
            Reach::Offline => (None, "Offline"),
            Reach::Connecting => (None, "Connecting…"),
        };
        item(Some(seat.name.clone()), seat.name, Some(lamp), state, seat.on)
    });
    let list = col().key("list").w_full().max_h(440.0).scroll(ScrollSpec::default()).child(item(None, ALL.to_owned(), None, "", ui.viewed.is_none())).children(servers);
    let plus = el().key("plus").size(11.0, 11.0).a11y_hidden().shape(Shape::new().rect([5.0, 0.5, 1.5, 10.0], skin.text).rect([0.75, 4.75, 10.0, 1.5], skin.text));
    let add = row().key("add").role("menuitem").label("Pair with a computer").focusable(true).w_full().h(TOUCH + 2.0).px(12.0).center_y().gap(9.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], if skin.classic_look() { Color::BLACK } else { skin.hairline })
        .child(plus).child(text("Pair with a computer").key("words").font(skin.font(14.0, 400.0)).color(skin.text).a11y_hidden())
        .on_press(|ui: &mut Ui, _: &mut Tx| {
            ui.choosing = false;
            ui.go(Page::Servers);
        });
    let list = col().key("all").w_full().child(list).child(add);
    let menu = col().key("computers").role("menu").label("Computer").w(230.0);
    let menu = match skin.theme {
        Theme::Instrument => menu.py(4.0).radius(14.0).fill(hex(if skin.dark { 0x2c2c2f } else { 0xffffff })).border(0.6, skin.hairline).shadow(6.0, 24.0, Color::BLACK.alpha(0.35)).child(list),
        Theme::Aqua => aqua::menu(menu.child(list), true),
        Theme::Classic => platinum::menu(menu.child(list)),
    };
    menu.anchored("computer", Side::Bottom, Align::Start, 2.0).modal(true, |ui: &mut Ui| ui.choosing = false).hit()
}

/// One server: the popover's display and lists, and its saved history.
fn server(ui: &Ui, skin: &Skin) -> Vec<El> {
    let told = follow_told(ui, skin);
    let (Some(frame), Some(s)) = (ui.source(), ui.shown()) else {
        let quiet = match skin.theme {
            Theme::Instrument => display::offline_display(ui, skin, true, 560.0),
            Theme::Aqua => aqua_lcd::quiet(ui, skin, 560.0, true),
            Theme::Classic => platinum_pages::quiet(ui, skin, 560.0, true),
        };
        return told.into_iter().chain([quiet]).chain(alerts(ui, skin, None)).collect();
    };
    let mut all = match skin.theme {
        Theme::Instrument => {
            let half = |key: &'static str, series, tags: [&'static str; 2], v: [f32; 2]| {
                let speed = |k: &'static str, tag: &'static str, v: f32, ink| row().key(k).gap(3.0).child(text(tag).key("t").font(skin.font(10.5, 550.0)).color(ink)).child(text(per_second(v)).key("v").font(skin.font(10.5, 550.0)).color(skin.text));
                let icon = if key == "Network" { &glyphs::NETWORK } else { &glyphs::DISK };
                let name = row().key("title").center_y().gap(6.0).child(glyphs::glyph(icon, 16.0, skin.dim)).child(text(key).key("w").font(skin.font(12.0, 600.0)).color(skin.text));
                col().key(key).label(key).role("button").focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.open_in_window(if key == "Network" { Page::Network } else { Page::Disk })).grow(1.0).flex_basis(0.0).min_w(0.0).gap(5.0).child(name).child(instrument::tracer(ui, skin, "tracer", series, 28.0))
                    .child(row().key("speeds").w_full().justify_between().child(speed("a", tags[0], v[0], skin.series[0])).child(speed("b", tags[1], v[1], skin.series[1])))
            };
            let io = row().key("io").w_full().gap(16.0).px(2.0).py(10.0).border_sides([0.0, 0.0, 1.0, 0.0], skin.hairline)
                .child(half("Network", NET, ["↓", "↑"], [s.net_down, s.net_up])).child(half("Disk", DISK, ["R", "W"], [s.disk_read, s.disk_write]));
            vec![display::overview_display(ui, skin, s, true), io, instrument::busiest_rows(ui, skin, s, true, 5)]
        }
        Theme::Aqua => {
            let traffic = row().key("traffic").w_full().h(94.0).pt(10.0).gap(20.0)
                .child(aqua_pages::traffic_part(ui, skin, Page::Network, NET, [("↓", s.net_down), ("↑", s.net_up)], true))
                .child(aqua_pages::traffic_part(ui, skin, Page::Disk, DISK, [("R", s.disk_read), ("W", s.disk_write)], true));
            vec![aqua_lcd::overview(ui, skin, s, WIDE, true), traffic, aqua_pages::busiest(ui, skin, s, 124.0)]
        }
        Theme::Classic => {
            let traffic = row().key("traffic").w_full().h(94.0).pt(10.0).gap(18.0)
                .child(platinum_pages::traffic_part(ui, skin, Page::Network, NET, [("↓", s.net_down), ("↑", s.net_up)], true))
                .child(platinum_pages::traffic_part(ui, skin, Page::Disk, DISK, [("R", s.disk_read), ("W", s.disk_write)], true));
            vec![platinum_pages::overview_box(ui, skin, s, WIDE, true), traffic, platinum_pages::busiest(ui, skin, s, 122.0)]
        }
    };
    all.push(el().key("day-cell").w_full().pt(12.0).child(day(ui, skin, s, frame)));
    all.extend(alerts(ui, skin, Some(s)));
    told.into_iter().chain(all).collect()
}

fn is_followed(ui: &Ui) -> bool { ui.followed.is_some() && ui.followed == ui.viewed }

/// Puts the server on show in a Live Activity, or ends that.
fn follow(ui: &Ui, skin: &Skin) -> El {
    let on = is_followed(ui);
    let label = if on { "Remove from Lock Screen" } else { "Show on Lock Screen" };
    tool(skin, "follow", label, on, |ink| icons::symbol("lock.iphone", 17.0, ink), move |ui, _| {
        ui.follow_told = !on;
        ui.tell(Command::Follow(if on { None } else { ui.viewed.clone() }));
    })
}

/// What came of that button.
fn follow_told(ui: &Ui, skin: &Skin) -> Option<El> {
    let words = if ui.follow_refused {
        "Live Activities are off for SpO2. Turn them on in Settings, under Apps."
    } else if ui.follow_told && is_followed(ui) {
        "On your Lock Screen for up to 8 hours."
    } else {
        return None;
    };
    let said = note(skin, "words", words).color(skin.text).live_region(LiveRegion::Polite);
    let told = el().key("told").w_full().px(10.0).py(8.0).child(said);
    let told = match skin.theme {
        Theme::Instrument => told.radius(10.0).fill(skin.accent.alpha(0.18)),
        Theme::Aqua => told.radius(6.0).fill(Color::WHITE.alpha(0.55)),
        Theme::Classic => told.fill(Color::WHITE).border(1.0, Color::BLACK),
    };
    Some(el().key("told-cell").w_full().pb(8.0).child(told))
}

/// The saved history of what was pressed last, or else of the enlarged channel.
fn day(ui: &Ui, skin: &Skin, s: &Snapshot, frame: &Frame) -> El {
    if !ui.has_history() {
        return note(skin, "server-note", readout::server_history(ui));
    }
    let page = if series(ui.page).is_empty() { readout::lead(ui, s).page() } else { ui.page };
    let title = format!("{}, last {}", page.name(), hours(ui.history_hours()));
    day_for(ui, skin, page, frame, DaySpec { plotted: series(page), label: title.clone(), title, point_color: None })
}

/// What the server on show sends a notification of. Those that are on have their limit under them, and are there even
/// without a reading.
fn alerts(ui: &Ui, skin: &Skin, s: Option<&Snapshot>) -> Option<El> {
    const ORDER: [Metric; 10] = [
        Metric::Temperature, Metric::Pressure, Metric::Cpu, Metric::Gpu, Metric::Memory, Metric::Battery, Metric::Power, Metric::Fan,
        Metric::Network, Metric::Disk,
    ];
    let server = ui.viewed.clone().unwrap_or_default();
    let chosen = ui.config.alerts_of(&server);
    if s.is_none() && chosen.is_empty() {
        return None;
    }
    let offered = |m: &Metric| chosen.iter().any(|a| a.metric == *m) || s.is_some_and(|s| m.present(s) && m.value(s).0 != MISSING);
    let set = |metric: Metric, limit: Option<u32>| {
        let server = server.clone();
        move |ui: &mut Ui, _: &mut Tx| ui.edit(|c| {
            let alerts = c.alerts.entry(server.clone()).or_default();
            alerts.retain(|a| a.metric != metric);
            alerts.extend(limit.map(|limit| Alert { metric, limit }));
            if alerts.is_empty() {
                c.alerts.remove(&server);
            }
        })
    };
    let lines = ORDER.into_iter().filter(offered).map(|metric| {
        let limit = chosen.iter().find(|a| a.metric == metric).map(|a| a.limit);
        let line = switch(skin, metric.name(), limit.is_some(), false, set(metric, limit.is_none().then(|| metric.alert_limit())));
        let step = |key: &'static str, sign: &str, about: &str, up: bool| {
            let to = metric.step_limit(limit, up).map(|to| to.or(metric.usual_limit()));
            let button = press(skin, key, sign, false, set(metric, to.unwrap_or(limit))).label(format!("{about} the limit for {}", metric.name())).min_w(TOUCH);
            button.opacity(if to.is_some() { 1.0 } else { 0.5 })
        };
        let words = limit.and_then(|limit| metric.limit_words(Some(limit)));
        let choice = words.map(|words| row().key("limit").w_full().pb(6.0).center_y().gap(6.0)
            .child(text(if metric == Metric::Battery { "When under" } else { "When over" }).key("when").grow(1.0).font(skin.body()).color(skin.dim))
            .child(step("lower", "−", "Lower", false))
            .child(row().key("value").w(70.0).justify_center().child(text(words).key("words").font(skin.strong()).color(skin.text)))
            .child(step("raise", "+", "Raise", true)));
        col().key(format!("alert-{}", metric.name())).w_full().child(row().key("line").w_full().child(line)).children(choice)
    });
    let trouble = ui.alert_troubles.get(&server).filter(|_| !chosen.is_empty());
    let mut all: Vec<El> = trouble.map(|&why| note(skin, "trouble", why).color(skin.bad).live_region(LiveRegion::Polite)).into_iter().collect();
    all.push(note(skin, "about", "Get a notification when the average over 30 seconds is past a limit. The next one comes only after the reading was back."));
    all.push(col().key("lines").w_full().children(lines));
    Some(el().key("alerts-cell").w_full().pt(12.0).child(section(skin, "alerts", "Alerts", "", all)))
}

/// Every server at once, each on a small display of its own.
fn all(ui: &Ui, skin: &Skin) -> Vec<El> {
    let mut all: Vec<El> = ui.config.servers.iter().map(|entry| {
        let color = entry.marker.color.map(|c| Color::srgb(c.hex()));
        let name = entry.name.clone();
        let made = match ui.fleet.online_frame(&name) {
            Some(frame) => card(skin, &name, color, frame),
            None => silent(skin, entry.name.clone(), ui.fleet.servers.get(&name)),
        };
        el().key(format!("card-{name}")).w_full().pb(12.0).role("button").label(name.clone()).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.view(Some(name.clone()))).child(made)
    }).collect();
    if all.is_empty() {
        // Later it is in the list of computers.
        all.push(el().key("none").w_full().pt(6.0).pb(12.0).child(section(skin, "welcome", "Watch your computers", "", vec![note(skin, "about", "Pair with a Mac or Linux computer that runs SpO2, and its readings show here while the app is open.")])));
        all.push(row().key("add-row").w_full().pt(6.0).justify_center().child(press(skin, "add", "Pair with a computer", true, |ui, _| ui.go(Page::Servers))));
    }
    all
}

fn facts(s: &Snapshot) -> String {
    let days = s.uptime_secs / 86400;
    let up = if days > 0 { format!("Up {days} days") } else { String::new() };
    let watts = if s.system_watts.is_finite() && s.system_watts > 0.0 { format!("{:.0} W", s.system_watts) } else { String::new() };
    [format!("{:.0}°", s.cpu_temp), watts, up].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn card(skin: &Skin, name: &str, color: Option<Color>, frame: &Frame) -> El {
    let s = frame.now();
    let line = frame.line(Channel::Cpu.series(), HISTORY);
    let bounds = scale(&[Channel::Cpu.series()], line.iter().copied());
    let cpu = Channel::Cpu.parts(s);
    let space = || el().key("space").grow(1.0);
    let busy = readout::busy(skin.theme, s);
    let small: Vec<(&'static str, String)> = vec![("Memory", Channel::Memory.value(s)), ("↓", per_second(s.net_down)), ("↑", per_second(s.net_up))];
    match skin.theme {
        Theme::Instrument => {
            let (ink, mute) = (hex(display::SCREEN_INK), hex(display::SCREEN_MUT));
            let mint = busy.unwrap_or(Channel::Cpu.color());
            let top = row().key("top").w_full().h(32.0).center_y().gap(7.0)
                .child(el().key("dot").size(8.0, 8.0).radius(4.0).fill(color.unwrap_or(mute)))
                .child(text(name.to_owned()).key("name").font(skin.font(13.5, 600.0)).color(ink)).child(space())
                .child(text(facts(s)).key("facts").font(mono(10.5, 400.0)).color(mute));
            let trace = Trace { line, bounds: (bounds.0, bounds.1), color: mint, colors: None, width: 1.4, fill: 0.08 };
            let end = trace.clone();
            let graph = el().key("graph").grow(1.0).flex_basis(0.0).min_w(0.0).h(50.0).shape_with(move |size, _| trace.draw(display::graticule(size), size))
                .child(display::over("end").shape_with(move |size, _| end.dot(0, size, 2.5)));
            let mid = row().key("mid").w_full().center_y().gap(14.0).child(graph).child(col().key("fig").w(80.0).child(text("CPU").key("cap").font(mono(10.0, 550.0).tracking(0.8)).color(mint)).child(display::figure(skin, cpu, [42.0, 1.01, -1.5, 2.0], mint)));
            let foot = row().key("foot").w_full().h(32.0).mt(9.0).center_y().justify_between().border_sides([1.0, 0.0, 0.0, 0.0], hex(0xb0d4dc).alpha(0.14)).children(small.into_iter().map(|(k, v)| {
                row().key(k).gap(5.0).child(text(k).key("k").font(skin.font(11.5, 400.0)).color(mute)).child(text(v).key("v").font(skin.font(11.5, 550.0)).color(ink))
            }));
            screen_box(skin, "screen", 13.0, col().w_full().px(13.0).child(top).child(mid).child(foot))
        }
        Theme::Aqua => {
            let tall = 134.0;
            let said = |k: &'static str, w: String, size: f32, ink: u32, weight: f32| text(w).key(k).font(skin.font(size, weight)).color(hex(ink));
            let top = row().key("top").w_full().h(31.0).center_y().gap(6.0).child(aqua::orb(9.0, Some(color.unwrap_or(hex(0x9a9a9a))))).child(said("name", name.to_owned(), 12.0, INK, 700.0)).child(space()).child(said("facts", facts(s), 10.5, MUTED, 400.0));
            let graph = el().key("graph").size(197.0, 53.0).shape_with(move |size, _| aqua_lcd::cells(size, &line, bounds, 3.0, None, Place { top: 32.0, tall }));
            let mid = row().key("mid").w_full().justify_between().items_start().child(graph).child(col().key("fig").w(78.0).child(aqua_lcd::caption(skin, "CPU", 10.0)).child(aqua_lcd::figure_in(skin, cpu, [39.0, 42.0, -2.5, 19.0, 4.0], busy.unwrap_or(hex(INK)))));
            let foot = row().key("foot").w_full().h(32.0).mt(11.0).center_y().justify_between().border_sides([1.0, 0.0, 0.0, 0.0], hex(0x5a6140).alpha(0.24)).children(small.into_iter().map(|(k, v)| {
                row().key(k).gap(5.0).child(said("k", k.into(), 11.0, MUTED, 400.0)).child(said("v", v, 11.0, INK, 400.0))
            }));
            aqua_lcd::screen(tall, 7.0, col().key("inside").w_full().h_full().px(12.0).child(top).child(mid).child(foot))
        }
        Theme::Classic => {
            let plain = |k: &'static str, w: String, size: f32, ink: Color| text(w).key(k).font(skin.font(size, 400.0)).color(ink);
            let top = platinum_pages::bar("top", 25.0, false).px(9.0).gap(7.0).child(platinum_pages::lamp(color)).child(platinum_pages::title(skin, name.to_owned()).key("name")).child(space()).child(plain("facts", facts(s), 10.0, skin.dim));
            let lines = [line];
            let graph = el().key("graph").size(196.0, 50.0).shape_with(move |[w, h], _| charts::stepped(Shape::new(), [1.0, 0.0, w - 1.0, h - 1.0], &lines, None, bounds, HISTORY, None).rect([0.0, 0.0, 1.0, h], Color::BLACK).rect([0.0, h - 1.0, w, 1.0], Color::BLACK));
            let mid = row().key("mid").w_full().px(9.0).pt(10.0).justify_between().items_start().child(graph).child(col().key("fig").w(80.0).child(platinum_pages::title(skin, "CPU").key("cap")).child(platinum_pages::figure_in(skin, cpu, [36.0, 40.0, 18.0, 3.0], busy.unwrap_or(skin.text))));
            let foot = platinum_pages::bar("foot", 26.0, true).px(9.0).justify_between().children(small.into_iter().map(|(k, v)| row().key(k).gap(4.0).child(plain("k", k.into(), 11.0, skin.dim)).child(plain("v", v, 11.0, skin.text))));
            platinum_pages::screen(133.0, col().child(top).child(mid).child(space()).child(foot))
        }
    }
}

/// A server with nothing to show, and why.
fn silent(skin: &Skin, name: String, server: Option<&ServerSnapshot>) -> El {
    let again = server.is_some_and(|s| matches!(s.state, ServerState::Down(_))).then(|| {
        let name = name.clone();
        let act = move |ui: &mut Ui, _: &mut Tx| ui.tell(Command::TestServer(name.clone()));
        if skin.framed() {
            return press(skin, "again", "Try again", false, act);
        }
        // The display is dark, whatever the page is.
        row().key("again").role("button").label("Try again").focusable(true).h(TOUCH).px(16.0).center().radius(TOUCH / 2.0).fill(Color::WHITE.alpha(0.13)).on_press(act)
            .child(text("Try again").key("words").font(skin.font(12.5, 500.0)).color(hex(display::SCREEN_INK)).a11y_hidden())
    });
    let why = match server.map(|s| (&s.state, s.last_reading)) {
        Some((ServerState::Down(_), Some(at))) => format!("Offline since {}", short_time(at)),
        Some((ServerState::Down(_), None)) => "Offline".to_owned(),
        _ => "Connecting…".to_owned(),
    };
    let (ink, mute) = match skin.theme {
        Theme::Instrument => (hex(display::SCREEN_INK), hex(display::SCREEN_MUT)),
        Theme::Aqua => (hex(INK), hex(MUTED)),
        Theme::Classic => (skin.text, skin.dim),
    };
    let size = if skin.framed() { 11.0 } else { 11.5 };
    let body = |lamp: El| row().key("inside").w_full().h_full().pl(12.0).pr(9.0).center_y().gap(7.0).child(lamp)
        .child(col().key("words").grow(1.0).flex_basis(0.0).min_w(0.0).gap(3.0).child(text(name).key("name").truncate().font(if skin.classic_look() { skin.display(12.0, 400.0) } else { skin.font(size + 1.5, 600.0) }).color(ink))
        .child(text(why).key("why").font(skin.font(size, 400.0)).color(mute))).children(again);
    match skin.theme {
        Theme::Instrument => screen_box(skin, "screen", 13.0, el().h(58.0).child(body(dot_of(None, mute)))),
        Theme::Aqua => aqua_lcd::screen(58.0, 7.0, body(aqua::orb(9.0, None))),
        Theme::Classic => platinum_pages::screen(56.0, el().child(body(platinum_pages::lamp(None)))),
    }
}

/// A name and a switch, to press anywhere along the line. One that is `off_limits` can't be switched on now.
fn switch(skin: &Skin, name: &'static str, on: bool, off_limits: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let words = text(name).key("words").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(if off_limits { skin.dim } else { skin.text }).a11y_hidden();
    let line = row().key(format!("switch-{name}")).role("switch").label(name).checked(on).focusable(true).h(TOUCH).grow(1.0).flex_basis(0.0).min_w(0.0).center_y().gap(8.0)
        .child(words).child(switch_face(skin, "mark", on).a11y_hidden());
    if off_limits { line.disabled(true).opacity(0.5) } else { line.on_press(act) }
}

fn settings(ui: &Ui, skin: &Skin) -> Vec<El> {
    const THEMES: [Theme; 3] = [Theme::Instrument, Theme::Aqua, Theme::Classic];
    let gap = |key: &'static str, inside: El| el().key(key).w_full().pt(6.0).pb(8.0).child(inside);
    let themes = THEMES.map(|theme| Choice { dot: None, words: theme.name().to_owned(), on: theme == ui.config.theme }).into();
    let themes = choices(skin, "themes", "Theme", themes, |segment, i| {
        segment.role("radio").label(THEMES[i].name()).checked(THEMES[i] == ui.config.theme).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.set_theme(THEMES[i]))
    });
    let activity = &ui.config.activity;
    let mains = Activity::MAINS.map(|m| Choice { dot: None, words: if m == Metric::Temperature { "Temp" } else { m.name() }.to_owned(), on: m == activity.main }).into();
    let mains = choices(skin, "main", "Main reading", mains, |segment, i| {
        let metric = Activity::MAINS[i];
        segment.role("radio").label(metric.name()).checked(metric == ui.config.activity.main).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.edit(|c| {
            c.activity.main = metric;
            c.activity.repair();
        }))
    });
    let full = activity.others.len() >= Activity::MOST;
    let others: Vec<Metric> = activity.choices().collect();
    let others = others.chunks(2).enumerate().map(|(i, pair)| {
        let cells = pair.iter().map(|&metric| {
            let on = activity.others.contains(&metric);
            let name = if metric == Metric::Pressure { "Pressure" } else { metric.name() };
            switch(skin, name, on, full && !on, move |ui, _| ui.edit(|c| c.activity.toggle(metric)))
        });
        row().key(format!("pair-{i}")).w_full().gap(16.0).children(cells).children((pair.len() == 1).then(|| el().key("space").grow(1.0).flex_basis(0.0)))
    });
    let mut shown = vec![mains, note(skin, "others-note", "Under it, up to four of these:")];
    shown.extend(others);
    let servers = ui.config.servers.iter().map(|server| {
        let live = ui.fleet.servers.get(&server.name);
        let status = match live.map(|s| &s.state) {
            Some(ServerState::Online) => live.and_then(|s| s.note.clone()).unwrap_or_else(|| "Live".to_owned()),
            Some(ServerState::Down(trouble)) => trouble_reason(trouble),
            _ => "Connecting…".to_owned(),
        };
        let (name, sure) = (server.name.clone(), ui.removing.as_ref() == Some(&server.name));
        let remove = press(skin, "remove", if sure { "Remove?" } else { "Remove" }, sure, move |ui, _| {
            if ui.removing.take().as_ref() == Some(&name) { ui.remove_server(&name) } else { ui.removing = Some(name.clone()) }
        });
        let words = col().key("words").grow(1.0).flex_basis(0.0).min_w(0.0).gap(2.0)
            .child(text(server.name.clone()).key("name").truncate().font(skin.strong()).color(skin.text))
            .child(note(skin, "status", status));
        row().key(format!("server-{}", server.name)).w_full().center_y().gap(10.0).child(words).child(remove.label(format!("Remove {}", server.name)))
    });
    let mut listed: Vec<El> = servers.collect();
    if !listed.is_empty() {
        listed.push(note(skin, "still-listed", "Once removed here, also remove this iPhone in SpO2 on that computer, under Servers."));
    }
    listed.push(row().key("add-row").w_full().child(press(skin, "add", "Pair with a computer", false, |ui, _| ui.go(Page::Servers))));
    vec![
        gap("theme-cell", section(skin, "theme", "Theme", "", vec![themes])),
        gap("activity-cell", section(skin, "activity", "Live Activity", "", shown)),
        gap("servers-cell", section(skin, "servers", "Computers", "", listed)),
        gap("about-cell", note(skin, "about", format!("SpO2 {}. Readings come straight from your computers and stay on this iPhone. Those for a Live Activity or an alert also pass through SpO2’s relay and Apple, encrypted.", env!("CARGO_PKG_VERSION")))),
    ]
}

/// Sends off a pairing code, or the link a QR code holds. Copied from a terminal or a message, it may have come with spaces and line breaks.
fn pair(ui: &mut Ui, given: &str) {
    let code: String = given.chars().filter(|c| !c.is_whitespace() && *c != '\u{2060}').collect::<String>().replacen("://", "/", 1);
    let known = code.starts_with("spo2-pair/");
    ui.server_error = (!known).then(|| "That isn’t a pairing code. One starts with spo2-pair/.".to_owned());
    if known {
        ui.tell(Command::PairServer(code));
    }
}

fn pairing(ui: &Ui, skin: &Skin) -> Vec<El> {
    let paste = press(skin, "paste", "Paste the code", true, |_, tx| {
        tx.read_clipboard(|ui: &mut Ui, content, _| pair(ui, content.text()));
    });
    let field = text_input(&ui.server_draft, skin.body())
        .key("code-input")
        .label("Pairing code")
        .single_line()
        .color(skin.text)
        .placeholder("Or enter it here", skin.dim)
        .on_edit(|ui: &mut Ui| &mut ui.server_draft)
        .on_submit(|ui: &mut Ui, _: &mut Tx| pair(ui, &ui.server_draft.text.clone()));
    let face = if skin.dark { Color::WHITE.alpha(0.08) } else { Color::WHITE };
    let edge = if skin.classic_look() { Color::BLACK } else { skin.hairline };
    let field = row().key("box").h(TOUCH).px(10.0).center_y().radius(skin.corner().min(9.0)).fill(face).border(1.0, edge).grow(1.0).flex_basis(0.0).min_w(0.0).child(field.w_full().h_full().py(10.0));
    let entry = row().key("entry").w_full().center_y().gap(8.0).child(field).child(press(skin, "pair", "Pair", false, |ui, _| pair(ui, &ui.server_draft.text.clone())));
    let news = |key: &'static str, words: &String| note(skin, key, words).live_region(LiveRegion::Polite);
    let kinds = ["Mac", "Linux"];
    let tabs = kinds.iter().enumerate().map(|(i, words)| Choice { dot: None, words: (*words).to_owned(), on: ui.pair_linux == (i == 1) }).collect();
    let tabs = choices(skin, "kinds", "Kind of computer", tabs, |segment, i| {
        segment.role("radio").label(kinds[i]).checked(ui.pair_linux == (i == 1)).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.pair_linux = i == 1)
    });
    let step = |number: &'static str, what: &str, how: &str| {
        let edge = if skin.classic_look() { Color::BLACK } else { skin.dim };
        let badge = row().key("badge").size(24.0, 24.0).radius(if skin.classic_look() { 0.0 } else { 12.0 }).border(1.0, edge).center().child(text(number).key("number").font(skin.strong()).color(skin.text));
        let words = col().key("words").grow(1.0).flex_basis(0.0).min_w(0.0).gap(2.0).child(text(what.to_owned()).key("what").w_full().wrap().font(skin.strong()).color(skin.text)).child(note(skin, "how", how));
        row().key(format!("step-{number}")).w_full().items_start().gap(10.0).child(badge).child(words)
    };
    let first = if ui.pair_linux {
        vec![step("1", "Run spo2 pair", "In a terminal on that computer. It shows a QR code.")]
    } else {
        vec![step("1", "Open Servers in SpO2", "On that Mac."), step("2", "Choose Make a code", "It shows a QR code.")]
    };
    let last = step(if ui.pair_linux { "2" } else { "3" }, "Point the Camera app at the QR code", "Then tap the link that appears. The code works once, within ten minutes.");
    let steps = [tabs].into_iter().chain(first).chain([last]).chain([
        note(skin, "or", "No QR code? Copy the code and paste it here. One copied on a Mac with your Apple Account is ready to paste."),
        row().key("paste-row").w_full().child(paste),
        entry,
    ]);
    let steps = steps.chain(ui.server_error.as_ref().map(|why| news("error", why).color(skin.bad))).chain(ui.fleet.pairing.as_ref().map(|said| news("pairing", said)));
    vec![el().key("pair-cell").w_full().pt(6.0).child(section(skin, "pair", "Pair with a computer", "", steps.collect()))]
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use rune::{Env, Runtime};

    use super::*;
    use crate::config::Config;
    use crate::monitor::Surface;
    use crate::server_list::ServerEntry;

    fn phone(theme: Theme, page: Page, viewed: Option<&str>, choosing: bool) -> Runtime<Ui> {
        let servers = ["studio", "box"].map(ServerEntry::new).into();
        let alerts = [("studio".to_owned(), vec![Alert { metric: Metric::Temperature, limit: 85 }])].into();
        let mut ui = Ui::new(Config { theme, servers, alerts, ..Config::default() }, channel().0, |_, _| {}).for_surface(Surface::Phone);
        ui.zoom = SIZE.0 / ACROSS;
        let frame = crate::sample_frame();
        let down = ServerSnapshot { state: ServerState::Down(crate::ssh::Trouble::Unreachable(String::new())), ..ServerSnapshot::default() };
        let live = ServerSnapshot { state: ServerState::Online, frame: Some(frame), ..ServerSnapshot::default() };
        ui.receive_fleet(std::sync::Arc::new(crate::fleet::FleetSnapshot { servers: [("studio".to_owned(), live), ("box".to_owned(), down)].into(), ..Default::default() }));
        ui.view(viewed.map(str::to_owned));
        ui.page = page;
        ui.choosing = choosing;
        let mut rt = Runtime::new(ui, view, SIZE, Env::new(true, 3.0));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    #[test]
    fn a_widget_opens_its_server() {
        let servers = ["me@studio.local", "box"].map(ServerEntry::new).into();
        let mut ui = Ui::new(Config { servers, ..Config::default() }, channel().0, |_, _| {}).for_surface(Surface::Phone);
        ui.go(Page::General);
        // As `link` in ios/swift/Look.swift writes it.
        opened(&mut ui, "spo2://computer/me%40studio%2Elocal");
        assert_eq!((ui.viewed.as_deref(), ui.page), (Some("me@studio.local"), Page::Overview));
        opened(&mut ui, "spo2://computer/gone");
        assert_eq!(ui.viewed.as_deref(), Some("me@studio.local"));
    }

    #[test]
    fn a_finger_can_press_everything() {
        for theme in [Theme::Instrument, Theme::Aqua, Theme::Classic] {
            for (page, viewed, choosing) in [(Page::Overview, None, false), (Page::Overview, None, true), (Page::Overview, Some("studio"), false), (Page::Overview, Some("box"), false), (Page::General, None, false), (Page::Servers, None, false)] {
                let rt = phone(theme, page, viewed, choosing);
                let pressed: Vec<_> = rt.elements().into_iter().filter(|e| e.focusable).collect();
                assert!(pressed.len() >= 2, "{theme:?} {page:?} {viewed:?}");
                for e in pressed {
                    let [_, _, w, h] = e.rect;
                    let zoom = SIZE.0 / ACROSS;
                    assert!(w * zoom >= 44.0 && h * zoom >= 44.0, "{theme:?} {page:?} {viewed:?}: {} is {w} by {h}", e.path);
                }
            }
        }
    }
}
