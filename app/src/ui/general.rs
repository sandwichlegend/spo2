//! The General page: the theme, the pace and how SpO2 starts.

use rune::{Color, El, Shape, Tx, col, el, row, text};
use rune_kit::{Kit, Slider};

use super::{Ui, aqua};
use super::parts::{button, choice, choices, note, section, toggle};
use super::platinum::bevel;
use super::skin::{Skin, hex};
use crate::config::{Flavor, HISTORY_HOURS, INTERVALS, Theme};
use crate::frame::{HISTORY, duration, hours};
use crate::mac::NotificationPermission;

/// Four fit side by side in every theme's window.
const THUMB: (f32, f32) = (140.0, 116.0);

impl Theme {
    fn about(self) -> &'static str {
        match self {
            Theme::Native => "Follows light and dark",
            Theme::Bondi => "Like the 1998 iMac",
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
    let mut themes = row().key("themes").role("radiogroup").label("Theme").w_full().flex_wrap().gap(24.0).py(4.0);
    for theme in Theme::ALL {
        themes = themes.child(sample(skin, &Skin::new(theme, &ui.config, dark, accent), ui.config.theme == theme));
    }
    section(skin, "theme", "Theme", "", vec![themes])
}

/// The Bondi theme's own options.
fn plastic(ui: &Ui, skin: &Skin) -> El {
    let colors = Flavor::ALL.into_iter().fold(row().key("flavors").role("radiogroup").label("Color").gap(10.0), |colors, flavor| {
        let on = ui.config.flavor == flavor;
        colors.child(
            el().key(flavor.name())
                .role("radio")
                .label(flavor.name())
                .help(flavor.name())
                .checked(on)
                .focusable(true)
                .size(22.0, 22.0)
                .radius(11.0)
                .fill(flavor.color())
                .border(1.0, Color::WHITE.alpha(0.45))
                .outline(if on { 2.0 } else { 0.0 }, 2.0, skin.accent)
                .on_press(move |ui: &mut Ui, _: &mut Tx| ui.edit(|c| c.flavor = flavor)),
        )
    });
    let mut kit = Kit::neutral(true);
    (kit.c.bg_accent, kit.c.border_focus) = (skin.accent, skin.accent);
    let percent = format!("{}%", ui.config.translucency);
    let slider = Slider::new("translucency-slider", f32::from(ui.config.translucency))
        .range(0.0..=100.0)
        .step(1.0)
        .keyboard_step(5.0)
        .value_text(percent.clone())
        .on_change(|ui: &mut Ui, value, done| {
            ui.config.translucency = value as u8;
            if done {
                ui.edit(|_| {});
            }
        })
        .build(&kit)
        .label("Translucency");
    let amount = row().key("amount").center_y().gap(10.0).child(slider).child(row().key("percent").w(36.0).justify_end().child(text(percent).key("words").font(skin.body()).color(skin.dim)));
    section(skin, "plastic", "Plastic", ui.config.flavor.name(), vec![
        setting(skin, "color", "Color", colors),
        setting(skin, "translucency", "Translucency", amount),
    ])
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
    col()
        .key("general")
        .w_full()
        .gap(skin.gap())
        .child(themes(ui, skin, dark, accent))
        .children(skin.plastic.map(|_| plastic(ui, skin)))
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
        .on_press(move |ui: &mut Ui, tx: &mut Tx| ui.set_theme(theme, tx))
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
                        Theme::Native | Theme::Bondi => thumbnail(of),
                    }),
            ),
        )
        .child(text(theme.name()).key("name").pt(9.0).font(skin.strong()).color(skin.text).a11y_hidden())
        .child(text(theme.about()).key("about").w_full().wrap().font(skin.small()).color(skin.dim).a11y_hidden())
}

/// The graph both thumbnails show, as heights from 0 to 1.
const LINE: [f32; 12] = [0.2, 0.26, 0.22, 0.4, 0.78, 0.66, 0.34, 0.3, 0.26, 0.46, 0.36, 0.24];

/// The macOS window in miniature: a sidebar, and cards with a reading and a graph.
fn thumbnail(of: &Skin) -> Shape {
    let (w, h) = THUMB;
    let (window, side) = match of.plastic {
        Some(plastic) => (plastic.solid(), Color::BLACK.alpha(0.1)),
        None => (of.window, if of.dark { hex(0x2a2a2d) } else { hex(0xe4e7ec) }),
    };
    let mut shape = Shape::new().rect([0.0, 0.0, w, h], window).rect([0.0, 0.0, 44.0, h], side);
    for (i, light) in [0xff5f57, 0xfebc2e, 0x28c840].into_iter().enumerate() {
        shape = shape.rounded_rect([6.0 + 7.0 * i as f32, 6.0, 5.0, 5.0], 2.5, hex(light));
    }
    for i in 0..6 {
        let y = 19.0 + 10.0 * i as f32;
        if i == 0 {
            shape = shape.rounded_rect([4.0, y - 2.5, 36.0, 9.0], 2.5, of.text.alpha(0.1));
        }
        shape = shape.rounded_rect([7.0, y, 4.0, 4.0], 1.5, of.accent).rounded_rect([14.0, y + 0.5, 16.0, 3.0], 1.5, of.text.alpha(0.45));
    }
    shape = shape.rounded_rect([51.0, 7.0, 30.0, 4.0], 2.0, of.text.alpha(0.7));
    let wide = ((w - 62.0) / 2.0).floor();
    for (i, series) in [0, 1, 0, 2].into_iter().enumerate() {
        let [x, y, tall] = [51.0 + (wide + 4.0) * (i % 2) as f32, 18.0 + 48.0 * (i / 2) as f32, 44.0];
        let floor = y + tall - 1.0;
        let points: Vec<[f32; 2]> = LINE.iter().cycle().skip(i * 5).take(12).enumerate().map(|(n, v)| [x + 0.5 + (wide - 1.0) * n as f32 / 11.0, floor - 3.0 - v * 18.0]).collect();
        let mut area = points.clone();
        area.extend([[x + wide - 0.5, floor], [x + 0.5, floor]]);
        shape = shape
            .rounded_rect([x, y, wide, tall], 4.0, of.card)
            .rounded_rect([x + 5.0, y + 6.0, 16.0, 6.0], 2.0, of.text.alpha(0.8))
            .fill(area, of.series[series].alpha(0.18))
            .stroke(points, 1.0, of.series[series]);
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
    shape = shape.rect([9.0, 21.0, 38.0, h - 30.0], Color::BLACK).rect([10.0, 22.0, 36.0, h - 32.0], Color::WHITE).rect([11.0, 23.0, 34.0, 9.0], hex(0x333399));
    for i in 0..6 {
        let y = 25.0 + 10.0 * i as f32;
        shape = shape.rect([13.0, y, 5.0, 5.0], hex([0x6699cc, 0x666666, 0xcc3333, 0x339933, 0xcc5500, 0x3366cc][i])).rect([21.0, y + 1.0, 16.0, 2.0], if i == 0 { Color::WHITE } else { Color::BLACK });
    }
    let wide = ((w - 68.0) / 2.0).floor();
    for i in 0..4 {
        let [x, y, tall] = [52.0 + (wide + 5.0) * (i % 2) as f32, 22.0 + 44.0 * (i / 2) as f32, 39.0];
        shape = bevel(bevel(shape, [x + 1.0, y + 1.0, wide, tall], Color::WHITE, Color::WHITE), [x, y, wide, tall], hex(0x888888), hex(0x888888));
        shape = shape.rect([x + 5.0, y + 5.0, 16.0, 6.0], Color::BLACK).rect([x + 5.0, y + 15.0, wide - 10.0, 19.0], Color::BLACK).rect([x + 6.0, y + 16.0, wide - 12.0, 17.0], Color::WHITE);
        for column in 0..(wide - 12.0) as usize {
            let tall = (LINE[(column * 12 / (wide as usize - 12) + i * 5) % 12] * 15.0).round();
            let at = x + 6.0 + column as f32;
            shape = shape.rect([at, y + 33.0 - tall, 1.0, tall], hex(0xccccff)).rect([at, y + 33.0 - tall, 1.0, 1.0], hex(0x333399));
        }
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
        let mut ui = Ui::new(Config::default(), tx, |_| {});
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
