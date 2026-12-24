//! The popover under the menu bar.

use rune::{Color, Cx, El, ScrollSpec, Shape, SystemMaterial, Tx, col, el, row};

use super::parts::button;
use super::recorder::measure_button;
use super::skin::Skin;
use super::{Page, Ui, sections};
use crate::config::Theme;

pub const WIDTH: f32 = 320.0;

pub fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    let skin = ui.skin(cx).floating();
    cx.focus_ring(2.0, 1.0, skin.accent);
    let edge = if skin.is(Theme::Mono) { 14.0 } else { 10.0 };
    let mut body = col()
        .key("sections")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .px(edge)
        .pb(edge)
        .gap(if skin.is(Theme::Mono) { 6.0 } else { 8.0 });
    let mut head = None;
    if let (Some(frame), Some(s)) = (&ui.frame, ui.shown()) {
        head = Some(sections::status(ui, &skin, frame, true, |ui: &mut Ui, _: &mut Tx| (ui.open_window)(Page::Recorder)));
        // What is wrong comes first, then what is doing it.
        body = body
            .child(sections::vitals(&skin, s))
            .child(sections::cpu(ui, &skin, s, false))
            .child(sections::tasks(&skin, "top-cpu", "Top processes", &s.top_cpu()[..s.top_cpu().len().min(5)], sections::by_cpu, |t| t.cpu))
            .child(sections::memory_use(ui, &skin, s, false))
            .child(sections::sensors(ui, &skin, s))
            .child(sections::gpu(ui, &skin, s))
            .child(sections::network(ui, &skin, s))
            .child(sections::disk(ui, &skin, s))
            .children(sections::battery(&skin, s));
    } else {
        body = body.pt(edge).child(sections::waiting(&skin));
    }
    let foot = row()
        .key("foot")
        .w_full()
        .center_y()
        .gap(6.0)
        .child(measure_button(&skin, ui.frame.as_ref().and_then(|f| f.record.run.as_ref()), true))
        .child(el().key("space").grow(1.0))
        .child(button(&skin, "settings", "Settings", |ui: &mut Ui, _: &mut Tx| (ui.open_window)(Page::MenuBar)))
        .child(button(&skin, "open", "Open SpO2", |ui: &mut Ui, _: &mut Tx| (ui.open_window)(Page::Overview)));
    let root = col()
        .key("panel")
        .role("dialog")
        .label("SpO2")
        .w_full()
        .h_full()
        .children(skin.is(Theme::Classic).then(|| windoid(&skin)))
        .children(head.map(|status| strip(&skin, "head", [0.0, 0.0, 1.0, 0.0], status)))
        .child(body)
        .child(strip(&skin, "foot-bar", [1.0, 0.0, 0.0, 0.0], foot.py(8.0)));
    match skin.theme {
        Theme::Native => root.fill(Color::TRANSPARENT).radius(16.0).clip_rounded(16.0).system_material(SystemMaterial::Popover),
        // One sheet of the real material holds everything. What stands in for it without a
        // desktop behind, as in a snapshot, is only a tint.
        Theme::Glass => {
            let stand_in = if skin.dark { Color::srgb(0x2a2a2c).alpha(0.6) } else { Color::WHITE.alpha(0.55) };
            root.fill(stand_in).radius(26.0).clip_rounded(26.0).system_material(SystemMaterial::Glass)
        }
        Theme::Classic => root.fill(skin.window).border(1.0, Color::BLACK),
        Theme::Mono => root.fill(skin.window).radius(10.0).clip_rounded(10.0).border(1.0, skin.hairline),
    }
}

/// The band at the top or bottom. On glass it is a plate of its own, so no words lie on the bare
/// material; elsewhere a rule on the side given in `rule` sets it apart.
fn strip(skin: &Skin, key: &'static str, rule: [f32; 4], inside: El) -> El {
    let band = row().key(key).w_full().child(inside);
    match skin.theme {
        Theme::Glass => row().key(key).w_full().padding(10.0).child(band.px(12.0).radius(18.0).fill(skin.card)),
        Theme::Classic => band.px(10.0).border_sides(rule, Color::BLACK),
        Theme::Native | Theme::Mono => band.px(if skin.is(Theme::Mono) { 14.0 } else { 12.0 }).border_sides(rule, skin.hairline),
    }
}

/// The short ridged bar of a Platinum floating window.
fn windoid(skin: &Skin) -> El {
    let ridge = skin.hairline;
    el().key("windoid").w_full().h(12.0).a11y_hidden().border_sides([0.0, 0.0, 1.0, 0.0], Color::BLACK).shape_with(move |[w, _], _| {
        (0..3).fold(Shape::new(), |shape, i| {
            let y = 3.0 + 2.0 * i as f32;
            shape.rect([4.0, y, w - 8.0, 1.0], Color::WHITE).rect([5.0, y + 1.0, w - 8.0, 1.0], ridge)
        })
    })
}
