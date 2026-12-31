//! What the overview says, led by one display. Each theme draws it its own way.

use std::time::{Duration, SystemTime};

use rune::{Color, El, Tx};

use super::pages::{glance, pressure, verdict};
use super::servers::trouble_reason;
use super::skin::hex;
use super::{Channel, Page, Ui, charts, menu};
use crate::config::Theme;
use crate::engine::{Snapshot, known};
use crate::fleet::ServerState;
use crate::frame::{Frame, HISTORY, Series, degrees, duration, hours, memory, percent, rpm, uptime, watts};
use crate::times::{axis_time, clock_time, short_time};
use crate::monitor::Command;
use crate::recorder::Incident;
use crate::ssh::Trouble;

pub const NET: &[Series] = &[Series::NetDown, Series::NetUp];
pub const DISK: &[Series] = &[Series::DiskRead, Series::DiskWrite];
/// The pages about the app itself, behind the gear.
pub const APP_PAGES: [Page; 4] = [Page::Recorder, Page::MenuBar, Page::Servers, Page::General];

pub fn viewed_label(ui: &Ui) -> String {
    match &ui.viewed {
        Some(name) => ui.config.server(name).map_or_else(|| name.clone(), |s| s.marker.label.clone()),
        None => "This Mac".into(),
    }
}

/// Live window span in plain words ("4 minutes", "2 minutes", "60 seconds").
pub fn span_words(ui: &Ui) -> String {
    let secs = (HISTORY - 1) as u32 * ui.interval_secs();
    if secs < 90 {
        format!("{secs} seconds")
    } else {
        let mins = (secs as f32 / 60.0).round() as u32;
        if mins == 1 { "1 minute".into() } else { format!("{mins} minutes") }
    }
}

/// "Last 4 minutes. History is off on prod."
pub fn server_history(ui: &Ui) -> String {
    let (span, label) = (span_words(ui), viewed_label(ui));
    match ui.hello().and_then(|h| h.history) {
        Some(true) => format!("Last {span}. Each page has the last {}.", hours(ui.history_hours())),
        Some(false) => format!("Last {span}. History is off on {label}."),
        None => format!("Last {span}. Update SpO2 on {label} to see its history."),
    }
}

pub fn sample_time(ui: &Ui, back: usize) -> SystemTime {
    // The phone also shows the last readings of a server that is gone.
    let gone = ui.viewed.as_ref().and_then(|name| ui.fleet.servers.get(name)).filter(|s| s.frame.is_none()).and_then(|s| s.last_reading);
    gone.unwrap_or_else(SystemTime::now) - Duration::from_secs(back as u64 * u64::from(ui.interval_secs()))
}

/// The channel on the display: the chosen one, if this computer has it.
pub fn lead(ui: &Ui, s: &Snapshot) -> Channel { Channel::available(ui, s).into_iter().find(|c| c.page() == ui.lead.page()).unwrap_or(Channel::Cpu) }

/// The times along the foot of a graph, from its left.
pub fn times(ui: &Ui, compact: bool) -> Vec<String> {
    let live = ui.back_pos().is_none() || (ui.back_pos() == Some(0) && ui.held.is_none());
    let gone = matches!(moment(ui), Moment::Offline | Moment::Connecting);
    let ticks: &[f32] = if compact { &[0.0, 0.5, 1.0] } else { &[0.0, 0.25, 0.5, 0.75, 1.0] };
    let words = |&share: &f32| if share == 1.0 && live && !gone { "NOW".to_owned() } else { axis_time(sample_time(ui, ((1.0 - share) * HISTORY as f32).round() as usize), !live) };
    ticks.iter().map(words).collect()
}

/// The top, the middle and the bottom of a graph's scale. Its sign goes without saying for a percentage.
pub fn marks(one: Series, (low, high): (f32, f32)) -> [String; 3] {
    let percents = matches!(one, Series::Cpu | Series::Gpu | Series::Memory | Series::Pressure);
    [high, (low + high) * 0.5, low].map(|v| if percents { format!("{v:.0}") } else { one.words(v) })
}

/// A reading in words as its number and its unit.
pub fn split(value: String) -> (String, String) {
    match value.split_once(' ').or_else(|| value.char_indices().last().filter(|(_, c)| matches!(c, '%' | '°')).map(|(at, _)| value.split_at(at))) {
        Some((number, unit)) => (number.to_owned(), unit.to_owned()),
        None => (value, String::new()),
    }
}

/// Two things about the reading a page is on, the load among them.
pub fn about(page: Page, s: &Snapshot) -> [String; 2] {
    let (_, [a, b]) = glance(page, s);
    match known(s.load[0]).filter(|_| page == Page::Cpu) {
        Some(l) => [a, format!("{b} · Load {l:.1} {:.1} {:.1}", known(s.load[1]).unwrap_or(0.0), known(s.load[2]).unwrap_or(0.0))],
        None => [a, b],
    }
}

/// Apple's 44 points for a finger, with a little over, at the phone's [`Ui::zoom`].
pub const TOUCH: f32 = 38.0;

/// The colour of a busy CPU's figure on the iPhone, for that theme's screens. As `busy` in ios/swift/Look.swift.
pub fn busy(theme: Theme, s: &Snapshot) -> Option<Color> {
    (s.cpu_usage >= 90.0).then(|| hex(if theme == Theme::Instrument { 0xffb256 } else { 0xae5108 }))
}

/// The same for whichever channel is enlarged.
pub fn lead_busy(ui: &Ui, s: &Snapshot) -> Option<Color> {
    (ui.touch() && lead(ui, s) == Channel::Cpu).then(|| busy(ui.config.theme, s)).flatten()
}

/// Makes a part of a tile act on its own. On a phone it is too small for that, and the whole tile acts.
pub fn part(ui: &Ui, inside: El, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    if ui.touch() { inside } else { inside.role("button").focusable(true).on_press(act) }
}

/// The enlarged channel's figure. On a phone it brings back its own saved history under the display.
pub fn lead_part(ui: &Ui, inside: El, s: &Snapshot, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    if !ui.touch() {
        return part(ui, inside, act);
    }
    let lead = lead(ui, s);
    inside.role("button").label(format!("{}, {}", lead.name(), lead.value(s))).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.set_lead(lead))
}

/// The page whose saved history the phone shows: that of what was pressed last, or else of the enlarged channel.
#[cfg(any(test, feature = "snapshots", target_os = "ios"))]
pub fn day_page(ui: &Ui, s: &Snapshot) -> Page { if super::pages::series(ui.page).is_empty() { lead(ui, s).page() } else { ui.page } }

/// On a phone the sensors are one target together.
pub fn whole_strip(ui: &Ui, strip: El) -> El {
    if !ui.touch() {
        return strip;
    }
    let lit = if ui.page != Page::Sensors { Color::TRANSPARENT } else if ui.config.theme == Theme::Instrument { Color::WHITE.alpha(0.09) } else { Color::BLACK.alpha(0.09) };
    strip.role("button").label("Sensors").focusable(true).fill(lit).on_press(|ui: &mut Ui, _: &mut Tx| ui.open_in_window(Page::Sensors))
}

/// Makes `plot` take every reading back to the moment under the pointer. A press opens a page, or holds that moment.
pub fn tracked(ui: &Ui, plot: El, series: &'static [Series], opens: Option<Page>) -> El {
    let name = series.iter().map(|s| s.name()).collect::<Vec<_>>().join(" and ");
    let opens = opens.filter(|_| !ui.touch());
    let plot = plot
        .role(if opens.is_some() { "button" } else { "img" })
        .label(format!("{name} over the last {HISTORY} readings"));
    let plot = charts::pointing(ui, plot, HISTORY, move |ui, back| ui.point(series, back));
    match opens {
        Some(page) => plot.focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.open_in_window(page)),
        None if ui.touch() => plot,
        None => plot.on_press(|ui: &mut Ui, _: &mut Tx| {
            if let Some(b) = ui.back {
                ui.hold(Some(b));
            }
        }),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Online,
    Connecting,
    Offline,
}

/// A server's place in the switcher.
pub struct Seat {
    pub name: String,
    pub label: String,
    pub help: String,
    pub color: Option<Color>,
    pub reach: Reach,
    pub on: bool,
}

/// How many servers fit in `room` points. `first` is what This Mac takes, `around` is a segment
/// without its words, and `letter` is the width of one.
pub fn that_fit(ui: &Ui, room: f32, [first, around, letter, longest]: [f32; 4]) -> usize {
    let total = ui.config.servers.len();
    let (mut used, mut fit) = (first, 0);
    for (idx, srv) in ui.config.servers.iter().enumerate() {
        let wide = (around + (srv.marker.label.len() as f32 * letter).min(longest)).min(longest + 34.0);
        if used + wide + if idx + 1 < total { 68.0 } else { 0.0 } > room {
            break;
        }
        used += wide + 1.0;
        fit += 1;
    }
    fit.max(1).min(total)
}

/// The servers with a segment of their own, at most `most`, and the names and titles of those behind More.
pub fn seats(ui: &Ui, most: usize) -> (Vec<Seat>, Vec<(String, String)>) {
    let servers = &ui.config.servers;
    let mut shown: Vec<usize> = (0..most.min(servers.len())).collect();
    // The one on show always has a segment.
    if let Some(viewed) = &ui.viewed
        && let Some(pos) = servers.iter().position(|s| &s.name == viewed)
        && !shown.contains(&pos)
        && let Some(last) = shown.last_mut()
    {
        *last = pos;
    }
    let reach = |name: &String| match ui.fleet.servers.get(name).map(|s| &s.state) {
        Some(ServerState::Down(_)) => Reach::Offline,
        Some(ServerState::Connecting | ServerState::Installing) => Reach::Connecting,
        _ => Reach::Online,
    };
    let rest = (0..servers.len()).filter(|i| !shown.contains(i)).map(|i| {
        let suffix = match reach(&servers[i].name) {
            Reach::Offline => " (Offline)",
            Reach::Connecting => " (Connecting…)",
            Reach::Online => "",
        };
        (servers[i].name.clone(), format!("{}{suffix}", servers[i].marker.label))
    });
    let rest = rest.collect();
    let seats = shown.into_iter().map(|i| {
        let (name, label) = (servers[i].name.clone(), servers[i].marker.label.clone());
        let reach = reach(&name);
        Seat {
            help: match reach {
                Reach::Offline => format!("{label} is offline"),
                Reach::Connecting => format!("Connecting to {label}…"),
                Reach::Online => label.clone(),
            },
            color: servers[i].marker.color.map(|c| Color::srgb(c.hex())),
            on: ui.viewed.as_deref() == Some(name.as_str()),
            reach,
            name,
            label,
        }
    });
    (seats.collect(), rest)
}

/// Makes a segment choose a computer. `None` is this Mac.
pub fn chooses(segment: El, server: Option<String>, on: bool, help: String) -> El {
    segment.role("radio").label(help).checked(on).focusable(true).on_press(move |ui: &mut Ui, _: &mut Tx| ui.view(server.clone()))
}

/// Makes the segment keyed `seg-more` let down the servers that had no room.
pub fn lets_down(segment: El, rest: Vec<(String, String)>) -> El {
    segment.role("button").label("More servers").focusable(true).on_press(move |ui: &mut Ui, tx: &mut Tx| {
        let (names, titles): (Vec<_>, Vec<_>) = rest.iter().cloned().unzip();
        menu::open(ui, tx, "seg-more", titles, None, move |ui, at, _| ui.view(Some(names[at].clone())));
    })
}

/// What the readings on screen are of.
pub enum Moment {
    Live,
    Past(SystemTime),
    Connecting,
    Offline,
}

pub fn moment(ui: &Ui) -> Moment {
    if let Some(name) = &ui.viewed {
        match ui.fleet.servers.get(name).map(|s| &s.state) {
            Some(ServerState::Online) => {}
            Some(ServerState::Down(_)) => return Moment::Offline,
            _ => return Moment::Connecting,
        }
    }
    ui.back_pos().filter(|&b| b > 0 || ui.held.is_some()).map_or(Moment::Live, |back| Moment::Past(sample_time(ui, back)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Clock,
    Alert,
    Check,
}

/// Where the line under the display leads.
#[derive(Clone, Copy)]
pub enum Leads {
    /// Back to live readings.
    Live,
    Recorder,
    /// The middle of an incident that began then and lasted so long, if the live graph still covers it.
    Incident(SystemTime, f32),
}

impl Leads {
    pub fn go(self, ui: &mut Ui, compact: bool) {
        let recorder = |ui: &mut Ui| if compact { ui.open_in_window(Page::Recorder) } else { ui.go(Page::Recorder) };
        match self {
            Leads::Live => ui.hold(None),
            Leads::Recorder => recorder(ui),
            Leads::Incident(began, secs) => {
                let middle = began.elapsed().map_or(f32::INFINITY, |ago| (ago.as_secs_f32() - secs * 0.5).max(0.0));
                let back = (middle / ui.interval_secs() as f32).round() as usize;
                if ui.source().is_some_and(|f| back < f.samples()) { ui.hold(Some(back)) } else { recorder(ui) }
            }
        }
    }
}

/// The line between the display and the lists: the moment on show, trouble, the latest incident, or the all-clear.
pub struct Line {
    pub sign: Sign,
    pub what: Option<String>,
    pub detail: String,
    pub leads: Option<Leads>,
}

pub fn line(ui: &Ui, frame: &Frame) -> Line {
    if ui.viewed.is_some() {
        return Line { sign: Sign::Clock, what: None, detail: server_history(ui), leads: ui.held.is_some().then_some(Leads::Live) };
    }
    let told = |inc: &Incident| (short_time(inc.began), [Some(inc.trouble.words()[2].to_owned()), inc.culprit.clone(), Some(duration(inc.secs))].into_iter().flatten().collect::<Vec<_>>().join(" · "));
    if ui.held.is_some() {
        let at = sample_time(ui, ui.back_pos().unwrap_or(0));
        let during = |inc: &&Incident| at.duration_since(inc.began).is_ok_and(|into| into.as_secs_f32() <= inc.secs);
        let (when, detail) = match frame.record.incidents.iter().find(during) {
            Some(inc) => told(inc),
            None => (clock_time(at, true), ui.ago_secs().map_or("Now".into(), |secs| format!("{} ago", duration(secs as f32)))),
        };
        return Line { sign: Sign::Clock, what: Some(when), detail, leads: Some(Leads::Live) };
    }
    let (calm, words, detail) = verdict(frame);
    if !calm {
        return Line { sign: Sign::Alert, what: Some(words), detail, leads: Some(Leads::Recorder) };
    }
    let Some(inc) = frame.record.incidents.first() else {
        return Line { sign: Sign::Check, what: None, detail: format!("All clear · Up {}", uptime(frame.now().uptime_secs)), leads: None };
    };
    let (when, detail) = told(inc);
    Line { sign: Sign::Clock, what: Some(when), detail, leads: Some(Leads::Incident(inc.began, inc.secs)) }
}

/// Why there is nothing to read from the server on show, and what can be done about it.
pub struct Silence {
    pub title: String,
    pub reason: Option<String>,
    pub action: Option<Remedy>,
    pub last: Option<String>,
}

pub enum Remedy {
    TryAgain(String),
    OpenServers,
}

impl Remedy {
    pub fn words(&self) -> &'static str { if matches!(self, Remedy::TryAgain(_)) { "Try Again" } else { "Open Servers" } }

    pub fn act(&self, ui: &mut Ui, compact: bool) {
        match self {
            Remedy::TryAgain(name) => _ = ui.commands.send(Command::TestServer(name.clone())),
            Remedy::OpenServers if compact => ui.open_in_window(Page::Servers),
            Remedy::OpenServers => ui.go(Page::Servers),
        }
    }
}

/// `words` on a line of their own, which begins with a capital.
pub fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

pub fn silence(ui: &Ui) -> Silence {
    let name = ui.viewed.clone().unwrap_or_default();
    let label = viewed_label(ui);
    let snap = ui.fleet.servers.get(&name).cloned().unwrap_or_default();
    let quiet = |title: String| Silence { title, reason: None, action: None, last: None };
    let state = ui.gone.get(&name).map_or(snap.state, |trouble| ServerState::Down(trouble.clone()));
    match &state {
        ServerState::Down(trouble) => Silence {
            title: format!("No signal from {label}"),
            reason: Some(sentence(&trouble_reason(trouble))),
            action: Some(if matches!(trouble, Trouble::Unreachable(_)) { Remedy::TryAgain(name) } else { Remedy::OpenServers }),
            last: snap.last_reading.map(|at| format!("Last reading at {}", short_time(at))),
        },
        ServerState::Installing => quiet(format!("Installing spo2 on {label}…")),
        _ => quiet(format!("Connecting to {label}…")),
    }
}

/// Compact "18 of 32 GB" or "18 / 32 GB" when both share a unit.
fn memory_of(used: u64, total: u64, compact: bool) -> String {
    let (u, t) = (memory(used), memory(total));
    let sep = if compact { " / " } else { " of " };
    match (u.rsplit_once(' '), t.rsplit_once(' ')) {
        (Some((un, uu)), Some((_, tu))) if uu == tu => format!("{un}{sep}{t}"),
        _ => format!("{u}{sep}{t}"),
    }
}

fn short_uptime(secs: u64) -> String {
    let days = secs / 86400;
    if days > 0 {
        return if days == 1 { "1 day".into() } else { format!("{days} days") };
    }
    let hours = secs / 3600;
    if hours > 0 {
        return if hours == 1 { "1 hr".into() } else { format!("{hours} hrs") };
    }
    format!("{} min", (secs / 60).max(1))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Heat,
    Power,
    Fan,
    Battery { charging: bool },
    Memory,
    Load,
    Up,
}

/// One reading along the foot of the display.
pub struct Sensor {
    pub kind: Kind,
    pub label: &'static str,
    pub value: String,
    pub page: Page,
}

impl Sensor {
    /// What VoiceOver says, as it can't see the bolt.
    pub fn spoken(&self) -> String {
        let state = if self.kind == (Kind::Battery { charging: true }) { ", charging" } else { "" };
        format!("{} {}{state}, open {}", self.label, self.value, self.page.name())
    }
}

pub fn sensors(ui: &Ui, s: &Snapshot, compact: bool) -> Vec<Sensor> {
    let heat = || known(s.cpu_temp).map(|t| Sensor { kind: Kind::Heat, label: "CPU", value: degrees(t), page: Page::Sensors });
    let power = known(s.system_watts).map(|w| Sensor { kind: Kind::Power, label: "Power", value: watts(w), page: Page::Sensors });
    let fan = s.fans().iter().copied().filter_map(known).reduce(f32::max).map(|f| Sensor { kind: Kind::Fan, label: "Fan", value: if f < 1.0 { "Off".into() } else { rpm(f) }, page: Page::Sensors });
    let used = |compact| (s.memory_total > 0).then(|| Sensor { kind: Kind::Memory, label: "Memory", value: memory_of(s.memory_used, s.memory_total, compact), page: Page::Memory });
    if ui.viewed.is_none() {
        let battery = known(s.battery_percent).filter(|_| s.battery_present != 0).map(|b| Sensor { kind: Kind::Battery { charging: s.charging() }, label: "Battery", value: percent(b), page: Page::Battery });
        let memory = used(compact).map(|m| if compact { m } else { Sensor { value: format!("{} · {}", m.value, pressure(s)), ..m } });
        let mut all: Vec<Sensor> = [heat(), power, fan, battery, memory].into_iter().flatten().collect();
        if compact && all.len() > 4 {
            all.retain(|i| i.kind != Kind::Fan);
        }
        return all;
    }
    // Where heat has a channel of its own it needs no saying twice.
    let heat = heat().filter(|_| !Channel::available(ui, s).contains(&Channel::Heat));
    if power.is_some() || fan.is_some() {
        return [heat, power, fan, used(compact)].into_iter().flatten().collect();
    }
    let load = known(s.load[0]).map(|l| Sensor { kind: Kind::Load, label: "Load", value: format!("{l:.1}"), page: Page::Cpu });
    let up = (s.uptime_secs > 0).then(|| Sensor { kind: Kind::Up, label: "Up", value: short_uptime(s.uptime_secs), page: Page::Cpu });
    let mut all: Vec<Sensor> = [load, used(compact), up].into_iter().flatten().collect();
    if all.len() < if compact { 3 } else { 4 } {
        all.extend(heat);
    }
    all
}
