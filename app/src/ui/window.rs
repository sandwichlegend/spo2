//! The desktop window: everything at once, and the settings.

use rune::{Cx, El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Kit, SortableItem, SortableList};

use super::parts::{button, choice, note, section};
use super::skin::Skin;
use super::{Page, Preview, Ui, sections};
use crate::config::{INTERVALS, Item, Look, Metric, Theme};
use crate::frame::uptime;

pub const SIZE: (f32, f32) = (820.0, 760.0);
pub const MIN_SIZE: (f32, f32) = (640.0, 420.0);

pub fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    let skin = Skin::new(ui.mono(), cx.system_dark());
    let page = match ui.page {
        Page::Overview => overview(ui, &skin),
        Page::MenuBar => menu_bar(ui, &skin),
        Page::General => general(ui, &skin),
    };
    let insets = cx.chrome_insets();
    let mut tabs = row().key("tabs").role("tablist").gap(4.0);
    for (page, name) in [(Page::Overview, "Overview"), (Page::MenuBar, "Menu bar"), (Page::General, "General")] {
        tabs = tabs.child(choice(&skin, name, name, ui.page == page, move |ui, _| ui.go(page)).role("tab"));
    }
    let up = ui.frame.as_ref().map(|f| format!("{} {}", skin.say("Up"), uptime(f.now.uptime_secs))).unwrap_or_default();
    let bar = row()
        .key("bar")
        .w_full()
        .h(48.0)
        .center_y()
        .pl(insets.leading.max(16.0) + 8.0)
        .pr(insets.trailing.max(16.0))
        .window_drag()
        .child(tabs)
        .child(el().key("space").grow(1.0))
        .child(text(up).key("up").font(skin.small()).color(skin.dim));
    col().key("window").w_full().h_full().fill(skin.window).child(bar).child(
        // Each page keeps its own scroll position.
        col()
            .key(format!("{:?}", ui.page))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .px(16.0)
            .pb(16.0)
            .child(page),
    )
}

fn overview(ui: &Ui, skin: &Skin) -> El {
    let Some(frame) = &ui.frame else { return sections::waiting(skin) };
    let s = &*frame.now;
    let gap = if skin.mono { 28.0 } else { 12.0 };
    let column = |key: &'static str| col().key(key).grow(1.0).flex_basis(0.0).min_w(0.0).gap(12.0);
    row()
        .key("overview")
        .w_full()
        .items_start()
        .gap(gap)
        .child(
            column("left")
                .child(sections::cpu(ui, skin, s))
                .child(sections::memory_use(skin, s))
                .child(sections::network(ui, skin, s))
                .child(sections::tasks(skin, "top-cpu", "Top by CPU", &frame.top_cpu, sections::by_cpu)),
        )
        .child(
            column("right")
                .child(sections::gpu(ui, skin, s))
                .child(sections::sensors(ui, skin, s))
                .children(sections::battery(skin, s))
                .child(sections::disk(ui, skin, s))
                .child(sections::tasks(skin, "top-memory", "Top by memory", &frame.top_memory, sections::by_memory)),
        )
}

fn picture(skin: &Skin, preview: &Preview) -> El {
    el().key("picture").size(preview.size.0, preview.size.1).pixels(&preview.pixels).pixels_tint(skin.text)
}

fn menu_bar(ui: &Ui, skin: &Skin) -> El {
    let mut kit = Kit::neutral(skin.dark);
    kit.c.bg_accent = skin.accent;
    kit.c.border_focus = skin.accent;
    let rows = ui.config.items.iter().enumerate().map(|(at, &item)| component(ui, skin, at, item));
    let list = SortableList::new("components")
        .label("Menu bar components")
        .gap(if skin.mono { 0.0 } else { 8.0 })
        .items(rows)
        .state(&ui.order, |ui: &mut Ui| &mut ui.order)
        .on_move(|ui: &mut Ui, moved| {
            ui.edit(|config| {
                let item = config.items.remove(moved.from_index);
                config.items.insert(moved.to_index.min(config.items.len()), item);
            });
        })
        .build(&kit);
    let mut add = row().key("add").w_full().flex_wrap().gap(6.0);
    let present = |m: &Metric| ui.frame.as_ref().is_none_or(|f| m.present(&f.now));
    for metric in Metric::ALL.into_iter().filter(present) {
        add = add.child(button(skin, metric.name(), &format!("+ {}", metric.name()), move |ui, _| {
            ui.edit(|config| config.items.push(Item { metric, look: metric.looks()[0] }));
        }));
    }
    let strip = row().key("strip").w_full().h(40.0).center().children(ui.whole.as_ref().map(|p| picture(skin, p)));
    col()
        .key("menu-bar")
        .w_full()
        .gap(12.0)
        .child(section(skin, "preview", "Preview", String::new(), vec![strip]))
        .child(note(skin, "help", skin.say("Drag a row to reorder it. Pick how each one looks.")))
        .child(list)
        .child(section(skin, "adding", "Add a component", String::new(), vec![add]))
}

fn component(ui: &Ui, skin: &Skin, at: usize, item: Item) -> SortableItem {
    let mut looks = row().key("looks").w_full().flex_wrap().gap(6.0);
    for &look in item.metric.looks() {
        looks = looks.children(ui.looks.get(&(item.metric, look)).map(|p| swatch(skin, at, look, look == item.look, p)));
    }
    let head = row()
        .key("head")
        .w_full()
        .center_y()
        .gap(8.0)
        .child(text("⠿").key("grip").font(skin.body()).color(skin.dim).a11y_hidden())
        .child(text(skin.say(item.metric.name())).key("name").font(skin.strong()).color(skin.text))
        .child(text(skin.say(item.look.name())).key("look").font(skin.body()).color(skin.dim))
        .child(el().key("space").grow(1.0))
        .child(button(skin, "remove", "Remove", move |ui, _| {
            ui.edit(|config| {
                config.items.remove(at);
            });
        }));
    let body = col().key("component").w_full().gap(8.0).child(head).child(looks);
    let body = if skin.mono {
        body.py(12.0).fill(skin.window).border_sides([1.0, 0.0, 0.0, 0.0], skin.hairline)
    } else {
        body.padding(12.0).radius(12.0).continuous_corners().fill(skin.card).border(0.5, skin.hairline)
    };
    // Named by metric and occurrence, so a row keeps its identity while others move around it.
    let nth = ui.config.items[..at].iter().filter(|i| i.metric == item.metric).count();
    SortableItem::new(format!("{} {nth}", item.metric.name()), item.metric.name(), body)
}

/// A look, drawn by the menu bar's own renderer from live readings.
fn swatch(skin: &Skin, at: usize, look: Look, on: bool, preview: &Preview) -> El {
    row()
        .key(look.name())
        .role("radio")
        .label(look.name())
        .checked(on)
        .focusable(true)
        .h(34.0)
        .px(10.0)
        .center()
        .radius(skin.radius(8.0))
        .border(if on { 1.5 } else { 1.0 }, if on { skin.accent } else { skin.hairline })
        .hover(skin.hover)
        .on_press(move |ui: &mut Ui, _: &mut Tx| ui.edit(|config| config.items[at].look = look))
        .child(picture(skin, preview))
}

fn general(ui: &Ui, skin: &Skin) -> El {
    let setting = |key: &'static str, name: &str, control: El| {
        row()
            .key(key)
            .w_full()
            .h(36.0)
            .center_y()
            .child(text(skin.say(name)).key("name").font(skin.body()).color(skin.text))
            .child(el().key("space").grow(1.0))
            .child(control)
    };
    let mut themes = row().key("themes").role("radiogroup").label("Theme").gap(4.0);
    for (theme, name) in [(Theme::Native, "macOS"), (Theme::Mono, "Terminal")] {
        themes = themes.child(choice(skin, name, name, ui.config.theme == theme, move |ui, _| ui.edit(|c| c.theme = theme)));
    }
    let mut paces = row().key("paces").role("radiogroup").label("Update every").gap(4.0);
    for secs in INTERVALS {
        let name = format!("{secs}s");
        paces = paces.child(choice(skin, name.clone(), &name, ui.config.interval_secs == secs, move |ui, _| {
            ui.edit(|c| c.interval_secs = secs);
        }));
    }
    let on = ui.login.is_enabled();
    let login = choice(skin, "login-switch", if on { "On" } else { "Off" }, on, move |ui, _| {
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
    })
    .role("switch")
    .label("Open at login");
    let mut body = vec![
        setting("theme", "Theme", themes),
        setting("pace", "Update every", paces),
        setting("login", "Open at login", login),
    ];
    if ui.login == rune::LoginItemStatus::RequiresApproval {
        body.push(note(skin, "approval", "Allow SpO2 in System Settings, under Login Items.".into()));
    }
    if ui.login_failed {
        body.push(note(skin, "login-failed", "macOS refused. Move SpO2.app to Applications and try again.".into()));
    }
    body.push(row().key("quit-row").w_full().pt(6.0).child(button(skin, "quit", "Quit SpO2", |_, tx| tx.quit())));
    section(skin, "general", "General", String::new(), body)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use rune::{Env, Runtime};

    use super::*;
    use crate::config::Config;
    use crate::monitor::Command;

    const MEMORY: &str = "components-item-Memory 0/inner/component";

    fn settings() -> (Runtime<Ui>, Receiver<Command>) {
        let (commands, inbox) = channel();
        let mut ui = Ui::new(Config::default(), commands, |_| {});
        ui.receive(crate::sample_frame());
        ui.go(Page::MenuBar);
        let mut rt = Runtime::new(ui, view, SIZE, Env::new(true, 2.0));
        settle(&mut rt);
        (rt, inbox)
    }

    fn settle(rt: &mut Runtime<Ui>) {
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn centre(rt: &Runtime<Ui>, path: &str) -> [f32; 2] {
        rt.find(path).unwrap_or_else(|| panic!("no {path}")).into()
    }

    fn click(rt: &mut Runtime<Ui>, path: &str) {
        let [x, y] = centre(rt, path);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    }

    fn saved(inbox: &Receiver<Command>) -> Vec<(Metric, Look)> {
        let Some(Command::Configure(config)) = inbox.try_iter().last() else { panic!("nothing was sent to save") };
        config.items.iter().map(|i| (i.metric, i.look)).collect()
    }

    #[test]
    fn components_can_be_added_restyled_dragged_and_removed() {
        let (mut rt, inbox) = settings();
        let start = Config::default().items;

        click(&mut rt, "add/Power");
        let items = saved(&inbox);
        assert_eq!((items.len(), items[4]), (5, (Metric::Power, Look::Value)));

        click(&mut rt, &format!("{MEMORY}/looks/Bar"));
        assert_eq!(saved(&inbox)[1], (Metric::Memory, Look::Bar));

        let [x, y] = centre(&rt, &format!("{MEMORY}/head/name"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        for step in 1..=20 {
            rt.pointer_move(x, y - 6.0 * step as f32);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(x, y - 120.0);
        settle(&mut rt);
        assert_eq!(saved(&inbox)[..2], [(Metric::Memory, Look::Bar), (start[0].metric, start[0].look)]);

        click(&mut rt, &format!("{MEMORY}/head/remove"));
        let left: Vec<Metric> = saved(&inbox).into_iter().map(|(m, _)| m).collect();
        assert_eq!(left, [Metric::Cpu, Metric::Temperature, Metric::Network, Metric::Power]);
    }
}
