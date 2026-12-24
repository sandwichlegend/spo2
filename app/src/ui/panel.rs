//! The popover under the menu bar.

use rune::{Color, Cx, El, ScrollSpec, SystemMaterial, col, el, row, text};

use super::parts::button;
use super::skin::Skin;
use super::{Page, Ui, sections};
use crate::frame::uptime;

pub const WIDTH: f32 = 320.0;

pub fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    let skin = Skin::new(ui.mono(), cx.system_dark());
    let mut body = col()
        .key("sections")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .padding(if skin.mono { 14.0 } else { 10.0 })
        .gap(if skin.mono { 6.0 } else { 8.0 });
    let mut up = String::new();
    if let Some(frame) = &ui.frame {
        let s = &*frame.now;
        up = format!("{} {}", skin.say("Up"), uptime(s.uptime_secs));
        body = body
            .child(sections::cpu(ui, &skin, s))
            .child(sections::gpu(ui, &skin, s))
            .child(sections::memory_use(&skin, s))
            .child(sections::sensors(ui, &skin, s))
            .child(sections::network(ui, &skin, s))
            .child(sections::disk(ui, &skin, s))
            .children(sections::battery(&skin, s))
            .child(sections::tasks(&skin, "top-cpu", "Top processes", &frame.top_cpu[..frame.top_cpu.len().min(5)], sections::by_cpu));
    } else {
        body = body.child(sections::waiting(&skin));
    }
    let foot = row()
        .key("foot")
        .w_full()
        .center_y()
        .gap(6.0)
        .px(14.0)
        .py(10.0)
        .border_sides([if skin.mono { 1.0 } else { 0.5 }, 0.0, 0.0, 0.0], skin.hairline)
        .child(text(up).key("up").font(skin.small()).color(skin.dim))
        .child(el().key("space").grow(1.0))
        .child(button(&skin, "settings", "Settings", |ui, _| (ui.open_window)(Page::MenuBar)))
        .child(button(&skin, "open", "Open SpO2", |ui, _| (ui.open_window)(Page::Overview)));
    let root = col().key("panel").role("dialog").label("SpO2").w_full().h_full().child(body).child(foot);
    if skin.mono {
        root.fill(skin.window).radius(10.0).clip_rounded(10.0).border(1.0, skin.hairline)
    } else {
        root.fill(Color::TRANSPARENT).radius(16.0).clip_rounded(16.0).system_material(SystemMaterial::Popover)
    }
}
