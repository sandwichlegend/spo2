//! The Menu bar page: the components in order, and the looks of the one that is picked.

use rune::{Color, El, LineCap, PopupItem, PopupMenu, Shape, Tx, col, el, row, text};
use rune_kit::{Kit, SortableItem, SortableList};

use super::parts::{button, note, section, toggle};
use super::skin::{Skin, hex};
use super::{Preview, Ui, aqua, aqua_pages};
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
                .child(half("components-half", 0.92, components(ui, skin)).min_w(258.0).children((!skin.aqua_look()).then(|| adding(ui, skin))))
                .children(ui.config.items.get(ui.picked).map(|&item| half("looks-half", 1.0, looks(ui, skin, item)))),
        )
}

fn picture(skin: &Skin, preview: &Preview) -> El { inked(preview, skin.text) }

fn inked(preview: &Preview, ink: Color) -> El {
    el().key("picture").size(preview.size.0, preview.size.1).pixels(&preview.pixels).pixels_tint(ink).a11y_hidden()
}

/// What marks the picked component, in the row and in the preview: lavender in Classic, a tint of
/// the accent in macOS, and Aqua's blue under white. The row's weight says it too.
fn picked(skin: &Skin, on: bool) -> Color {
    match skin.theme {
        _ if !on => Color::TRANSPARENT,
        Theme::Classic => Color::srgb(0xccccff),
        Theme::Native => skin.accent.alpha(0.16),
        Theme::Bondi => skin.track,
        Theme::Aqua => hex(aqua::CHOSEN),
    }
}

/// The components as the menu bar draws them. Quiet ones are faint, and pressing one picks it.
fn preview(ui: &Ui, skin: &Skin) -> El {
    let mut strip = row().key("strip").h(34.0).px(10.0).center_y().gap(1.0).radius(skin.corner().min(9.0)).fill(skin.track);
    if skin.framed() {
        strip = strip.fill(Color::WHITE).border(1.0, if skin.classic_look() { Color::BLACK } else { skin.hairline });
    }
    let aqua = skin.aqua_look();
    if aqua {
        // The menu bar itself, right across, with its items where they would be.
        strip = row().key("strip").w_full().h(26.0).px(8.0).center_y().justify_end().shape_with(|size, _| aqua::menu_bar(size));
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
                .radius(if aqua { 0.0 } else { skin.corner().min(5.0) })
                .fill(picked(skin, at == ui.picked))
                .hover(skin.hover)
                .on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at))
                .child(inked(preview, if aqua && at == ui.picked { Color::WHITE } else { skin.text }).opacity(if item.quiet { 0.35 } else { 1.0 })),
        );
    }
    let words = "Drawn by the menu bar's own code, from live readings. A faint component is quiet: it stays out of the menu bar until it has something to say.";
    if aqua {
        return aqua_pages::titled(skin, "preview", "Your menu bar", vec![strip, note(skin, "help", "A faint item is quiet: it stays out of the menu bar until it has something to say.")]);
    }
    section(skin, "preview", "Menu bar", String::new(), vec![
        row().key("bar").w_full().center().child(strip),
        note(skin, "help", words),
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
    if skin.aqua_look() {
        let heads = row().key("columns").w_full().child(aqua::head(skin, "Item", false).grow(1.0)).child(aqua::head(skin, "Quiet", false).w(QUIET + 12.0));
        // Room for the rows there are and a few more, as a list has.
        let room = (ui.config.items.len() as f32 + 1.0).max(8.0) * COMPONENT;
        let rows = col().key("rows").w_full().h(room).child(list).shape_with(|size, _| aqua::striped(Shape::new(), size, COMPONENT, 0.0, &[QUIET + 12.0]));
        let buttons = row().key("buttons").w_full().center_y().child(add_button(ui)).child(remove_button(ui)).child(el().key("space").w(10.0)).child(note(skin, "drag", "Drag items to put them in order."));
        return aqua_pages::titled(skin, "list", "Items", vec![col().key("list-box").w_full().child(aqua::list_box(col().key("table").w_full().child(heads).child(rows))).child(buttons.pt(6.0))]);
    }
    let caption = |words: &str| text(words).key(words.to_owned()).font(skin.small()).color(skin.dim);
    let head = row()
        .key("columns")
        .w_full()
        .center_y()
        .px(8.0)
        .child(caption("Drag to reorder"))
        .child(el().key("space").grow(1.0))
        .child(row().key("quiet").w(QUIET).center().child(caption("Quiet")))
        .child(el().key("remove").w(30.0));
    section(skin, "list", "Components", String::new(), vec![head, list])
}

fn component(ui: &Ui, skin: &Skin, at: usize, item: Item) -> SortableItem {
    let (name, on) = (item.metric.name(), at == ui.picked);
    let quiet = match item.metric.quiet_until() {
        Some(until) => toggle(skin, "quiet", &format!("Quiet: hide {name} until {until}"), item.quiet, move |ui: &mut Ui, _: &mut Tx| {
            ui.edit(|config| config.items[at].quiet = !item.quiet);
        })
        .help(format!("Hidden until {until}")),
        // A clock is never news, so it can't be quiet.
        None => text("–").key("quiet").font(skin.body()).color(skin.dim).help("Always shown"),
    };
    // Named by metric and occurrence, so a row keeps its identity while others move around it.
    let nth = ui.config.items[..at].iter().filter(|i| i.metric == item.metric).count();
    if skin.aqua_look() {
        let ink = if on { Color::WHITE } else { skin.text };
        let body = row()
            .key("component")
            .w_full()
            .h(COMPONENT)
            .pl(8.0)
            .center_y()
            .gap(8.0)
            .fill(picked(skin, on))
            .child(text(name).key("name").font(skin.body()).color(ink).grow(1.0).flex_basis(0.0).min_w(0.0).truncate())
            .children(ui.items.get(at).map(|p| inked(p, ink).opacity(if item.quiet { 0.35 } else { 1.0 })))
            .child(row().key("quiet-cell").w(QUIET + 12.0).center().child(quiet));
        return SortableItem::new(format!("{name} {nth}"), name, body).selected(on).on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at));
    }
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
        .child(text("⠿").key("grip").font(skin.body()).color(skin.dim).a11y_hidden())
        .child(text(name).key("name").font(if on { skin.strong() } else { skin.body() }).color(skin.text).grow(1.0).flex_basis(0.0).min_w(0.0).truncate())
        .children(ui.items.get(at).map(|p| picture(skin, p).opacity(if item.quiet { 0.35 } else { 1.0 })))
        .child(row().key("quiet-cell").w(QUIET).center().child(quiet))
        .child(remove);
    SortableItem::new(format!("{name} {nth}"), name, body).selected(on).on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at))
}

/// A row of Aqua's list of components.
const COMPONENT: f32 = 28.0;

/// Aqua's plus opens a menu of what there is to add, and its minus removes the picked one.
fn add_button(ui: &Ui) -> El {
    let there: Vec<Metric> = Metric::ALL.into_iter().filter(|m| ui.frame.as_ref().is_none_or(|f| m.present(f.now()))).collect();
    aqua::square("add", "Add an item", true).on_press(move |_: &mut Ui, tx: &mut Tx| {
        let menu = PopupMenu::new().items(there.iter().map(|m| PopupItem::new(m.name(), m.name())));
        let there = there.clone();
        tx.popup_menu(menu, "add", move |ui: &mut Ui, picked, _| {
            if let Some(&metric) = there.iter().find(|m| Some(m.name()) == picked) {
                add(ui, metric);
            }
        });
    })
}

fn remove_button(ui: &Ui) -> El {
    let (at, any) = (ui.picked, ui.picked < ui.config.items.len());
    let made = aqua::square("remove", "Remove the picked item", false).ml(-1.0);
    if any { made.on_press(move |ui: &mut Ui, _: &mut Tx| ui.edit(|config| _ = config.items.remove(at))) } else { made.opacity(0.5) }
}

fn add(ui: &mut Ui, metric: Metric) {
    ui.edit(|config| config.items.push(Item { metric, look: metric.looks()[0], quiet: false }));
    ui.pick(ui.config.items.len() - 1);
}

fn adding(ui: &Ui, skin: &Skin) -> El {
    let mut all = row().key("add").w_full().flex_wrap().gap(6.0);
    let present = |m: &Metric| ui.frame.as_ref().is_none_or(|f| m.present(f.now()));
    for metric in Metric::ALL.into_iter().filter(present) {
        all = all.child(button(skin, metric.name(), metric.name(), move |ui: &mut Ui, _: &mut Tx| add(ui, metric)));
    }
    section(skin, "adding", "Add a component", String::new(), vec![all])
}

/// Every look the picked component can take, and what quiet means for it.
fn looks(ui: &Ui, skin: &Skin, item: Item) -> El {
    let at = ui.picked;
    let mut gallery = row().key("looks").role("radiogroup").label("Look").w_full().flex_wrap().gap(6.0);
    for (look, preview) in &ui.looks {
        gallery = gallery.child(swatch(skin, at, *look, *look == item.look, preview));
    }
    let aqua = skin.aqua_look();
    if aqua {
        gallery = aqua::list_box(gallery.gap(0.0));
    }
    let mut body = vec![gallery];
    if let Some(until) = item.metric.quiet_until() {
        let showing = ui.frame.as_ref().is_some_and(|f| f.matters(item.metric));
        let words = match (item.quiet, showing) {
            (false, _) => format!("Always in the menu bar. Make it quiet to hide it until {until}."),
            (true, true) => format!("Quiet: hidden until {until}. It is showing now."),
            (true, false) => format!("Quiet: hidden until {until}. It is hidden now."),
        };
        body.push(note(skin, "quiet", &words));
    }
    if aqua {
        return aqua_pages::titled(skin, "inspector", &format!("Show {} as", item.metric.name()), body);
    }
    section(skin, "inspector", item.metric.name(), item.look.name(), body)
}

/// A look, drawn by the menu bar's own renderer from live readings.
fn swatch(skin: &Skin, at: usize, look: Look, on: bool, preview: &Preview) -> El {
    if skin.aqua_look() {
        // Chosen as an icon in the Finder is: grey behind the picture, blue behind the name.
        let tinted = |yes: bool, color: u32| if yes { hex(color) } else { Color::TRANSPARENT };
        let name = text(look.name()).key("name").font(skin.font(11.0, 400.0)).color(if on { Color::WHITE } else { Color::BLACK }).a11y_hidden();
        return col()
            .key(look.name())
            .role("radio")
            .label(look.name())
            .checked(on)
            .focusable(true)
            .w(106.0)
            .h(62.0)
            .center()
            .gap(3.0)
            .on_press(move |ui: &mut Ui, _: &mut Tx| ui.edit(|config| config.items[at].look = look))
            .child(row().key("picture-cell").h(32.0).px(6.0).center().radius(4.0).fill(tinted(on, 0xcfcfcf)).child(picture(skin, preview)))
            .child(row().key("name-cell").h(15.0).px(6.0).center().radius(7.5).fill(tinted(on, aqua::CHOSEN)).child(name));
    }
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
        .child(text(look.name()).key("name").font(if on { skin.font(10.5, 600.0) } else { skin.font(10.5, 400.0) }).color(if on { skin.text } else { skin.dim }).a11y_hidden());
    match skin.theme {
        Theme::Classic => made.border(1.0, Color::BLACK),
        _ if on => made.border(1.5, skin.accent),
        _ => made.border(1.0, skin.hairline),
    }
}
