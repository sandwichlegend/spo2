//! The General page: the theme, the pace and how SpO2 starts.

use rune::{Color, El, Shape, Tx, col, el, row, text};

use super::{Ui, aqua};
use super::parts::{button, choice, choices, note, section, toggle};
use super::platinum::bevel;
use super::skin::{Skin, hex};
use crate::config::{HISTORY_HOURS, INTERVALS, MemoryView, Theme};
use crate::frame::{HISTORY, duration, hours};
use crate::mac::NotificationPermission;

/// Three fit side by side in every theme's window.
const THUMB: (f32, f32) = (140.0, 116.0);

impl Theme {
    fn about(self) -> &'static str {
        match self {
            Theme::Instrument => "Follows light and dark",
            Theme::Aqua => "Mac OS X 10.4 Tiger",
            Theme::Classic => "Mac OS 8",
        }
    }
}

/// A named setting with its control at the far end.
pub fn setting(skin: &Skin, key: &'static str, name: &str, control: El) -> El {
    row()
        .key(key)
        .w_full()
        .min_h(36.0)
        .center_y()
        .gap(12.0)
        .child(text(name).key("name").font(skin.body()).color(skin.text))
        .child(el().key("space").grow(1.0))
        .child(control)
}

/// `dark` and `accent` are the system's, for drawing each theme as it would look here.
pub fn themes(ui: &Ui, skin: &Skin, dark: bool, accent: Color) -> El {
    section(skin, "theme", "Theme", "", vec![theme_samples(ui, skin, dark, accent)])
}

fn theme_samples(ui: &Ui, skin: &Skin, dark: bool, accent: Color) -> El {
    let mut themes = row().key("themes").role("radiogroup").label("Theme").w_full().flex_wrap().gap(24.0).py(4.0);
    for theme in Theme::ALL {
        themes = themes.child(sample(skin, &Skin::new(theme, dark, accent), ui.config.theme == theme));
    }
    themes
}

/// Whether to save history, and what that means.
pub fn saving(ui: &Ui, skin: &Skin, on: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> Vec<El> {
    vec![
        setting(skin, "save", "Save history on this Mac", toggle(skin, "save-switch", "Save history on this Mac", on, act)),
        note(skin, "save-about", format!(
            "Keeps the last {} by the minute, and your latest runs and incidents, after SpO2 quits. That includes the names of busy processes and the servers each app connects to. Nothing leaves your Mac.",
            hours(ui.config.history_hours),
        )),
    ]
}

/// Opening at login, and what macOS had to say about it.
pub fn login(ui: &Ui, skin: &Skin) -> Vec<El> {
    let on = ui.login.is_enabled();
    let switch = toggle(skin, "login-switch", "Open at login", on, move |ui: &mut Ui, _: &mut Tx| set_login(ui, !on));
    let mut lines = vec![setting(skin, "login", "Open at login", switch)];
    lines.extend(login_trouble(ui).map(|words| note(skin, "login-trouble", words)));
    lines
}

pub fn set_login(ui: &mut Ui, on: bool) {
    match rune::set_login_item(on) {
        Ok(status) => {
            ui.login = status;
            ui.login_failed = false;
        }
        Err(e) => {
            eprintln!("spo2: can't change the login item: {e}");
            ui.login_failed = true;
        }
    }
}

pub fn login_trouble(ui: &Ui) -> Option<&'static str> {
    if ui.login_failed {
        return Some("macOS refused. Move SpO2.app to Applications and try again.");
    }
    (ui.login == rune::LoginItemStatus::RequiresApproval).then_some("Allow SpO2 in System Settings, under Login Items.")
}

pub const NOTIFY_ABOUT: &str = "Sends a notification when high CPU, heat or short memory lasts ten seconds or more.";

pub fn notify_on(ui: &Ui) -> bool {
    ui.config.notify_trouble && ui.notify_permission != NotificationPermission::Denied
}

/// Whether to post a notification when trouble begins, and what macOS had to say about it.
pub fn notify(ui: &Ui, skin: &Skin) -> Vec<El> {
    let on = notify_on(ui);
    let switch = toggle(skin, "notify-switch", "Notify me of trouble", on, move |ui: &mut Ui, _: &mut Tx| set_notify(ui, !on));
    let mut lines = vec![
        setting(skin, "notify", "Notify me of trouble", switch),
        note(skin, "notify-about", NOTIFY_ABOUT),
    ];
    lines.extend(notify_trouble(ui).map(|words| note(skin, "notify-trouble", words)));
    lines
}

pub fn set_notify(ui: &mut Ui, on: bool) {
    if on {
        (ui.request_notifications)();
    } else {
        ui.edit(|c| c.notify_trouble = false);
    }
}

pub fn notify_trouble(ui: &Ui) -> Option<&'static str> {
    match ui.notify_permission {
        NotificationPermission::Denied => Some("Notifications are turned off for SpO2 in System Settings."),
        NotificationPermission::Unavailable => Some("Notifications work only when SpO2 is run as an app."),
        NotificationPermission::Unknown | NotificationPermission::Allowed => None,
    }
}

pub fn page(ui: &Ui, skin: &Skin, dark: bool, accent: Color) -> El {
    let mut paces = choices(skin, "paces", "Update every");
    for secs in INTERVALS {
        let name = format!("{secs}s");
        paces = paces.child(choice(skin, name.clone(), &name, ui.config.interval_secs == secs, move |ui: &mut Ui, _: &mut Tx| {
            ui.edit(|c| c.interval_secs = secs);
        }));
    }
    let span = duration(((HISTORY - 1) as u32 * ui.config.interval_secs) as f32);
    let mut running = vec![
        setting(skin, "pace", "Update every", paces),
        note(skin, "span", format!("Live graphs cover the last {span}. A slower pace uses less power.")),
    ];
    running.extend(login(ui, skin));
    running.extend(notify(ui, skin));
    let version = concat!("SpO2 ", env!("CARGO_PKG_VERSION"));
    running.push(setting(skin, "quit-row", version, button(skin, "quit", "Quit SpO2", |_: &mut Ui, tx: &mut Tx| tx.quit())));
    let on = ui.config.save_history == Some(true);
    let mut history = saving(ui, skin, on, move |ui: &mut Ui, _: &mut Tx| ui.edit(|c| c.save_history = Some(!on)));
    if on {
        history.push(note(skin, "save-off", "Turning this off deletes what was saved."));
    }
    // A length set in the file is on offer too, or nothing would look chosen.
    let mut lengths = HISTORY_HOURS.to_vec();
    if !lengths.contains(&ui.config.history_hours) {
        lengths.push(ui.config.history_hours);
        lengths.sort_unstable();
    }
    let keeps = lengths.into_iter().fold(choices(skin, "lengths", "Keep history for"), |keeps, length| {
        let name = hours(length);
        keeps.child(choice(skin, name.clone(), &name, ui.config.history_hours == length, move |ui: &mut Ui, _: &mut Tx| {
            ui.edit(|c| c.history_hours = length);
            ui.rewind_day(None);
        }))
    });
    history.push(setting(skin, "length", "Keep history for", keeps));
    history.push(note(skin, "length-about", "A shorter time forgets what is older right away."));
    let mut theme_body = vec![theme_samples(ui, skin, dark, accent)];
    if ui.config.theme == Theme::Instrument {
        let views = MemoryView::ALL.into_iter().fold(choices(skin, "memory-views", "Memory page"), |group, view| {
            let name = view.name();
            group.child(choice(skin, name, name, ui.config.memory_view == view, move |ui: &mut Ui, _: &mut Tx| {
                ui.edit(|c| c.memory_view = view);
            }))
        });
        theme_body.push(setting(skin, "memory-view", "Memory page", views));
    }
    col()
        .key("general")
        .w_full()
        .gap(skin.gap())
        .child(section(skin, "theme", "Theme", "", theme_body))
        .child(section(skin, "history", "History", String::new(), history))
        .child(section(skin, "running", "Running", String::new(), running))
}

/// A theme to choose, shown as a small window drawn in its own colours and shapes.
fn sample(skin: &Skin, of: &Skin, on: bool) -> El {
    let (theme, classic) = (of.theme, of.classic_look());
    let ring = if skin.classic_look() { Color::BLACK } else { skin.accent };
    let round = if classic { 0.0 } else { of.corner().min(9.0) };
    col()
        .key(theme.name())
        .role("radio")
        .label(format!("{}: {}", theme.name(), theme.about()))
        .checked(on)
        .focusable(true)
        .w(THUMB.0)
        .gap(2.0)
        .on_press(move |ui: &mut Ui, _: &mut Tx| ui.set_theme(theme))
        .child(
            // The ring is outside the picture, which clips itself.
            el().key("chosen").radius(round).outline(if on { 3.0 } else { 0.0 }, 3.0, ring).child(
                el().key("window")
                    .size(THUMB.0, THUMB.1)
                    .radius(round)
                    .clip_rounded(round)
                    .border(if classic { 0.0 } else { 1.0 }, skin.hairline)
                    .shape(match theme {
                        Theme::Aqua => aqua::thumbnail([THUMB.0, THUMB.1], &LINE),
                        Theme::Classic => platinum_thumbnail(),
                        Theme::Instrument => thumbnail(of),
                    }),
            ),
        )
        .child(text(theme.name()).key("name").pt(9.0).font(skin.strong()).color(skin.text).a11y_hidden())
        .child(text(theme.about()).key("about").w_full().wrap().font(skin.small()).color(skin.dim).a11y_hidden())
}

/// The graph both thumbnails show, as heights from 0 to 1.
const LINE: [f32; 12] = [0.2, 0.26, 0.22, 0.4, 0.78, 0.66, 0.34, 0.3, 0.26, 0.46, 0.36, 0.24];

/// The Instrument window in miniature: header bar, dark display with waveform, and two cards.
fn thumbnail(of: &Skin) -> Shape {
    let (w, h) = THUMB;
    let mut shape = Shape::new().rect([0.0, 0.0, w, h], of.window);
    for (i, light) in [0xff5f57, 0xfebc2e, 0x28c840].into_iter().enumerate() {
        shape = shape.rounded_rect([6.0 + 7.0 * i as f32, 6.0, 5.0, 5.0], 2.5, hex(light));
    }
    shape = shape.rounded_rect([30.0, 5.0, 38.0, 7.0], 3.0, of.text.alpha(0.12));
    // Dark instrument display.
    let [dx, dy, dw, dh] = [7.0, 17.0, w - 14.0, 54.0];
    shape = shape.rounded_rect([dx, dy, dw, dh], 5.0, hex(0x0c1a20));
    let points: Vec<[f32; 2]> = LINE.iter().enumerate().map(|(n, v)| [dx + 5.0 + (dw - 36.0) * n as f32 / 11.0, dy + 35.0 - v * 22.0]).collect();
    let mut area = points.clone();
    area.extend([[dx + dw - 31.0, dy + 36.0], [dx + 5.0, dy + 36.0]]);
    shape = shape
        .fill(area, hex(0x55efd0).alpha(0.18))
        .stroke(points, 1.1, hex(0x55efd0))
        .rounded_rect([dx + dw - 24.0, dy + 13.0, 18.0, 12.0], 2.0, hex(0x55efd0))
        .rect([dx + 5.0, dy + 40.0, dw - 10.0, 0.5], hex(0xb0d4dc).alpha(0.2))
        .rounded_rect([dx + 8.0, dy + 44.0, 34.0, 4.0], 1.5, hex(0x72c0ff).alpha(0.8))
        .rounded_rect([dx + 68.0, dy + 44.0, 34.0, 4.0], 1.5, hex(0xe3acff).alpha(0.8));
    // Two lower cards.
    let cw = ((w - 18.0) / 2.0).floor();
    for i in 0..2 {
        let cx = 7.0 + (cw + 4.0) * i as f32;
        shape = shape
            .rounded_rect([cx, 76.0, cw, 33.0], 4.0, of.card)
            .rounded_rect([cx + 5.0, 81.0, 22.0, 3.5], 1.5, of.text.alpha(0.5))
            .rounded_rect([cx + 5.0, 90.0, cw - 10.0, 3.0], 1.5, of.text.alpha(0.2))
            .rounded_rect([cx + 5.0, 97.0, cw - 16.0, 3.0], 1.5, of.text.alpha(0.2));
    }
    shape
}

/// The Platinum window in miniature.
fn platinum_thumbnail() -> Shape {
    let (w, h) = THUMB;
    let mut shape = bevel(Shape::new().rect([0.0, 0.0, w, h], Color::BLACK).rect([1.0, 1.0, w - 2.0, h - 2.0], hex(0xcccccc)), [1.0, 1.0, w - 2.0, h - 2.0], Color::WHITE, hex(0x999999));
    for i in 0..4 {
        shape = shape.rect([15.0, 4.0 + 2.0 * i as f32, w - 43.0, 1.0], Color::WHITE).rect([16.0, 5.0 + 2.0 * i as f32, w - 43.0, 1.0], hex(0x777777));
    }
    for x in [4.0, w - 23.0, w - 13.0] {
        shape = shape.rect([x, 4.0, 8.0, 8.0], hex(0x222222)).rect([x + 1.0, 5.0, 6.0, 6.0], hex(0xdddddd));
    }
    shape = shape.rect([4.0, 15.0, w - 8.0, h - 19.0], Color::BLACK).rect([5.0, 16.0, w - 10.0, h - 21.0], hex(0xdddddd));
    let framed = |shape: Shape, [x, y, wide, tall]: [f32; 4], inside: u32| shape.rect([x, y, wide, tall], Color::BLACK).rect([x + 1.0, y + 1.0, wide - 2.0, tall - 2.0], hex(inside));
    // The computers, and two buttons.
    for (x, wide, face) in [(9.0, 18.0, 0x737373), (26.0, 13.0, 0xeeeeee), (38.0, 13.0, 0xeeeeee), (w - 36.0, 18.0, 0xeeeeee), (w - 16.0, 7.0, 0xeeeeee)] {
        shape = framed(shape, [x, 19.0, wide, 7.0], face);
    }
    // The box: a graph and its reading, two bars, and a grey foot.
    shape = framed(shape, [9.0, 29.0, w - 18.0, 46.0], 0xffffff).rect([10.0, 69.0, w - 20.0, 5.0], hex(0xdddddd)).rect([10.0, 68.0, w - 20.0, 1.0], Color::BLACK);
    let graph = |shape: Shape, [x, foot, wide, high]: [f32; 4]| {
        (0..wide as usize).fold(shape, |shape, column| {
            let tall = (LINE[column * LINE.len() / wide as usize] * high).round();
            let at = x + column as f32;
            shape.rect([at, foot - tall, 1.0, tall], hex(0xccccff)).rect([at, foot - tall, 1.0, 1.0], hex(0x333399))
        })
    };
    shape = graph(shape, [14.0, 54.0, 72.0, 23.0]);
    // "22"
    for x in [92.0, 103.0] {
        for bar in [[0.0, 0.0, 8.0, 2.0], [6.0, 0.0, 2.0, 7.0], [0.0, 6.0, 8.0, 2.0], [0.0, 6.0, 2.0, 7.0], [0.0, 12.0, 8.0, 2.0]] {
            shape = shape.rect([x + bar[0], 34.0 + bar[1], bar[2], bar[3]], Color::BLACK);
        }
    }
    let bar = |shape: Shape, [x, y, wide]: [f32; 3], share: f32| framed(shape, [x, y, wide, 4.0], 0xbbbbbb).rect([x + 1.0, y + 1.0, ((wide - 2.0) * share).round(), 2.0], hex(0x6666cc));
    shape = bar(bar(bar(shape, [92.0, 51.0, 34.0], 0.22), [44.0, 57.0, 82.0], 0.55), [44.0, 63.0, 82.0], 0.16);
    for y in [58.0, 64.0] {
        shape = shape.rect([14.0, y, 18.0, 2.0], hex(0x444444));
    }
    // The lists.
    let (top, tall) = (80.0, h - 89.0);
    shape = framed(graph(framed(shape, [9.0, top, 56.0, tall], 0xffffff), [10.0, top + tall - 1.0, 54.0, tall - 5.0]), [70.0, top, w - 79.0, tall], 0xffffff);
    shape = shape.rect([71.0, top + 1.0, w - 81.0, 4.0], hex(0xdddddd)).rect([71.0, top + 5.0, w - 81.0, 1.0], Color::BLACK);
    for i in 0..4 {
        let y = top + 8.0 + 5.0 * i as f32;
        shape = shape.rect([74.0, y, 26.0 - 5.0 * (i % 3) as f32, 2.0], hex(0x444444)).rect([w - 22.0, y, 9.0, 2.0], hex(0x444444));
    }
    shape
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;
    use crate::config::Config;
    use crate::monitor::Command;

    #[test]
    fn refused_permission_keeps_the_switch_off_and_explains_why() {
        let (tx, rx) = channel();
        let mut ui = Ui::new(Config::default(), tx, |_, _| {});
        assert!(!notify_on(&ui));
        assert!(notify_trouble(&ui).is_none());

        ui.finish_notify(NotificationPermission::Denied);
        assert!(!ui.config.notify_trouble && !notify_on(&ui));
        assert!(notify_trouble(&ui).is_some_and(|w| w.contains("System Settings")));
        assert!(rx.try_recv().is_err());

        ui.finish_notify(NotificationPermission::Allowed);
        assert!(ui.config.notify_trouble && notify_on(&ui));
        assert!(notify_trouble(&ui).is_none());
        assert!(matches!(rx.try_recv(), Ok(Command::Configure { after: c, .. }) if c.notify_trouble));

        // Revoking permission in System Settings turns the switch back off.
        ui.sync_notify(NotificationPermission::Denied);
        assert!(!ui.config.notify_trouble && !notify_on(&ui));
        assert!(notify_trouble(&ui).is_some_and(|w| w.contains("System Settings")));
        assert!(matches!(rx.try_recv(), Ok(Command::Configure { after: c, .. }) if !c.notify_trouble));
    }
}
