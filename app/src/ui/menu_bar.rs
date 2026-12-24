//! The Menu bar page: the components in order, their servers and markers, and the looks of the picked one.

use rune::{Color, El, LineCap, PopupItem, PopupMenu, Shape, Tx, col, el, row, text};
use rune_kit::{Kit, SortableItem, SortableList};

use super::parts::{button, choice, choices, note, section, toggle};
use super::skin::{Skin, hex};
use super::{Preview, Ui, aqua, aqua_pages};
use crate::config::{Item, Look, MarkerShow, Metric, Theme};
use crate::strip;

/// The room a row keeps for its quiet switch, whichever theme draws it.
const QUIET: f32 = 46.0;

pub fn page(ui: &Ui, skin: &Skin) -> El {
    let half = |key: &'static str, share: f32, inside: El| {
        col().key(key).grow(share).flex_basis(0.0).min_w(0.0).gap(skin.gap()).child(inside)
    };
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
                .child(
                    half("components-half", 0.92, components(ui, skin))
                        .min_w(258.0)
                        .children((!skin.aqua_look()).then(|| adding(ui, skin))),
                )
                .children(ui.config.items.get(ui.picked).map(|item| half("looks-half", 1.0, looks(ui, skin, item)))),
        )
}

fn picture(skin: &Skin, preview: &Preview) -> El { inked(preview, skin.text) }

fn inked(preview: &Preview, ink: Color) -> El {
    let (pixels, tint) = preview.pixels_for(ink);
    let base = el().key("picture").size(preview.size.0, preview.size.1).pixels(&pixels).a11y_hidden();
    match tint {
        Some(color) => base.pixels_tint(color),
        None => base,
    }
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

fn server_label(ui: &Ui, server: Option<&str>) -> String {
    match server {
        None => "This Mac".to_owned(),
        Some(name) => ui
            .config
            .server(name)
            .map(|s| s.marker.label.clone())
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| name.to_owned()),
    }
}

/// The components as the menu bar draws them, grouped by server behind each server's marker.
fn preview(ui: &Ui, skin: &Skin) -> El {
    let mut strip_el = row()
        .key("strip")
        .h(34.0)
        .px(10.0)
        .center_y()
        .gap(1.0)
        .radius(skin.corner().min(9.0))
        .fill(skin.track);
    if skin.framed() {
        strip_el = strip_el
            .fill(Color::WHITE)
            .border(1.0, if skin.classic_look() { Color::BLACK } else { skin.hairline });
    }
    let aqua = skin.aqua_look();
    if aqua {
        strip_el = row()
            .key("strip")
            .w_full()
            .h(26.0)
            .px(8.0)
            .center_y()
            .justify_end()
            .shape_with(|size, _| aqua::menu_bar(size));
    }
    for (gi, indices) in strip::group_items(&ui.config, ui.config.items.iter().enumerate()).into_iter().enumerate() {
        if gi > 0 {
            strip_el = strip_el.child(el().key(format!("grp-gap-{gi}")).w(5.0));
        }
        for at in indices {
            let Some((item, preview)) = ui.config.items.get(at).zip(ui.bar_previews.get(at)) else { continue };
            let target = item
                .server
                .as_deref()
                .map_or_else(String::new, |s| format!(" on {s}"));
            strip_el = strip_el.child(
                row()
                    .key(format!("item{at}"))
                    .role("button")
                    .label(format!("Pick {}{target}", item.metric.name()))
                    .focusable(true)
                    .h(26.0)
                    .px(4.0)
                    .center()
                    .radius(if aqua { 0.0 } else { skin.corner().min(5.0) })
                    .fill(picked(skin, at == ui.picked))
                    .hover(skin.hover)
                    .on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at))
                    .child(
                        inked(preview, if aqua && at == ui.picked { Color::WHITE } else { skin.text })
                            .opacity(if item.quiet { 0.35 } else { 1.0 }),
                    ),
            );
        }
    }
    let words = "Drawn by the menu bar's own code, from live readings. A server's items sit together behind its marker, and faint items are quiet.";
    if aqua {
        return aqua_pages::titled(
            skin,
            "preview",
            "Your menu bar",
            vec![
                strip_el,
                note(skin, "help", "A faint item is quiet: it stays out of the menu bar until it has something to say."),
            ],
        );
    }
    section(
        skin,
        "preview",
        "Menu bar",
        String::new(),
        vec![row().key("bar").w_full().center().child(strip_el), note(skin, "help", words)],
    )
}

fn components(ui: &Ui, skin: &Skin) -> El {
    let mut kit = Kit::neutral(skin.dark);
    kit.c.bg_accent = skin.accent;
    kit.c.border_focus = skin.accent;
    let rows = ui.config.items.iter().enumerate().map(|(at, item)| component(ui, skin, at, item));
    let list = SortableList::new("components")
        .label("Menu bar components")
        .gap(0.0)
        .items(rows)
        .state(&ui.order, |ui: &mut Ui| &mut ui.order)
        .on_move(|ui: &mut Ui, moved| {
            let to = moved.to_index.min(ui.config.items.len().saturating_sub(1));
            ui.picked = to;
            ui.edit(|config| {
                let item = config.items.remove(moved.from_index);
                config.items.insert(to, item);
            });
        })
        .build(&kit);
    if skin.aqua_look() {
        let heads = row()
            .key("columns")
            .w_full()
            .child(aqua::head(skin, "Item", false).grow(1.0))
            .child(aqua::head(skin, "Quiet", false).w(QUIET + 12.0));
        let room = (ui.config.items.len() as f32 + 1.0).max(8.0) * COMPONENT;
        let rows = col()
            .key("rows")
            .w_full()
            .h(room)
            .child(list)
            .shape_with(|size, _| aqua::striped(Shape::new(), size, COMPONENT, 0.0, &[QUIET + 12.0]));
        let buttons = row()
            .key("buttons")
            .w_full()
            .center_y()
            .child(add_button(ui))
            .child(remove_button(ui))
            .child(el().key("space").w(10.0))
            .child(note(skin, "drag", "Drag items to put them in order."));
        return aqua_pages::titled(
            skin,
            "list",
            "Items",
            vec![
                col()
                    .key("list-box")
                    .w_full()
                    .child(aqua::list_box(col().key("table").w_full().child(heads).child(rows)))
                    .child(buttons.pt(6.0)),
            ],
        );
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

fn component(ui: &Ui, skin: &Skin, at: usize, item: &Item) -> SortableItem {
    let (name, on, is_quiet) = (item.metric.name(), at == ui.picked, item.quiet);
    let display_name = match &item.server {
        Some(srv) => format!("{name} · {}", server_label(ui, Some(srv))),
        None => name.to_owned(),
    };
    let quiet = match item.metric.quiet_until() {
        Some(until) => toggle(
            skin,
            "quiet",
            &format!("Quiet: hide {display_name} until {until}"),
            is_quiet,
            move |ui: &mut Ui, _: &mut Tx| {
                ui.edit(|config| config.items[at].quiet = !is_quiet);
            },
        )
        .help(format!("Hidden until {until}")),
        None => text("–").key("quiet").font(skin.body()).color(skin.dim).help("Always shown"),
    };
    let nth = ui.config.items[..at]
        .iter()
        .filter(|i| i.metric == item.metric && i.server == item.server)
        .count();
    let row_key = match &item.server {
        Some(srv) => format!("{name} {srv} {nth}"),
        None => format!("{name} {nth}"),
    };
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
            .child(
                text(display_name.clone())
                    .key("name")
                    .font(skin.body())
                    .color(ink)
                    .grow(1.0)
                    .flex_basis(0.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .children(ui.items.get(at).map(|p| inked(p, ink).opacity(if item.quiet { 0.35 } else { 1.0 })))
            .child(row().key("quiet-cell").w(QUIET + 12.0).center().child(quiet));
        return SortableItem::new(row_key, display_name, body)
            .selected(on)
            .on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at));
    }
    let ink = skin.dim;
    let remove = el()
        .key("remove")
        .role("button")
        .label(format!("Remove {display_name}"))
        .focusable(true)
        .size(22.0, 22.0)
        .radius(skin.corner().min(6.0))
        .hover(skin.hover)
        .shape(
            Shape::new()
                .line([7.0, 7.0], [15.0, 15.0], 1.5, LineCap::Round, ink)
                .line([15.0, 7.0], [7.0, 15.0], 1.5, LineCap::Round, ink),
        )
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
        .child(
            text(display_name.clone())
                .key("name")
                .font(if on { skin.strong() } else { skin.body() })
                .color(skin.text)
                .grow(1.0)
                .flex_basis(0.0)
                .min_w(0.0)
                .truncate(),
        )
        .children(ui.items.get(at).map(|p| picture(skin, p).opacity(if item.quiet { 0.35 } else { 1.0 })))
        .child(row().key("quiet-cell").w(QUIET).center().child(quiet))
        .child(remove);
    SortableItem::new(row_key, display_name, body)
        .selected(on)
        .on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at))
}

/// A row of Aqua's list of components.
const COMPONENT: f32 = 28.0;

fn add_button(ui: &Ui) -> El {
    let there: Vec<Metric> = Metric::ALL
        .into_iter()
        .filter(|m| ui.add_target.is_some() || ui.frame.as_ref().is_none_or(|f| m.present(f.now())))
        .collect();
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
    if any {
        made.on_press(move |ui: &mut Ui, _: &mut Tx| ui.edit(|config| _ = config.items.remove(at)))
    } else {
        made.opacity(0.5)
    }
}

fn add(ui: &mut Ui, metric: Metric) {
    let server = ui.add_target.clone();
    let item = Item::for_server(metric, metric.looks()[0], server);
    let mut placed = 0;
    ui.edit(|config| {
        placed = config.insert_item(item);
    });
    ui.pick(placed);
}

fn adding(ui: &Ui, skin: &Skin) -> El {
    let mut body = Vec::new();
    if !ui.config.servers.is_empty() {
        let mut picker = choices(skin, "add-server-target", "Server for new component")
            .flex_wrap()
            .child(choice(skin, "This Mac", "This Mac", ui.add_target.is_none(), |ui: &mut Ui, _: &mut Tx| {
                ui.add_target = None;
            }));
        for srv in &ui.config.servers {
            let name = srv.name.clone();
            let on = ui.add_target.as_deref() == Some(name.as_str());
            picker = picker.child(choice(
                skin,
                format!("target-{name}"),
                &srv.marker.label,
                on,
                move |ui: &mut Ui, _: &mut Tx| {
                    ui.add_target = Some(name.clone());
                },
            ));
        }
        body.push(picker);
    }
    let mut all = row().key("add").w_full().flex_wrap().gap(6.0);
    let remote = ui.add_target.is_some();
    let present = |m: &Metric| remote || ui.frame.as_ref().is_none_or(|f| m.present(f.now()));
    for metric in Metric::ALL.into_iter().filter(present) {
        all = all.child(button(skin, metric.name(), metric.name(), move |ui: &mut Ui, _: &mut Tx| add(ui, metric)));
    }
    body.push(all);
    section(skin, "adding", "Add a component", String::new(), body)
}

/// Every look the picked component can take, its server & marker-parts choices, and quiet status.
fn looks(ui: &Ui, skin: &Skin, item: &Item) -> El {
    let at = ui.picked;
    let mut body = Vec::new();

    if !ui.config.servers.is_empty() {
        let mut picker = choices(skin, "item-server", "Server")
            .flex_wrap()
            .child(choice(skin, "This Mac", "This Mac", item.server.is_none(), move |ui: &mut Ui, _: &mut Tx| {
                ui.edit(|c| {
                    if let Some(it) = c.items.get_mut(at) {
                        it.server = None;
                        it.marker = MarkerShow::none();
                    }
                });
            }));
        for srv in &ui.config.servers {
            let name = srv.name.clone();
            let on = item.server.as_deref() == Some(name.as_str());
            picker = picker.child(choice(
                skin,
                format!("srv-{name}"),
                &srv.marker.label,
                on,
                move |ui: &mut Ui, _: &mut Tx| {
                    ui.edit(|c| {
                        if let Some(it) = c.items.get_mut(at) {
                            let was_local = it.server.is_none();
                            it.server = Some(name.clone());
                            if was_local && it.marker.is_none() {
                                it.marker = MarkerShow::remote_default();
                            }
                        }
                    });
                },
            ));
        }
        body.push(
            row()
                .key("server-row")
                .w_full()
                .center_y()
                .gap(8.0)
                .child(text("Server").key("title").font(skin.body()).color(skin.dim))
                .child(picker),
        );

        let show = item.marker;
        let part_toggle = |key: &'static str, label: &'static str, on: bool, flip: fn(&mut MarkerShow)| {
            row()
                .key(key)
                .center_y()
                .gap(5.0)
                .child(toggle(skin, format!("{key}-sw"), &format!("Show marker {label}"), on, move |ui: &mut Ui, _: &mut Tx| {
                    ui.edit(|c| {
                        if let Some(it) = c.items.get_mut(at) {
                            flip(&mut it.marker);
                        }
                    });
                }))
                .child(text(label).key("words").font(skin.small()).color(skin.text))
        };
        let mut marker_controls = row()
            .key("marker-parts")
            .w_full()
            .center_y()
            .flex_wrap()
            .gap(10.0)
            .child(text("Marker").key("title").font(skin.body()).color(skin.dim))
            .child(part_toggle("marker-icon", "Icon", show.icon, |m| m.icon = !m.icon))
            .child(part_toggle("marker-label", "Label", show.label, |m| m.label = !m.label));
        if item.server.as_deref().and_then(|n| ui.config.server(n)).is_some_and(|s| s.marker.color.is_some()) {
            marker_controls =
                marker_controls.child(part_toggle("marker-color", "Color", show.color, |m| m.color = !m.color));
        }
        body.push(marker_controls);
    }

    let mut gallery = row().key("looks").role("radiogroup").label("Look").w_full().flex_wrap().gap(6.0);
    for (look, preview) in &ui.looks {
        gallery = gallery.child(swatch(skin, at, *look, *look == item.look, preview));
    }
    let aqua = skin.aqua_look();
    if aqua {
        gallery = aqua::list_box(gallery.gap(0.0));
    }
    body.push(gallery);

    if let Some(until) = item.metric.quiet_until() {
        let source_frame = match item.server.as_deref() {
            None => ui.frame.as_deref(),
            Some(name) => ui.fleet.online_frame(name),
        };
        let offline_note = match item.server.as_deref() {
            Some(name) if ui.config.server(name).is_some_and(|s| s.hide_when_offline) => " Hidden when offline.",
            Some(_) => " Also shown dimmed when offline.",
            None => "",
        };
        let showing = source_frame.is_some_and(|f| f.matters(item.metric));
        let words = match (item.quiet, source_frame.is_none(), showing) {
            (false, _, _) => format!("Always in the menu bar. Make it quiet to hide it until {until}."),
            (true, true, _) => format!("Quiet: hidden until {until}. Server is offline.{offline_note}"),
            (true, false, true) => format!("Quiet: hidden until {until}. It is showing now.{offline_note}"),
            (true, false, false) => format!("Quiet: hidden until {until}. It is hidden now.{offline_note}"),
        };
        body.push(note(skin, "quiet", &words));
    }
    let heading = match item.server.as_deref() {
        Some(name) => format!("{} · {}", item.metric.name(), server_label(ui, Some(name))),
        None => item.metric.name().to_owned(),
    };
    if aqua {
        return aqua_pages::titled(skin, "inspector", &format!("Show {heading} as"), body);
    }
    section(skin, "inspector", &heading, item.look.name(), body)
}

/// A look, drawn by the menu bar's own renderer from live readings.
fn swatch(skin: &Skin, at: usize, look: Look, on: bool, preview: &Preview) -> El {
    if skin.aqua_look() {
        let tinted = |yes: bool, color: u32| if yes { hex(color) } else { Color::TRANSPARENT };
        let name = text(look.name())
            .key("name")
            .font(skin.font(11.0, 400.0))
            .color(if on { Color::WHITE } else { Color::BLACK })
            .a11y_hidden();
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
            .child(
                row()
                    .key("picture-cell")
                    .h(32.0)
                    .px(6.0)
                    .center()
                    .radius(4.0)
                    .fill(tinted(on, 0xcfcfcf))
                    .child(picture(skin, preview)),
            )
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
        .child(
            text(look.name())
                .key("name")
                .font(if on { skin.font(10.5, 600.0) } else { skin.font(10.5, 400.0) })
                .color(if on { skin.text } else { skin.dim })
                .a11y_hidden(),
        );
    match skin.theme {
        Theme::Classic => made.border(1.0, Color::BLACK),
        _ if on => made.border(1.5, skin.accent),
        _ => made.border(1.0, skin.hairline),
    }
}
