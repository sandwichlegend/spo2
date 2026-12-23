//! The General page: the theme, the pace and how SpO2 starts.

use rune::{Color, El, Shape, Tx, col, el, row, text};

use super::Ui;
use super::parts::{Mark, bevel, button, choice, choices, mark, note, section, toggle};
use super::skin::Skin;
use crate::config::{HISTORY_HOURS, INTERVALS, Theme};
use crate::frame::{HISTORY, duration, hours};

const THUMB: (f32, f32) = (134.0, 86.0);

impl Theme {
    fn about(self) -> &'static str {
        match self {
            Theme::Native => "Follows light and dark",
            Theme::Glass => "The real material, light and dark",
            Theme::Classic => "Mac OS 8, always light",
            Theme::Mono => "One accent, always dark",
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
        .child(text(skin.say(name)).key("name").font(skin.body()).color(skin.text))
        .child(el().key("space").grow(1.0))
        .child(control)
}

/// `dark` and `accent` are the system's, for drawing each theme as it would look here.
pub fn themes(ui: &Ui, skin: &Skin, dark: bool, accent: Color) -> El {
    let mut themes = row().key("themes").role("radiogroup").label("Theme").w_full().flex_wrap().gap(12.0);
    for theme in Theme::ALL {
        themes = themes.child(sample(skin, &Skin::new(theme, dark, accent), ui.config.theme == theme));
    }
    section(skin, "theme", "Theme", skin.say(ui.config.theme.name()), vec![themes])
}

/// Whether to save history, and what that means.
pub fn saving(ui: &Ui, skin: &Skin, on: bool, act: impl Fn(&mut Ui, &mut Tx) + 'static) -> Vec<El> {
    vec![
        setting(skin, "save", "Save history on this Mac", toggle(skin, "save-switch", "Save history on this Mac", on, act)),
        note(skin, "save-about", skin.say(&format!(
            "Keeps the last {} by the minute, and your latest runs and incidents, after SpO2 quits. That includes the names of busy processes. Nothing leaves your Mac.",
            hours(ui.config.history_hours),
        ))),
    ]
}

/// Opening at login, and what macOS had to say about it.
pub fn login(ui: &Ui, skin: &Skin) -> Vec<El> {
    let on = ui.login.is_enabled();
    let switch = toggle(skin, "login-switch", "Open at login", on, move |ui: &mut Ui, _: &mut Tx| {
        match rune::set_login_item(!on) {
            Ok(status) => {
                ui.login = status;
                ui.login_failed = false;
            }
            Err(e) => {
                eprintln!("spo2: can't change the login item: {e}");
                ui.login_failed = true;
            }
        }
    });
    let mut lines = vec![setting(skin, "login", "Open at login", switch)];
    if ui.login == rune::LoginItemStatus::RequiresApproval {
        lines.push(note(skin, "approval", skin.say("Allow SpO2 in System Settings, under Login Items.")));
    }
    if ui.login_failed {
        lines.push(note(skin, "login-failed", skin.say("macOS refused. Move SpO2.app to Applications and try again.")));
    }
    lines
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
        note(skin, "span", skin.say(&format!("Live graphs cover the last {span}. A slower pace uses less power."))),
    ];
    running.extend(login(ui, skin));
    let version = skin.say(concat!("SpO2 ", env!("CARGO_PKG_VERSION")));
    running.push(setting(skin, "quit-row", &version, button(skin, "quit", "Quit SpO2", |_: &mut Ui, tx: &mut Tx| tx.quit())));
    let on = ui.config.save_history == Some(true);
    let mut history = saving(ui, skin, on, move |ui: &mut Ui, _: &mut Tx| ui.edit(|c| c.save_history = Some(!on)));
    if on {
        history.push(note(skin, "save-off", skin.say("Turning this off deletes what was saved.")));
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
    history.push(note(skin, "length-about", skin.say("A shorter time forgets what is older right away.")));
    col()
        .key("general")
        .w_full()
        .gap(skin.gap())
        .child(themes(ui, skin, dark, accent))
        .child(section(skin, "history", "History", String::new(), history))
        .child(section(skin, "running", "Running", String::new(), running))
}

/// A theme to choose, shown as a small window drawn in its own colours and shapes.
fn sample(skin: &Skin, of: &Skin, on: bool) -> El {
    let (theme, look) = (of.theme, *of);
    let ring = if skin.is(Theme::Classic) { Color::BLACK } else { skin.accent };
    let name = row()
        .key("name")
        .center_y()
        .gap(5.0)
        .children(on.then(|| mark(Mark::Dot, skin.accent)))
        .child(text(skin.say(theme.name())).key("words").font(if on { skin.strong() } else { skin.body() }).color(skin.text));
    col()
        .key(theme.name())
        .role("radio")
        .label(format!("{}: {}", theme.name(), theme.about()))
        .checked(on)
        .focusable(true)
        .w(THUMB.0)
        .gap(6.0)
        .on_press(move |ui: &mut Ui, tx: &mut Tx| ui.set_theme(theme, tx))
        .child(
            el().key("window")
                .size(THUMB.0, THUMB.1)
                .radius(look.corner().min(9.0))
                .clip_rounded(look.corner().min(9.0))
                .outline(if on { 2.0 } else { 0.0 }, 2.0, ring)
                .border(1.0, if theme == Theme::Classic { Color::BLACK } else { skin.hairline })
                .shape(thumbnail(&look)),
        )
        .child(name)
        .child(text(skin.say(theme.about())).key("about").w_full().wrap().font(skin.font(10.5, 400.0)).color(skin.dim).a11y_hidden())
}

/// A window in miniature: its bar, a reading, a graph and a meter, as `skin` would draw them.
fn thumbnail(skin: &Skin) -> Shape {
    let (w, h) = THUMB;
    let mut shape = Shape::new().rect([0.0, 0.0, w, h], skin.window);
    shape = match skin.theme {
        Theme::Native => shape.rounded_rect([30.0, 6.0, 60.0, 9.0], 3.0, skin.track).rounded_rect([31.0, 7.0, 18.0, 7.0], 2.0, skin.raised),
        // A glass bar lets what is behind the window tint it.
        Theme::Glass => shape
            .rect_gradient([0.0, 0.0, w, 21.0], rune::ShapeGradient::linear([0.0, 0.0], [w, 0.0], [
                (0.0, Color::srgb(0x6fb6ff).alpha(0.55)),
                (0.5, Color::srgb(0xc9a7ff).alpha(0.5)),
                (1.0, Color::srgb(0xffb199).alpha(0.55)),
            ]))
            .rounded_rect([30.0, 5.0, 60.0, 11.0], 5.5, skin.floating().card)
            .rounded_rect([31.0, 6.0, 18.0, 9.0], 4.5, skin.raised),
        Theme::Classic => {
            let ridges = (0..5).fold(shape, |shape, i| {
                let y = 4.0 + 2.0 * i as f32;
                shape.rect([4.0, y, w - 8.0, 1.0], Color::WHITE).rect([5.0, y + 1.0, w - 8.0, 1.0], skin.hairline)
            });
            let boxed = ridges.rect([6.0, 3.0, 11.0, 11.0], skin.window).rect([7.0, 4.0, 9.0, 9.0], Color::BLACK).rect([8.0, 5.0, 7.0, 7.0], skin.window);
            boxed.rect([0.0, 16.0, w, 1.0], Color::BLACK)
        }
        Theme::Mono => shape.rect([10.0, 9.0, 16.0, 1.0], skin.accent).rect([32.0, 9.0, 14.0, 1.0], skin.dim).rect([0.0, 20.0, w, 1.0], skin.hairline),
    };
    if matches!(skin.theme, Theme::Native | Theme::Glass) {
        // The traffic lights, without their colours.
        shape = (0..3).fold(shape, |shape, i| shape.rounded_rect([6.0 + 7.0 * i as f32, 8.0, 5.0, 5.0], 2.5, skin.dim.alpha(0.45)));
    }
    let (left, top, wide) = (10.0, 28.0, w - 20.0);
    let card = [left - 4.0, top - 3.0, wide + 8.0, h - top - 3.0];
    shape = match skin.theme {
        Theme::Native | Theme::Glass => shape.rounded_rect(card, skin.corner().min(7.0), skin.card),
        Theme::Classic => bevel(bevel(shape, [card[0] + 1.0, card[1] + 1.0, card[2], card[3]], Color::WHITE, Color::WHITE), card, skin.hairline, skin.hairline),
        Theme::Mono => shape,
    };
    // A reading, a line of small print, a graph and a meter.
    shape = shape.rect([left, top + 2.0, 22.0, 6.0], skin.text).rect([left + 28.0, top + 4.0, 34.0, 3.0], skin.dim.alpha(0.6));
    let points: Vec<[f32; 2]> = [0.7, 0.62, 0.66, 0.4, 0.2, 0.34, 0.6, 0.55, 0.42, 0.5]
        .iter()
        .enumerate()
        .map(|(i, v)| [left + wide * i as f32 / 9.0, top + 14.0 + 22.0 * v])
        .collect();
    let floor = top + 37.0;
    if skin.is(Theme::Classic) {
        shape = shape.rect([left, top + 12.0, wide, 26.0], Color::BLACK).rect([left + 1.0, top + 13.0, wide - 2.0, 24.0], skin.well);
    }
    let mut area = points.clone();
    area.extend([[left + wide, floor], [left, floor]]);
    let wash = if skin.is(Theme::Classic) { skin.series[0].mix(Color::WHITE, 0.72) } else { skin.series[0].alpha(0.16) };
    shape = shape.fill(area, wash).stroke(points, if skin.is(Theme::Glass) { 2.0 } else { 1.2 }, skin.series[0]);
    let round = match skin.theme {
        Theme::Native | Theme::Glass => 2.0,
        Theme::Classic | Theme::Mono => 0.0,
    };
    shape.rounded_rect([left, h - 14.0, wide, 4.0], round, skin.track).rounded_rect([left, h - 14.0, wide * 0.55, 4.0], round, skin.series[0])
}
