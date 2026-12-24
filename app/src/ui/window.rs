//! The desktop window: its frame in each theme, and the overview.

use rune::{Color, Cx, El, ScrollSpec, Shape, SystemMaterial, Titlebar, Tx, col, el, row, text};

use super::parts::{bevel, choice, choices};
use super::skin::Skin;
use super::{Page, Ui, general, menu_bar, recorder, sections, welcome};
use crate::config::Theme;

pub const SIZE: (f32, f32) = (820.0, 760.0);
pub const MIN_SIZE: (f32, f32) = (640.0, 420.0);
/// The band the window's own controls sit in. Classic draws a title bar of its own height.
pub const BAR: f32 = 52.0;
const TITLE: f32 = 22.0;

pub fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    let skin = ui.skin(cx);
    let classic = skin.is(Theme::Classic);
    cx.focus_ring(2.0, 1.0, skin.accent);
    // Classic has its own close, zoom and collapse boxes, so the traffic lights go.
    cx.set_titlebar(Titlebar::new(if classic { TITLE } else { BAR }).controls(!classic));
    // Until the first questions are answered they are all there is.
    let new = ui.config.save_history.is_none();
    let page = match ui.page {
        _ if new => welcome::page(ui, &skin, cx.system_dark(), cx.accent()),
        Page::Overview => overview(ui, &skin),
        Page::Recorder => recorder::page(ui, &skin),
        Page::MenuBar => menu_bar::page(ui, &skin),
        Page::General => general::page(ui, &skin, cx.system_dark(), cx.accent()),
    };
    let edge = skin.gap() + if skin.is(Theme::Classic) { 2.0 } else { 6.0 };
    let mut content = col().key("content").w_full().grow(1.0).min_h(0.0).fill(skin.window);
    // The line that sums the Mac up stays put above the overview while it scrolls.
    if let Some(frame) = ui.frame.as_ref().filter(|_| !new && ui.page == Page::Overview) {
        let status = sections::status(ui, &skin, frame, false, |ui: &mut Ui, _: &mut Tx| ui.go(Page::Recorder));
        content = content.child(row().key("summary").w_full().px(edge).child(status));
    }
    content = content.child(
        // Each page keeps its own scroll position.
        col()
            .key(if new { "Welcome".to_owned() } else { format!("{:?}", ui.page) })
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .px(edge)
            .pt(if !new && ui.page == Page::Overview { 0.0 } else { skin.gap() })
            .pb(edge)
            .child(page),
    );
    let window = col().key("window").w_full().h_full().child(bar(ui, &skin, cx)).child(content);
    // Glass shows the desktop through its toolbar, so nothing may be painted behind that.
    if skin.is(Theme::Glass) { window } else { window.fill(skin.window) }
}

fn bar(ui: &Ui, skin: &Skin, cx: &Cx<Ui>) -> El {
    if skin.is(Theme::Classic) {
        return platinum(ui, skin);
    }
    let insets = cx.chrome_insets();
    let mut tabs = choices(skin, "tabs", "Pages").role("tablist");
    for (page, name) in Page::ALL {
        tabs = tabs.child(choice(skin, name, name, ui.page == page, move |ui: &mut Ui, _: &mut Tx| ui.go(page)).role("tab"));
    }
    // The welcome page has nowhere else to go yet.
    let tabs = (ui.config.save_history.is_some()).then_some(tabs);
    let bar = row()
        .key("bar")
        .w_full()
        .h(BAR)
        .center_y()
        .pl(insets.leading.max(16.0) + 10.0)
        .pr(insets.trailing.max(16.0))
        .window_drag();
    match skin.theme {
        // The real material, on the layer that holds the window's controls and nothing else. The
        // tabs get the popover's plate, which keeps their words readable over any desktop.
        Theme::Glass => {
            let stand_in = if skin.dark { Color::srgb(0x2a2a2c).alpha(0.6) } else { Color::WHITE.alpha(0.55) };
            bar.fill(stand_in).system_material(SystemMaterial::Glass).children(tabs.map(|t| t.fill(skin.floating().card)))
        }
        Theme::Mono => bar.border_sides([0.0, 0.0, 1.0, 0.0], skin.hairline).children(tabs),
        _ => bar.children(tabs),
    }
}

/// Mac OS 8's window frame: a ridged title bar with its three boxes, and a row of tabs.
fn platinum(ui: &Ui, skin: &Skin) -> El {
    let (face, ridge) = (skin.window, skin.hairline);
    let gadget = move |key: &'static str, label: &'static str, inner: fn(Shape) -> Shape, act: fn(&mut Tx)| {
        el().key(key)
            .role("button")
            .label(label)
            .focusable(true)
            .size(13.0, 13.0)
            .fill(face)
            .press_fill(ridge)
            .border(1.0, Color::BLACK)
            .shape(inner(bevel(Shape::new(), [1.0, 1.0, 11.0, 11.0], Color::WHITE, ridge)))
            .on_press(move |_: &mut Ui, tx: &mut Tx| act(tx))
    };
    // Each box and the title rest on a clear patch that breaks the ridges.
    let patch = |key: &'static str, inside: El| row().key(key).h_full().px(4.0).center_y().fill(face).child(inside);
    let zoom = |shape: Shape| bevel(shape, [2.0, 2.0, 6.0, 6.0], Color::BLACK, Color::BLACK);
    let collapse = |shape: Shape| shape.rect([2.0, 5.0, 9.0, 1.0], Color::BLACK).rect([2.0, 7.0, 9.0, 1.0], Color::BLACK);
    let title = row()
        .key("title")
        .w_full()
        .h(TITLE)
        .px(5.0)
        .center_y()
        .window_drag()
        .shape_with(move |[w, h], _| {
            let mut shape = Shape::new();
            for y in (0..6).map(|i| 5.0 + 2.0 * i as f32) {
                shape = shape.rect([6.0, y, w - 12.0, 1.0], Color::WHITE).rect([6.0, y + 1.0, w - 12.0, 1.0], ridge);
            }
            shape.rect([0.0, h - 1.0, w, 1.0], ridge)
        })
        .child(patch("close-patch", gadget("close", "Close", |shape| shape, |tx| tx.close_window())))
        .child(el().key("left").grow(1.0))
        .child(patch("name", text("SpO2").key("words").font(skin.font(12.0, 700.0)).color(skin.text)))
        .child(el().key("right").grow(1.0))
        .child(patch("zoom-patch", gadget("zoom", "Zoom", zoom, |tx| tx.toggle_maximized())))
        .child(patch("collapse-patch", gadget("collapse", "Minimize", collapse, |tx| tx.minimize())));
    if ui.config.save_history.is_none() {
        return title.key("bar");
    }
    // The chosen tab has no bottom edge, so it runs into the page below it.
    let edge = |key: &'static str| el().key(key).h_full().border_sides([0.0, 0.0, 1.0, 0.0], Color::BLACK);
    let mut tabs = row().key("tabs").role("tablist").label("Pages").w_full().h(28.0).pt(5.0).child(edge("lead").w(10.0));
    for (page, name) in Page::ALL {
        let on = ui.page == page;
        tabs = tabs.child(
            row()
                .key(name)
                .role("tab")
                .label(name)
                .checked(on)
                .focusable(true)
                .h_full()
                .px(12.0)
                .center()
                .fill(if on { face } else { skin.track })
                .border_sides([1.0, 1.0, if on { 0.0 } else { 1.0 }, 1.0], Color::BLACK)
                .shape_with(move |[w, h], _| {
                    Shape::new().rect([1.0, 1.0, w - 2.0, 1.0], Color::WHITE).rect([1.0, 1.0, 1.0, h - 2.0], Color::WHITE)
                })
                .on_press(move |ui: &mut Ui, _: &mut Tx| ui.go(page))
                .child(text(name).key("words").font(skin.font(12.0, if on { 700.0 } else { 400.0 })).color(skin.text).a11y_hidden()),
        );
        tabs = tabs.child(edge("gap").key(format!("after {name}")).w(2.0));
    }
    col().key("bar").w_full().child(title).child(tabs.child(edge("rest").grow(1.0)))
}

fn overview(ui: &Ui, skin: &Skin) -> El {
    let Some(s) = ui.shown() else { return sections::waiting(skin) };
    let gap = skin.gap();
    // Side by side and equally tall. What happened is on the left, and what did it on the right.
    let cell = |share: f32, inside: El| col().key("cell").grow(share).flex_basis(0.0).min_w(0.0).child(inside.grow(1.0));
    let band = |key: &'static str, cells: Vec<El>| row().key(key).w_full().items_stretch().gap(gap).children(cells);
    let top_cpu = sections::tasks(skin, "top-cpu", "Top by CPU", s.top_cpu(), sections::by_cpu, |t| t.cpu);
    // Memory moves slowly, so its band is the shorter one.
    let most = s.top_memory();
    let top_memory = sections::tasks(skin, "top-memory", "Top by memory", &most[..most.len().min(8)], sections::by_memory, |t| t.memory as f32);
    let mut traffic = vec![cell(1.0, sections::network(ui, skin, s)), cell(1.0, sections::disk(ui, skin, s))];
    traffic.extend(sections::battery(skin, s).map(|battery| cell(1.0, battery)));
    col()
        .key("overview")
        .w_full()
        .gap(gap)
        .child(band("cpu-row", vec![cell(1.7, sections::cpu(ui, skin, s, true)), cell(1.0, top_cpu)]))
        .child(band("memory-row", vec![cell(1.7, sections::memory_use(ui, skin, s, true)), cell(1.0, top_memory)]))
        .child(band("chip-row", vec![cell(1.0, sections::sensors(ui, skin, s)), cell(1.0, sections::gpu(ui, skin, s))]))
        .child(band("traffic-row", traffic))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use rune::{Env, Runtime};

    use super::*;
    use crate::config::{Config, Look, Metric};
    use crate::monitor::Command;

    const MEMORY: &str = "components-item-Memory 0/inner/component";

    fn settings() -> (Runtime<Ui>, Receiver<Command>) {
        let (commands, inbox) = channel();
        let mut ui = Ui::new(Config { save_history: Some(false), ..Config::default() }, commands, |_| {});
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

    fn saved(inbox: &Receiver<Command>) -> Vec<(Metric, Look, bool)> {
        let Some(Command::Configure(config)) = inbox.try_iter().last() else { panic!("nothing was sent to save") };
        config.items.iter().map(|i| (i.metric, i.look, i.quiet)).collect()
    }

    #[test]
    fn components_can_be_added_restyled_hushed_dragged_and_removed() {
        let (mut rt, inbox) = settings();
        let start = Config::default().items;

        click(&mut rt, "add/Power");
        let items = saved(&inbox);
        assert_eq!((items.len(), items[4]), (5, (Metric::Power, Look::Value, false)));

        // Picking a row puts its looks on offer.
        click(&mut rt, &format!("{MEMORY}/name"));
        click(&mut rt, "looks/Bar");
        assert_eq!(saved(&inbox)[1], (Metric::Memory, Look::Bar, false));

        click(&mut rt, &format!("{MEMORY}/quiet-cell/quiet"));
        assert_eq!(saved(&inbox)[1], (Metric::Memory, Look::Bar, true));

        let [x, y] = centre(&rt, &format!("{MEMORY}/name"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        for step in 1..=20 {
            rt.pointer_move(x, y - 6.0 * step as f32);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(x, y - 120.0);
        settle(&mut rt);
        assert_eq!(saved(&inbox)[..2], [(Metric::Memory, Look::Bar, true), (start[0].metric, start[0].look, false)]);

        click(&mut rt, &format!("{MEMORY}/remove"));
        let left: Vec<Metric> = saved(&inbox).into_iter().map(|(m, _, _)| m).collect();
        assert_eq!(left, [Metric::Cpu, Metric::Temperature, Metric::Network, Metric::Power]);
    }
}
