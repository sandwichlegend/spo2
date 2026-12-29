//! The iPhone app: every paired server at once, or one of them as the popover shows it, the app's settings,
//! and pairing. What the finger presses is at least 44 of the screen's points each way.

use std::time::{Duration, Instant};

use rune::{Align, Anim, Color, Cx, Drag, Edge, El, LiveRegion, Phase, ScrollSpec, Shape, Side, Spring, SpringPair, SwipeEdge, Transition, Tx, col, el, row, text, text_input};

use super::aqua_lcd::{self, INK, MUTED, Place};
use super::instrument::{self, display::{self, Trace, mono, screen_box}, glyphs};
use super::pages::{DaySpec, day_for, series};
use super::parts::{note, press, quiet_fill, section};
use super::readout::{self, DISK, NET, Reach, Silence, TOUCH};
use super::skin::{Skin, hex};
use super::{Channel, Page, Ui, aqua, aqua_pages, charts, icons, platinum, platinum_pages};
use crate::config::{Activity, Alert, Metric, Theme};
use crate::engine::Snapshot;
use crate::fleet::{ServerSnapshot, ServerState};
use crate::frame::{Frame, HISTORY, MISSING, Series, hours, per_second, scale};
use crate::monitor::Command;
use crate::times::short_time;

/// An iPhone's screen, for pictures and tests.
pub const SIZE: (f32, f32) = (402.0, 874.0);
/// Every iPhone gets the same layout, this many of our points across. [`Ui::zoom`] makes up the difference.
pub const ACROSS: f32 = 335.0;
const PAD: f32 = 12.0;
const WIDE: f32 = ACROSS - 2.0 * PAD;
/// How much of its strength an old reading keeps.
const OLD: f32 = 0.55;
/// How a page slides over another, about as iOS does it.
const SLIDE: Spring = Spring::new(0.4, 0.0);
/// How long the user is told what the phone button did.
const TOLD: Duration = Duration::from_secs(4);

/// What a menu on the phone is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Down {
    Computers,
    AddAlert,
    /// The Live Activity's large reading, or one of the small ones by its place.
    Main,
    Small(usize),
}

pub fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    cx.zoom(ui.zoom);
    let [top, _, bottom, _] = cx.safe_area().map(|inset| inset / ui.zoom);
    let keyboard = cx.keyboard_inset() / ui.zoom;
    let skin = Skin { text_size: cx.system_text_scale().clamp(0.85, 1.6), ..ui.skin(cx) };
    let skin = if skin.framed() { skin } else { skin.floating() };
    // The page with all servers lies under every other, which slides over it and is pulled off again.
    let place = Screen::of(ui);
    let covered = if place == Screen::All { 0.0 } else { 1.0 - ui.pulled / ACROSS };
    let page = |place: Screen| {
        let (key, inside) = match place {
            Screen::All => ("all", all(ui, &skin)),
            Screen::Server => ("server", server(ui, &skin)),
            Screen::Settings => ("settings", settings(ui, &skin)),
            Screen::Pairing => ("pairing", pairing(ui, &skin)),
        };
        // Each keeps its own scroll position.
        let list = col().key(key).w_full().grow(1.0).flex_basis(0.0).min_h(0.0).scroll(ScrollSpec::default()).px(PAD).pb(10.0 + if keyboard > 0.0 { 0.0 } else { bottom }).children(inside);
        let whose = if place == Screen::Server { ui.viewed.as_deref().unwrap_or_default() } else { "" };
        col().key(format!("{key} {whose}")).w_full().h_full().pt(top).transition(Transition::none()).child(title(ui, &skin, place)).child(list).child(el().key("foot").h(keyboard))
    };
    let motion = if ui.pulled == 0.0 { SLIDE.into() } else { Anim::INSTANT };
    let layer = |key: &'static str, page: El| {
        let layer = col().key(key).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).offset_motion(motion);
        let layer = match skin.theme {
            Theme::Instrument => layer.fill(hex(if skin.dark { 0x1e1e20 } else { 0xf2f2f4 })),
            Theme::Aqua => layer.children(aqua::sheet(true)),
            Theme::Classic => layer.fill(hex(0xdddddd)),
        };
        layer.child(page)
    };
    let under = layer("under", page(Screen::All)).offset(-0.3 * ACROSS * covered, 0.0);
    let under = if place == Screen::All { under } else { under.inert().a11y_hidden() };
    let shade = el().key("shade").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(Color::BLACK).opacity(0.14 * covered).inert().a11y_hidden();
    let over = (place != Screen::All).then(|| {
        // It leaves from where the finger let go of it, in step with the page under it.
        let slide = Transition::asymmetric(Transition::move_edge(Edge::Trailing), Transition::offset(ACROSS - ui.pulled, 0.0)).fade_last(0.01).springs(SpringPair::new(SLIDE, SLIDE));
        layer("over", page(place)).offset(ui.pulled, 0.0).transition(slide)
    });
    let screens = el().key("screens").w_full().h_full().clip_x().child(under).child(shade).children(over);
    // A graph under the finger keeps its own drag, but not one from the edge.
    let screens = if place == Screen::All { screens } else {
        screens.on_drag(|ui: &mut Ui, drag, tx: &mut Tx| pull(ui, drag, tx)).claims_drag_axis(true).touch_drag_axis(true)
            .on_edge_drag(SwipeEdge::Left, 20.0, |ui: &mut Ui, drag, tx: &mut Tx| pull(ui, drag, tx))
    };
    col().key("phone").w_full().h_full().child(screens).children(follow_told(ui, &skin, top + 52.0)).children(ui.let_down.and_then(|down| menu(ui, &skin, down)))
}

/// What fills the screen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    All,
    Server,
    Settings,
    Pairing,
}

impl Screen {
    fn of(ui: &Ui) -> Self {
        match ui.page {
            Page::General => Self::Settings,
            Page::Servers => Self::Pairing,
            _ if ui.viewed.is_some() => Self::Server,
            _ => Self::All,
        }
    }
}

/// Moves the page with the finger, and back to all servers once it lets go far enough or fast enough.
fn pull(ui: &mut Ui, drag: &Drag, tx: &mut Tx) {
    let by = (drag.dx / ui.zoom).clamp(0.0, ACROSS);
    // Also while it moves, as the last move may share a frame with letting go, which would then land at once.
    tx.animated();
    if drag.phase != Phase::Up {
        ui.pulled = by;
        return;
    }
    ui.pulled = 0.0;
    let speed = drag.velocity[0];
    let flicked = speed > 300.0 && by > 15.0;
    if !drag.cancelled() && speed > -300.0 && (flicked || by > ACROSS * 0.35) {
        go_back(ui);
    }
}

fn go_back(ui: &mut Ui) {
    ui.view(None);
    ui.go(Page::Overview);
}

/// The camera read a pairing code, or a widget about one server was pressed.
#[cfg(any(test, target_os = "ios"))]
pub fn opened(ui: &mut Ui, link: &str) {
    if let Some(name) = link.strip_prefix("spo2://computer/").map(unescaped) {
        if ui.config.server(&name).is_some() {
            ui.let_down = None;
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
    go_back(ui);
}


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
fn title(ui: &Ui, skin: &Skin, place: Screen) -> El {
    let words = match place {
        Screen::Settings => "Settings".to_owned(),
        Screen::Pairing => "Pair".to_owned(),
        Screen::Server => ui.viewed.clone().unwrap_or_default(),
        Screen::All if ui.config.servers.is_empty() => "SpO2".to_owned(),
        Screen::All => ALL.to_owned(),
    };
    let on_one = place == Screen::Server;
    let about_app = matches!(place, Screen::Settings | Screen::Pairing);
    let font = if skin.classic_look() { skin.display(skin.sized_in_line(18.0), 400.0) } else { skin.font(skin.sized_in_line(18.0), 700.0) };
    let status = on_one.then(|| match skin.theme {
        Theme::Instrument => instrument::status(ui, skin, true),
        Theme::Aqua => aqua_pages::status(ui, skin, true),
        Theme::Classic => platinum_pages::status(ui, skin, true),
    });
    let back = on_one.then(|| {
        let sign = |ink| el().key("sign").size(9.0, 15.0).a11y_hidden().shape(Shape::new().stroke(vec![[7.5, 1.0], [1.5, 7.5], [7.5, 14.0]], 2.0, ink));
        tool(skin, "back", "All computers", false, sign, |ui, _| go_back(ui))
    });
    let end = if about_app {
        Some(press(skin, "done", "Done", false, |ui, _| go_back(ui)))
    } else if on_one {
        // There is nothing to put there of one that is offline.
        (is_online(ui) || is_followed(ui)).then(|| follow(ui, skin))
    } else {
        let sign = |ink| match skin.theme {
            Theme::Instrument => glyphs::glyph(&glyphs::GEAR, 19.0, ink),
            Theme::Aqua => icons::symbol("gearshape.fill", 15.0, ink),
            Theme::Classic => icons::art(Page::General, 16.0),
        };
        Some(tool(skin, "settings", "Settings", false, sign, |ui, _| ui.go(Page::General)))
    };
    let name = text(words.clone()).key("name").font(font).color(skin.text).truncate().min_w(0.0);
    let name = if about_app || ui.config.servers.is_empty() {
        row().key("place").child(name)
    } else {
        let arrow = el().key("arrow").size(11.0, 7.0).a11y_hidden();
        let arrow = match skin.theme {
            Theme::Instrument => arrow.shape(Shape::new().stroke(vec![[1.0, 1.0], [5.5, 5.5], [10.0, 1.0]], 1.8, skin.dim)),
            _ => arrow.shape(Shape::new().fill(vec![[0.0, 0.5], [11.0, 0.5], [5.5, 6.5]], hex(0x333333))),
        };
        row().key("computer").role("button").label(format!("Computer: {words}")).focusable(true).h(TOUCH).max_w_full().center_y().gap(7.0)
            .on_press(|ui: &mut Ui, _: &mut Tx| ui.let_down = Some(Down::Computers))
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
        let said = text(words).key("words").truncate().font(skin.font(skin.sized_in_line(13.0).min(14.0), if on && !skin.framed() { 600.0 } else { 400.0 })).color(ink).a11y_hidden();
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

/// One thing to choose in a menu.
struct Line {
    key: String,
    words: String,
    /// A light before the words, and its colour if it is lit.
    lamp: Option<Option<Color>>,
    state: String,
    on: bool,
    act: Box<dyn Fn(&mut Ui)>,
}

/// The menu that is let down.
fn menu(ui: &Ui, skin: &Skin, down: Down) -> Option<El> {
    let choice = |metric: Metric, on: bool, state: String, act: Box<dyn Fn(&mut Ui)>| Line { key: metric.name().to_owned(), words: metric.name().to_owned(), lamp: None, state, on, act };
    let activity = &ui.config.activity;
    let (anchor, label, lines, foot) = match down {
        Down::Computers => {
            let (seats, _) = readout::seats(ui, usize::MAX);
            let to = |server: Option<String>| -> Box<dyn Fn(&mut Ui)> { Box::new(move |ui| ui.view(server.clone())) };
            let all = Line { key: "all".to_owned(), words: ALL.to_owned(), lamp: None, state: String::new(), on: ui.viewed.is_none(), act: to(None) };
            let lines = [all].into_iter().chain(seats.into_iter().map(|seat| {
                let (lamp, state) = match seat.reach {
                    Reach::Online => (Some(seat.color.unwrap_or(skin.dim)), ""),
                    Reach::Offline => (None, "Offline"),
                    Reach::Connecting => (None, "Connecting…"),
                };
                Line { key: format!("to-{}", seat.name), words: seat.name.clone(), lamp: Some(lamp), state: state.to_owned(), on: seat.on, act: to(Some(seat.name)) }
            }));
            ("computer".to_owned(), "Computer", lines.collect(), Some("Pair with a computer"))
        }
        Down::AddAlert => {
            let server = ui.viewed.clone()?;
            let lines = alerts_left(ui).into_iter().map(|metric| {
                let (server, limit) = (server.clone(), metric.alert_limit());
                choice(metric, false, limit_words(metric, limit), Box::new(move |ui| set_alert(ui, &server, metric, Some(limit))))
            });
            ("add-alert".to_owned(), "Reading", lines.collect::<Vec<_>>(), None)
        }
        Down::Main => {
            let lines = Activity::MAINS.map(|metric| choice(metric, metric == activity.main, String::new(), Box::new(move |ui| ui.edit(|c| c.activity.lead(metric)))));
            ("activity-main".to_owned(), "Main reading", lines.into(), None)
        }
        Down::Small(at) => {
            let now = activity.others.get(at).copied();
            let none = now.map(|_| Line { key: "none".to_owned(), words: "None".to_owned(), lamp: None, state: String::new(), on: false, act: Box::new(move |ui| ui.edit(|c| c.activity.put(at, None))) });
            let free = activity.choices().filter(|m| Some(*m) == now || !activity.others.contains(m));
            let lines = free.map(|metric| choice(metric, Some(metric) == now, String::new(), Box::new(move |ui| ui.edit(|c| c.activity.put(at, Some(metric))))));
            (format!("activity-{at}"), "Small reading", none.into_iter().chain(lines).collect(), None)
        }
    };
    let choosing = lines.iter().any(|line| line.on);
    let framed = skin.framed();
    let tall = skin.sized(TOUCH + 2.0).max(TOUCH + 2.0);
    let lines = lines.into_iter().map(|Line { key, words, lamp, state, on, act }| {
        let ink = if on && framed { Color::WHITE } else { skin.text };
        let lamp = lamp.map(|color| match skin.theme {
            Theme::Aqua => aqua::orb(10.0, color),
            Theme::Classic => platinum_pages::lamp(color),
            Theme::Instrument => dot_of(color, skin.dim),
        });
        let check = el().key("check").size(11.0, 11.0).a11y_hidden();
        let check = if on { check.shape(Shape::new().stroke(vec![[1.0, 6.0], [4.0, 9.5], [10.0, 1.0]], 1.8, if framed { ink } else { skin.accent })) } else { check };
        let line = row().key(key).role("menuitemradio").label(format!("{words} {state}").trim_end().to_owned()).checked(on).focusable(true).w_full().h(tall).px(12.0).center_y().gap(9.0);
        let line = match skin.theme {
            Theme::Aqua if on => line.fill(hex(aqua::CHOSEN)),
            Theme::Classic if on => line.fill(hex(0x333399)),
            _ => line,
        };
        line.children(choosing.then_some(check)).children(lamp)
            .child(text(words).key("words").truncate().grow(1.0).flex_basis(0.0).min_w(0.0).font(skin.font(skin.sized(14.0), if on && !framed { 600.0 } else { 400.0 })).color(ink).a11y_hidden())
            .child(text(state).key("state").font(skin.font(skin.sized_in_line(11.0), 400.0)).color(if on && framed { ink } else { skin.dim }).a11y_hidden())
            .on_press(move |ui: &mut Ui, _: &mut Tx| {
                ui.let_down = None;
                act(ui);
            })
    });
    let list = col().key("list").w_full().max_h(440.0).min_h(0.0).shrink().scroll(ScrollSpec::default()).children(lines);
    let foot = foot.map(|words| {
        let plus = el().key("plus").size(11.0, 11.0).a11y_hidden().shape(Shape::new().rect([5.0, 0.5, 1.5, 10.0], skin.text).rect([0.75, 4.75, 10.0, 1.5], skin.text));
        row().key("add").role("menuitem").label(words).focusable(true).w_full().h(tall).px(12.0).center_y().gap(9.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], if skin.classic_look() { Color::BLACK } else { skin.hairline })
            .child(plus).child(text(words).key("words").truncate().font(skin.font(skin.sized(14.0), 400.0)).color(skin.text).a11y_hidden())
            .on_press(|ui: &mut Ui, _: &mut Tx| {
                ui.let_down = None;
                ui.go(Page::Servers);
            })
    });
    let list = col().key("all").w_full().min_h(0.0).shrink().child(list).children(foot);
    let menu = col().key("menu").role("menu").label(label).w(if skin.text_size > 1.2 { 280.0 } else { 230.0 });
    let menu = match skin.theme {
        Theme::Instrument => menu.py(4.0).radius(14.0).fill(hex(if skin.dark { 0x2c2c2f } else { 0xffffff })).border(0.6, skin.hairline).shadow(6.0, 24.0, Color::BLACK.alpha(0.35)).child(list),
        Theme::Aqua => aqua::menu(menu.child(list), true),
        Theme::Classic => platinum::menu(menu.child(list)),
    };
    Some(menu.anchored_fit(anchor, Side::Bottom, Align::Start, 2.0).modal(true, |ui: &mut Ui| ui.let_down = None).hit())
}

fn is_online(ui: &Ui) -> bool { ui.viewed.as_ref().is_some_and(|name| ui.fleet.online_frame(name).is_some()) }

/// Why a server that has old readings has no new ones. One that only takes a moment to answer needs no words.
fn gone(ui: &Ui, skin: &Skin) -> Option<El> {
    let Silence { title, reason, action, last } = readout::silence(ui);
    let action = action?;
    let again = press(skin, "again", if matches!(action, readout::Remedy::TryAgain(_)) { "Try again" } else { action.words() }, false, move |ui, _| action.act(ui, true));
    let body = reason.map(|why| note(skin, "why", format!("{}.", why.trim_end_matches('.')))).into_iter().chain(last.map(|last| note(skin, "last", format!("{last}.")))).chain([row().key("again-row").w_full().child(again)]);
    Some(el().key("gone-cell").w_full().pb(12.0).child(section(skin, "gone", &title, "", body.collect())))
}

/// One server: the popover's display, its saved history right under it, the busiest processes and the alerts.
fn server(ui: &Ui, skin: &Skin) -> Vec<El> {
    let refused = ui.follow_refused.map(|why| el().key("refused-cell").w_full().pb(8.0).child(banner(skin, "refused", why)));
    let (Some(frame), Some(s)) = (ui.source(), ui.shown()) else {
        let quiet = match skin.theme {
            Theme::Instrument => display::offline_display(ui, skin, true, 260.0),
            Theme::Aqua => aqua_lcd::quiet(ui, skin, 260.0, true),
            Theme::Classic => platinum_pages::quiet(ui, skin, 260.0, true),
        };
        return refused.into_iter().chain([quiet]).chain(alerts(ui, skin, None)).collect();
    };
    let live = is_online(ui);
    let page = readout::day_page(ui, s);
    // The one whose history is under them.
    let lit = |part: El, of: Page| {
        let part = part.px(7.0).py(5.0);
        let part = if of == page { part.fill(skin.accent.alpha(0.13)) } else { part };
        if skin.classic_look() { part } else { part.radius(8.0) }
    };
    let [screen, traffic, busiest] = match skin.theme {
        Theme::Instrument => {
            let half = |key: &'static str, series, tags: [&'static str; 2], v: [f32; 2]| {
                let speed = |k: &'static str, tag: &'static str, v: f32, ink| row().key(k).gap(3.0).child(text(tag).key("t").font(skin.font(10.5, 550.0)).color(ink)).child(text(per_second(v)).key("v").font(skin.font(10.5, 550.0)).color(skin.text));
                let icon = if key == "Network" { &glyphs::NETWORK } else { &glyphs::DISK };
                let name = row().key("title").center_y().gap(6.0).child(glyphs::glyph(icon, 16.0, skin.dim)).child(text(key).key("w").font(skin.font(12.0, 600.0)).color(skin.text));
                lit(col(), if key == "Network" { Page::Network } else { Page::Disk }).key(key).label(key).role("button").focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.open_in_window(if key == "Network" { Page::Network } else { Page::Disk })).grow(1.0).flex_basis(0.0).min_w(0.0).gap(5.0).child(name).child(instrument::tracer(ui, skin, "tracer", series, 28.0))
                    .child(row().key("speeds").w_full().justify_between().child(speed("a", tags[0], v[0], skin.series[0])).child(speed("b", tags[1], v[1], skin.series[1])))
            };
            let io = row().key("io").w_full().gap(4.0).pt(8.0)
                .child(half("Network", NET, ["↓", "↑"], [s.net_down, s.net_up])).child(half("Disk", DISK, ["R", "W"], [s.disk_read, s.disk_write]));
            [display::overview_display(ui, skin, s, true), io, instrument::busiest_rows(ui, skin, s, true, 5)]
        }
        Theme::Aqua => {
            let traffic = row().key("traffic").w_full().h(94.0).pt(8.0).gap(6.0)
                .child(lit(aqua_pages::traffic_part(ui, skin, Page::Network, NET, [("↓", s.net_down), ("↑", s.net_up)], true), Page::Network))
                .child(lit(aqua_pages::traffic_part(ui, skin, Page::Disk, DISK, [("R", s.disk_read), ("W", s.disk_write)], true), Page::Disk));
            [aqua_lcd::overview(ui, skin, s, WIDE, true), traffic, aqua_pages::busiest(ui, skin, s, 124.0)]
        }
        Theme::Classic => {
            let traffic = row().key("traffic").w_full().h(94.0).pt(8.0).gap(4.0)
                .child(lit(platinum_pages::traffic_part(ui, skin, Page::Network, NET, [("↓", s.net_down), ("↑", s.net_up)], true), Page::Network))
                .child(lit(platinum_pages::traffic_part(ui, skin, Page::Disk, DISK, [("R", s.disk_read), ("W", s.disk_write)], true), Page::Disk));
            [platinum_pages::overview_box(ui, skin, s, WIDE, true), traffic, platinum_pages::busiest(ui, skin, s, 122.0)]
        }
    };
    let day = el().key("day-cell").w_full().pt(8.0).pb(12.0).child(day(ui, skin, s, frame, page));
    let readings = col().key("readings").w_full().opacity(if live { 1.0 } else { OLD }).children([screen, traffic, day, busiest]);
    let gone = if live { None } else { gone(ui, skin) };
    refused.into_iter().chain(gone).chain([readings]).chain(alerts(ui, skin, Some(s))).collect()
}

fn is_followed(ui: &Ui) -> bool { ui.viewed.as_ref().is_some_and(|name| ui.followed.contains(name)) }

/// Puts the server on show in a Live Activity, or ends that.
fn follow(ui: &Ui, skin: &Skin) -> El {
    let on = is_followed(ui);
    let label = if on { "Remove from Lock Screen" } else { "Show on Lock Screen" };
    tool(skin, "follow", label, on, |ink| icons::symbol("lock.iphone", 17.0, ink), move |ui, _| {
        ui.follow_told = (!on).then(Instant::now);
        if let Some(server) = ui.viewed.clone() {
            ui.tell(Command::Follow { server, on: !on });
        }
    })
}

fn banner(skin: &Skin, key: &'static str, words: &str) -> El {
    let told = el().key(key).w_full().px(12.0).py(9.0).child(note(skin, "words", words).color(skin.text).live_region(LiveRegion::Polite));
    match skin.theme {
        Theme::Instrument => told.radius(12.0).fill(hex(if skin.dark { 0x24405f } else { 0xcfe4fb })),
        Theme::Aqua => told.radius(6.0).fill(hex(0xf2f2f2)).border(0.5, hex(0x8e8e8e)),
        Theme::Classic => told.fill(Color::WHITE).border(1.0, Color::BLACK),
    }
}

/// What to expect of that button, over the page for a moment. The next reading takes it away.
fn follow_told(ui: &Ui, skin: &Skin, down: f32) -> Option<El> {
    let shows = is_followed(ui) && ui.follow_refused.is_none() && ui.follow_told.is_some_and(|at| at.elapsed() < TOLD);
    let said = || banner(skin, "told", "On your Lock Screen for up to 8 hours.").shadow(4.0, 16.0, Color::BLACK.alpha(0.25));
    shows.then(|| el().key("told-cell").pin(Some(PAD), Some(down), Some(PAD), None).transition(Transition::opacity()).child(said()))
}

/// The saved history of `page`.
fn day(ui: &Ui, skin: &Skin, s: &Snapshot, frame: &Frame, page: Page) -> El {
    if !ui.has_history() {
        return note(skin, "server-note", readout::server_history(ui));
    }
    let page = if series(page).is_empty() { readout::lead(ui, s).page() } else { page };
    let name = if page == Page::Sensors { Metric::Temperature.name() } else { page.name() };
    let title = format!("{name}, last {}", hours(ui.history_hours()));
    day_for(ui, skin, page, frame, DaySpec { plotted: series(page), label: title.clone(), title, point_color: None, stacked: true })
}

/// What an alert can be about, the likeliest first.
const ALERTS: [Metric; 10] = [
    Metric::Temperature, Metric::Pressure, Metric::Cpu, Metric::Gpu, Metric::Memory, Metric::Battery, Metric::Power, Metric::Fan,
    Metric::Network, Metric::Disk,
];

/// Those that the server on show has a reading of, and no alert yet.
fn alerts_left(ui: &Ui) -> Vec<Metric> {
    let Some(frame) = ui.source() else { return Vec::new() };
    let (s, chosen) = (frame.now(), ui.config.alerts_of(ui.viewed.as_deref().unwrap_or_default()));
    ALERTS.into_iter().filter(|m| !chosen.iter().any(|a| a.metric == *m) && m.present(s) && m.value(s).0 != MISSING).collect()
}

/// Changes a server's alert, or removes it.
fn set_alert(ui: &mut Ui, server: &str, metric: Metric, limit: Option<u32>) {
    ui.edit(|c| {
        let alerts = c.alerts.entry(server.to_owned()).or_default();
        match (alerts.iter_mut().find(|a| a.metric == metric), limit) {
            (Some(alert), Some(limit)) => alert.limit = limit,
            (None, Some(limit)) => alerts.push(Alert { metric, limit }),
            (_, None) => alerts.retain(|a| a.metric != metric),
        }
        if alerts.is_empty() {
            c.alerts.remove(server);
        }
    });
}

/// "Over 90%".
fn limit_words(metric: Metric, limit: u32) -> String {
    format!("{} {}", if metric == Metric::Battery { "Under" } else { "Over" }, metric.limit_words(Some(limit)).unwrap_or_default())
}

/// What the server on show sends a notification of, each with its limit, also without a reading.
fn alerts(ui: &Ui, skin: &Skin, s: Option<&Snapshot>) -> Option<El> {
    let server = ui.viewed.clone().unwrap_or_default();
    let chosen = ui.config.alerts_of(&server);
    if s.is_none() && chosen.is_empty() {
        return None;
    }
    let lines = chosen.iter().map(|&Alert { metric, limit }| {
        let set = |limit: Option<u32>| {
            let server = server.clone();
            move |ui: &mut Ui, _: &mut Tx| set_alert(ui, &server, metric, limit)
        };
        let step = |key: &'static str, sign: &str, about: &str, up: bool| {
            let to = metric.step_limit(Some(limit), up).map(|to| to.or(metric.usual_limit()));
            press(skin, key, sign, false, set(to.unwrap_or(Some(limit)))).label(format!("{about} the limit for {}", metric.name())).px(0.0).w(TOUCH).opacity(if to.is_some() { 1.0 } else { 0.5 })
        };
        let words = col().key("words").grow(1.0).flex_basis(0.0).min_w(0.0).gap(1.0)
            .child(text(metric.name()).key("name").truncate().font(skin.strong()).color(skin.text))
            .child(text(limit_words(metric, limit)).key("limit").truncate().font(skin.body()).color(skin.dim).live_region(LiveRegion::Polite));
        let cross = el().key("cross").size(10.0, 10.0).a11y_hidden().shape(Shape::new().stroke(vec![[1.0, 1.0], [9.0, 9.0]], 1.6, skin.dim).stroke(vec![[9.0, 1.0], [1.0, 9.0]], 1.6, skin.dim));
        let remove = row().key("remove").role("button").label(format!("Remove the alert for {}", metric.name())).focusable(true).size(TOUCH, TOUCH).mr(-10.0).center().on_press(set(None)).child(cross);
        row().key(format!("alert-{}", metric.name())).w_full().center_y().gap(8.0).child(words).child(step("lower", "−", "Lower", false)).child(step("raise", "+", "Raise", true)).child(remove)
    });
    let mut all: Vec<El> = lines.collect();
    if let Some(trouble) = ui.alert_troubles.get(&server).filter(|_| !chosen.is_empty()) {
        all.push(note(skin, "trouble", trouble.words).color(if trouble.bad { skin.bad } else { skin.dim }).live_region(LiveRegion::Polite));
    }
    let about = if chosen.is_empty() { "Get a notification when a reading stays past a limit for about 30 seconds, also while SpO2 is closed." } else { "You get one when the average over 30 seconds is past the limit, then none until it is back." };
    all.push(note(skin, "about", about));
    if !alerts_left(ui).is_empty() {
        all.push(row().key("add-row").w_full().child(press(skin, "add-alert", "Add alert", false, |ui, _| ui.let_down = Some(Down::AddAlert))));
    }
    Some(el().key("alerts-cell").w_full().pt(12.0).child(section(skin, "alerts", "Alerts", "", all)))
}

/// A bell beside the name of a server that sends alerts.
fn bell(ui: &Ui, name: &str, ink: Color) -> Option<El> { (!ui.config.alerts_of(name).is_empty()).then(|| el().key("bell").child(icons::symbol("bell.fill", 9.5, ink))) }

/// Every server at once, each on a small display of its own.
fn all(ui: &Ui, skin: &Skin) -> Vec<El> {
    let mut all: Vec<El> = ui.config.servers.iter().map(|entry| {
        let color = entry.marker.color.map(|c| Color::srgb(c.hex()));
        let name = entry.name.clone();
        let made = match ui.fleet.online_frame(&name) {
            Some(frame) => card(ui, skin, &name, color, frame),
            None => match (ui.fleet.servers.get(&name), ui.last.get(&name)) {
                // As after the app was away for a moment.
                (Some(ServerSnapshot { state: ServerState::Connecting, .. }), Some(old)) => card(ui, skin, &name, color, old).opacity(OLD),
                (server, _) => silent(skin, entry.name.clone(), server),
            },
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

fn card(ui: &Ui, skin: &Skin, name: &str, color: Option<Color>, frame: &Frame) -> El {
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
                .child(text(name.to_owned()).key("name").truncate().min_w(0.0).font(skin.font(13.5, 600.0)).color(ink)).children(bell(ui, name, mute)).child(space())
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
            let top = row().key("top").w_full().h(31.0).center_y().gap(6.0).child(aqua::orb(9.0, Some(color.unwrap_or(hex(0x9a9a9a))))).child(said("name", name.to_owned(), 12.0, INK, 700.0)).children(bell(ui, name, hex(MUTED))).child(space()).child(said("facts", facts(s), 10.5, MUTED, 400.0));
            let graph = el().key("graph").size(197.0, 53.0).shape_with(move |size, _| aqua_lcd::cells(size, &line, bounds, 3.0, None, Place { top: 32.0, tall }));
            let mid = row().key("mid").w_full().justify_between().items_start().child(graph).child(col().key("fig").w(78.0).child(aqua_lcd::caption(skin, "CPU", 10.0)).child(aqua_lcd::figure_in(skin, cpu, [39.0, 42.0, -2.5, 19.0, 4.0], busy.unwrap_or(hex(INK)))));
            let foot = row().key("foot").w_full().h(32.0).mt(11.0).center_y().justify_between().border_sides([1.0, 0.0, 0.0, 0.0], hex(0x5a6140).alpha(0.24)).children(small.into_iter().map(|(k, v)| {
                row().key(k).gap(5.0).child(said("k", k.into(), 11.0, MUTED, 400.0)).child(said("v", v, 11.0, INK, 400.0))
            }));
            aqua_lcd::screen(tall, 7.0, col().key("inside").w_full().h_full().px(12.0).child(top).child(mid).child(foot))
        }
        Theme::Classic => {
            let plain = |k: &'static str, w: String, size: f32, ink: Color| text(w).key(k).font(skin.font(size, 400.0)).color(ink);
            let top = platinum_pages::bar("top", 25.0, false).px(9.0).gap(7.0).child(platinum_pages::lamp(color)).child(platinum_pages::title(skin, name.to_owned()).key("name")).children(bell(ui, name, skin.dim)).child(space()).child(plain("facts", facts(s), 10.0, skin.dim));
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

/// The series that the Live Activity's graph has for its large reading.
fn series_of(main: Metric) -> Series {
    match main {
        Metric::Gpu => Series::Gpu,
        Metric::Memory => Series::Memory,
        Metric::Temperature => Series::Temperature,
        _ => Series::Cpu,
    }
}

/// A small reading as the Live Activity has it: `sign` and `words` in ios/swift.
fn small_words(metric: Metric, s: Option<&Snapshot>) -> String {
    let value = s.map_or_else(|| MISSING.to_owned(), |s| match metric {
        Metric::Network => per_second(s.net_down),
        Metric::Disk => per_second(s.disk_read + s.disk_write),
        _ => metric.value(s).0,
    });
    match metric {
        Metric::Temperature | Metric::Power | Metric::Fan => if value == MISSING { metric.name().to_owned() } else { value },
        Metric::Network => format!("↓ {value}"),
        Metric::Memory => format!("Mem {value}"),
        _ => format!("{} {value}", metric.name()),
    }
}

/// The Live Activity as it will look, with the readings of a computer that is online. Each part changes when pressed.
fn preview(ui: &Ui, skin: &Skin) -> El {
    let activity = &ui.config.activity;
    let entry = ui.config.servers.iter().find(|s| ui.fleet.online_frame(&s.name).is_some());
    let frame = entry.and_then(|s| ui.fleet.online_frame(&s.name));
    let (name, s) = (entry.map_or("Computer", |s| &s.name).to_owned(), frame.map(Frame::now));
    let color = entry.and_then(|s| s.marker.color).map(|c| Color::srgb(c.hex()));
    let series = series_of(activity.main);
    let line = frame.map(|f| f.line(series, HISTORY)).unwrap_or_default();
    let bounds = scale(&[series], line.iter().copied());
    let (ink, mute, mint) = match skin.theme {
        Theme::Instrument => (hex(display::SCREEN_INK), hex(display::SCREEN_MUT), Channel::Cpu.color()),
        Theme::Aqua => (hex(INK), hex(MUTED), hex(INK)),
        Theme::Classic => (skin.text, skin.dim, skin.text),
    };
    // What can be pressed has a face of its own.
    let part = |key: String, label: String, down: Down| {
        let part = row().key(key).role("button").label(label).focusable(true).min_h(TOUCH).fill(ink.alpha(0.08)).on_press(move |ui: &mut Ui, _: &mut Tx| ui.let_down = Some(down));
        if skin.classic_look() { part } else { part.radius(8.0) }
    };
    let said = |key: &'static str, words: String, size: f32, weight: f32, ink: Color| text(words).key(key).truncate().min_w(0.0).font(skin.font(size, weight)).color(ink).a11y_hidden();
    let lamp = match skin.theme {
        Theme::Instrument => dot_of(Some(color.unwrap_or(mute)), mute),
        Theme::Aqua => aqua::orb(9.0, Some(color.unwrap_or(hex(0x9a9a9a)))),
        Theme::Classic => platinum_pages::lamp(color),
    };
    let top = row().key("top").w_full().h(26.0).center_y().gap(7.0).child(lamp).child(said("name", name, 12.5, 600.0, ink)).child(el().key("space").grow(1.0)).child(said("live", "Live".to_owned(), 10.5, 400.0, mute));
    let graph = el().key("graph").grow(1.0).flex_basis(0.0).min_w(0.0).h(44.0).a11y_hidden();
    let graph = match skin.theme {
        Theme::Instrument => {
            let trace = Trace { line, bounds, color: mint, colors: None, width: 1.4, fill: 0.08 };
            graph.shape_with(move |size, _| trace.draw(display::graticule(size), size))
        }
        Theme::Aqua => graph.shape_with(move |size, _| aqua_lcd::cells(size, &line, bounds, 3.0, None, Place { top: 34.0, tall: 124.0 })),
        Theme::Classic => graph.shape_with(move |[w, h], _| charts::stepped(Shape::new(), [1.0, 0.0, w - 1.0, h - 1.0], std::slice::from_ref(&line), None, bounds, HISTORY, None).rect([0.0, 0.0, 1.0, h], Color::BLACK).rect([0.0, h - 1.0, w, 1.0], Color::BLACK)),
    };
    let value = s.map_or_else(|| MISSING.to_owned(), |s| activity.main.value(s).0);
    let main = part("activity-main".to_owned(), format!("Main reading, {}", activity.main.name()), Down::Main).w(84.0).px(8.0).py(4.0)
        .child(col().key("fig").child(said("cap", if activity.main == Metric::Temperature { "Temp".to_owned() } else { activity.main.name().to_owned() }, 10.0, 550.0, mint)).child(said("value", value, 23.0, 550.0, mint)));
    let small = (0..Activity::MOST).map(|at| {
        let metric = activity.others.get(at).copied();
        // The next free place only, as they stand together.
        let free = at == activity.others.len();
        let label = metric.map_or_else(|| "Add a small reading".to_owned(), |m| format!("Small reading, {}", m.name()));
        let words = metric.map(|m| small_words(m, s)).or(free.then(|| "+".to_owned()));
        let place = el().key(format!("place-{at}")).grow(1.0).min_w(0.0);
        place.children(words.map(|words| part(format!("activity-{at}"), label, Down::Small(at)).w_full().px(5.0).center().child(said("words", words, 10.5, 500.0, ink))))
    });
    let inside = col().key("inside").w_full().px(10.0).pb(10.0).child(top).child(row().key("mid").w_full().center_y().gap(12.0).child(graph).child(main)).child(row().key("small").w_full().pt(8.0).gap(5.0).children(small));
    match skin.theme {
        Theme::Instrument => screen_box(skin, "preview", 13.0, inside),
        Theme::Aqua => aqua_lcd::screen(132.0, 7.0, inside).key("preview"),
        Theme::Classic => platinum_pages::screen(136.0, col().key("padded").w_full().child(inside)).key("preview"),
    }
}

const THEMES: [Theme; 3] = [Theme::Instrument, Theme::Aqua, Theme::Classic];

/// The icons to choose from, each over its name.
fn app_icons(ui: &Ui, skin: &Skin) -> El {
    const SIDE: f32 = 52.0;
    const RING: f32 = 3.0;
    let all = THEMES.map(|theme| {
        let on = theme == ui.icon;
        let picture = icons::system(theme.icon()[1], SIDE).unwrap_or_else(|| el().key("picture").size(SIDE, SIDE).radius(SIDE * 0.225).fill(skin.track));
        let ring = el().key("ring").padding(RING + 1.0).radius(SIDE * 0.225 + RING + 1.0).border(RING - 1.0, if !on { Color::TRANSPARENT } else if skin.classic_look() { Color::BLACK } else { skin.accent });
        let words = text(theme.name()).key("words").truncate().font(skin.font(skin.sized_in_line(12.5), if on && !skin.framed() { 600.0 } else { 400.0 })).color(if on || skin.framed() { skin.text } else { skin.dim }).a11y_hidden();
        col().key(theme.name()).grow(1.0).flex_basis(0.0).min_w(0.0).items_center().gap(4.0).child(ring.child(picture)).child(words)
            .role("radio").label(theme.name()).checked(on).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| {
                if ui.icon != theme {
                    ui.icon = theme;
                    ui.tell(Command::Icon(theme));
                }
            })
    });
    row().key("icons").role("radiogroup").label("App icon").w_full().children(all)
}

fn settings(ui: &Ui, skin: &Skin) -> Vec<El> {
    let gap = |key: &'static str, inside: El| el().key(key).w_full().pt(6.0).pb(8.0).child(inside);
    let themes = THEMES.map(|theme| Choice { dot: None, words: theme.name().to_owned(), on: theme == ui.config.theme }).into();
    let themes = choices(skin, "themes", "Theme", themes, |segment, i| {
        segment.role("radio").label(THEMES[i].name()).checked(THEMES[i] == ui.config.theme).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.set_theme(THEMES[i]))
    });
    let shown = vec![preview(ui, skin), note(skin, "activity-note", "This is how it looks on your Lock Screen. Tap a reading to change it.")];
    let servers = ui.config.servers.iter().map(|server| {
        let live = ui.fleet.servers.get(&server.name);
        let status = match live.map(|s| &s.state) {
            Some(ServerState::Online) => live.and_then(|s| s.note.clone()).unwrap_or_else(|| "Live".to_owned()),
            Some(ServerState::Down(trouble)) => readout::sentence(&super::servers::trouble_reason(trouble)),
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
        gap("icon-cell", section(skin, "icon", "App icon", "", vec![app_icons(ui, skin)])),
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

    use rune::{Env, Runtime, TouchPhase};

    use super::*;
    use crate::config::Config;
    use crate::monitor::Surface;
    use crate::server_list::ServerEntry;

    fn phone(theme: Theme, page: Page, viewed: Option<&str>, let_down: Option<Down>) -> Runtime<Ui> {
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
        ui.let_down = let_down;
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
            for (page, viewed, down) in [
                (Page::Overview, None, None), (Page::Overview, None, Some(Down::Computers)), (Page::Overview, Some("studio"), None), (Page::Overview, Some("studio"), Some(Down::AddAlert)),
                (Page::Overview, Some("box"), None), (Page::General, None, None), (Page::General, None, Some(Down::Small(1))), (Page::Servers, None, None),
            ] {
                let rt = phone(theme, page, viewed, down);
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

    #[test]
    fn a_swipe_right_slides_back_to_all_servers() {
        let mut rt = phone(Theme::Instrument, Page::Overview, Some("studio"), None);
        rt.touch(1, TouchPhase::Started, 100.0, 700.0, 1.0);
        for (x, time) in [(150.0, 1.1), (300.0, 1.2)] {
            rt.touch(1, TouchPhase::Moved, x, 700.0, time);
            rt.frame(1.0 / 60.0);
        }
        // iOS often tells of the last move and of letting go in one frame.
        rt.touch(1, TouchPhase::Moved, 301.0, 700.0, 1.21);
        rt.touch(1, TouchPhase::Ended, 301.0, 700.0, 1.21);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.viewed, None);
        let over = rt.elements().into_iter().find(|e| e.path.ends_with("over")).expect("it is still sliding away");
        assert!(over.rect[0] < SIZE.0 / 2.0 + 20.0, "{}", over.rect[0]);
    }
}
