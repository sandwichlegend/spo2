//! The Menu bar page: the components in order, and the looks of the one that is picked.

use rune::{Color, El, LineCap, Shape, Tx, col, el, row, text};
use rune_kit::{Kit, SortableItem, SortableList};

use super::parts::{button, note, section, surface, toggle};
use super::skin::Skin;
use super::{Preview, Ui};
use crate::config::{Item, Look, Metric, Theme};

/// The room a row keeps for its quiet switch, whichever theme draws it.
const QUIET: f32 = 46.0;

pub fn page(ui: &Ui, skin: &Skin) -> El {
    let half = |key: &'static str, share: f32, inside: El| col().key(key).grow(share).flex_basis(0.0).min_w(0.0).gap(skin.gap()).child(inside);
    col()
        .key("menu-bar")
        .w_full()
        .gap(skin.gap())
        .child(preview(ui, skin))
        .child(
            row()
                .key("editor")
                .w_full()
                .items_start()
                .gap(skin.gap())
                .child(half("components-half", 1.15, components(ui, skin)).child(adding(ui, skin)))
                .children(ui.config.items.get(ui.picked).map(|&item| half("looks-half", 1.0, looks(ui, skin, item)))),
        )
}

fn picture(skin: &Skin, preview: &Preview) -> El {
    el().key("picture").size(preview.size.0, preview.size.1).pixels(&preview.pixels).pixels_tint(skin.text).a11y_hidden()
}

/// What marks the picked component, in the row and in the preview: lavender in Classic, a rule
/// in Terminal, a tint of the accent in the others. The row's weight says it too.
fn picked(skin: &Skin, on: bool) -> Color {
    match skin.theme {
        _ if !on => Color::TRANSPARENT,
        Theme::Classic => Color::srgb(0xccccff),
        Theme::Mono => skin.hover,
        Theme::Native | Theme::Glass => skin.accent.alpha(0.16),
    }
}

/// The components as the menu bar draws them. Quiet ones are faint, and pressing one picks it.
fn preview(ui: &Ui, skin: &Skin) -> El {
    let mut strip = row().key("strip").h(34.0).px(10.0).center_y().gap(1.0).radius(skin.corner().min(9.0)).fill(skin.track);
    if skin.is(Theme::Classic) {
        strip = strip.fill(Color::WHITE).border(1.0, Color::BLACK);
    }
    for (at, (item, preview)) in ui.config.items.iter().zip(&ui.items).enumerate() {
        strip = strip.child(
            row()
                .key(format!("item{at}"))
                .role("button")
                .label(format!("Pick {}", item.metric.name()))
                .focusable(true)
                .h(26.0)
                .px(4.0)
                .center()
                .radius(skin.corner().min(5.0))
                .fill(picked(skin, at == ui.picked))
                .hover(skin.hover)
                .on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at))
                .child(picture(skin, preview).opacity(if item.quiet { 0.35 } else { 1.0 })),
        );
    }
    let words = "Drawn by the menu bar's own code, from live readings. A faint component is quiet: it stays out of the menu bar until it has something to say.";
    section(skin, "preview", "Menu bar", String::new(), vec![
        row().key("bar").w_full().center().child(strip),
        note(skin, "help", skin.say(words)),
    ])
}

fn components(ui: &Ui, skin: &Skin) -> El {
    let mut kit = Kit::neutral(skin.dark);
    kit.c.bg_accent = skin.accent;
    kit.c.border_focus = skin.accent;
    let rows = ui.config.items.iter().enumerate().map(|(at, &item)| component(ui, skin, at, item));
    let list = SortableList::new("components")
        .label("Menu bar components")
        .gap(0.0)
        .items(rows)
        .state(&ui.order, |ui: &mut Ui| &mut ui.order)
        .on_move(|ui: &mut Ui, moved| {
            let to = moved.to_index.min(ui.config.items.len().saturating_sub(1));
            // The row in hand stays the picked one.
            ui.picked = to;
            ui.edit(|config| {
                let item = config.items.remove(moved.from_index);
                config.items.insert(to, item);
            });
        })
        .build(&kit);
    let caption = |words: &str| text(skin.say(words)).key(words.to_owned()).font(skin.small()).color(skin.dim);
    let head = row()
        .key("columns")
        .w_full()
        .center_y()
        .px(8.0)
        .child(caption("Drag to reorder"))
        .child(el().key("space").grow(1.0))
        .child(row().key("quiet").w(QUIET).center().child(caption("Quiet")))
        .child(el().key("remove").w(30.0));
    surface(skin, col().key("list").role("group").label("Components").w_full().gap(4.0).child(head).child(list))
}

fn component(ui: &Ui, skin: &Skin, at: usize, item: Item) -> SortableItem {
    let (name, on) = (item.metric.name(), at == ui.picked);
    let quiet = match item.metric.quiet_until() {
        Some(until) => toggle(skin, "quiet", &format!("Quiet: hide {name} until it is {until}"), item.quiet, move |ui: &mut Ui, _: &mut Tx| {
            ui.edit(|config| config.items[at].quiet = !item.quiet);
        })
        .help(skin.say(&format!("Hidden until {until}"))),
        // A clock is never news, so it can't be quiet.
        None => text("–").key("quiet").font(skin.body()).color(skin.dim).help(skin.say("Always shown")),
    };
    let ink = skin.dim;
    let remove = el()
        .key("remove")
        .role("button")
        .label(format!("Remove {name}"))
        .focusable(true)
        .size(22.0, 22.0)
        .radius(skin.corner().min(6.0))
        .hover(skin.hover)
        .shape(Shape::new().line([7.0, 7.0], [15.0, 15.0], 1.5, LineCap::Round, ink).line([15.0, 7.0], [7.0, 15.0], 1.5, LineCap::Round, ink))
        .on_press(move |ui: &mut Ui, _: &mut Tx| {
            ui.edit(|config| _ = config.items.remove(at));
        });
    let body = row()
        .key("component")
        .w_full()
        .h(36.0)
        .px(8.0)
        .center_y()
        .gap(8.0)
        .radius(skin.corner().min(7.0))
        .fill(picked(skin, on))
        .border_sides([0.0, 0.0, 0.0, if on && skin.is(Theme::Mono) { 2.0 } else { 0.0 }], skin.accent)
        .child(text("⠿").key("grip").font(skin.body()).color(skin.dim).a11y_hidden())
        .child(text(skin.say(name)).key("name").font(if on { skin.strong() } else { skin.body() }).color(skin.text))
        .child(el().key("space").grow(1.0))
        .children(ui.items.get(at).map(|p| picture(skin, p).opacity(if item.quiet { 0.35 } else { 1.0 })))
        .child(row().key("quiet-cell").w(QUIET).center().child(quiet))
        .child(remove);
    // Named by metric and occurrence, so a row keeps its identity while others move around it.
    let nth = ui.config.items[..at].iter().filter(|i| i.metric == item.metric).count();
    SortableItem::new(format!("{name} {nth}"), name, body).selected(on).on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at))
}

fn adding(ui: &Ui, skin: &Skin) -> El {
    let mut add = row().key("add").w_full().flex_wrap().gap(6.0);
    let present = |m: &Metric| ui.frame.as_ref().is_none_or(|f| m.present(f.now()));
    for metric in Metric::ALL.into_iter().filter(present) {
        add = add.child(button(skin, metric.name(), metric.name(), move |ui: &mut Ui, _: &mut Tx| {
            ui.edit(|config| config.items.push(Item { metric, look: metric.looks()[0], quiet: false }));
            ui.pick(ui.config.items.len() - 1);
        }));
    }
    section(skin, "adding", "Add a component", String::new(), vec![add])
}

/// Every look the picked component can take, and what quiet means for it.
fn looks(ui: &Ui, skin: &Skin, item: Item) -> El {
    let at = ui.picked;
    let mut gallery = row().key("looks").role("radiogroup").label("Look").w_full().flex_wrap().gap(6.0);
    for (look, preview) in &ui.looks {
        gallery = gallery.child(swatch(skin, at, *look, *look == item.look, preview));
    }
    let mut body = vec![gallery];
    if let Some(until) = item.metric.quiet_until() {
        let showing = ui.frame.as_ref().is_some_and(|f| f.matters(item.metric));
        let words = match (item.quiet, showing) {
            (false, _) => format!("Always in the menu bar. Make it quiet to hide it until it is {until}."),
            (true, true) => format!("Quiet: hidden until it is {until}. It is showing now."),
            (true, false) => format!("Quiet: hidden until it is {until}. It is hidden now."),
        };
        body.push(note(skin, "quiet", skin.say(&words)));
    }
    section(skin, "inspector", item.metric.name(), skin.say(item.look.name()), body)
}

/// A look, drawn by the menu bar's own renderer from live readings.
fn swatch(skin: &Skin, at: usize, look: Look, on: bool, preview: &Preview) -> El {
    let made = col()
        .key(look.name())
        .role("radio")
        .label(look.name())
        .checked(on)
        .focusable(true)
        .size(98.0, 58.0)
        .center()
        .gap(3.0)
        .radius(skin.corner().min(9.0))
        .fill(picked(skin, on))
        .hover(skin.hover)
        .on_press(move |ui: &mut Ui, _: &mut Tx| ui.edit(|config| config.items[at].look = look))
        .child(picture(skin, preview))
        .child(text(skin.say(look.name())).key("name").font(if on { skin.font(10.5, 600.0) } else { skin.font(10.5, 400.0) }).color(if on { skin.text } else { skin.dim }).a11y_hidden());
    match skin.theme {
        Theme::Classic => made.border(1.0, Color::BLACK),
        // Terminal has no boxes: a rule under the chosen look, as under its chosen tab.
        Theme::Mono => made.border_sides([0.0, 0.0, 1.0, 0.0], if on { skin.accent } else { Color::TRANSPARENT }),
        _ if on => made.border(1.5, skin.accent),
        _ => made.border(1.0, skin.hairline),
    }
}
