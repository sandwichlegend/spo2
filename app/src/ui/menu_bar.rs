//! The Menu bar page: the components in order, and the server, marker and looks of the one that is picked.

use rune::{Color, El, LineCap, Shape, Tx, col, el, row, text};
use rune_kit::{Kit, SortableItem, SortableList};

use super::general::setting;
use super::parts::{button, choice, choices, note, section, toggle};
use super::skin::{Skin, hex};
use super::{Preview, Ui, aqua, aqua_pages, menu};
use crate::config::{Item, Look, MarkerShow, MemoryGraph, Metric, Naming, Theme};
use crate::server_list::MarkerColor;
use crate::strip;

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
                .children(ui.config.items.get(ui.picked).map(|item| half("looks-half", 1.0, looks(ui, skin, item)))),
        )
        .child(glance(ui, skin))
}

/// Which reading of memory the popover and the overview show.
fn glance(ui: &Ui, skin: &Skin) -> El {
    const SHOWS: [(MemoryGraph, &str); 2] = [(MemoryGraph::Memory, "Memory used"), (MemoryGraph::Pressure, "Pressure")];
    let set = |ui: &mut Ui, at: usize| ui.edit(|c| c.memory_glance = SHOWS[at].0);
    let on = SHOWS.iter().position(|(show, _)| *show == ui.config.memory_glance).unwrap_or(0);
    let control = if skin.aqua_look() {
        aqua::segments(skin, "glances", "Memory shows", &SHOWS.map(|(_, name)| name), on, move |ui, at, _| set(ui, at))
    } else {
        SHOWS.iter().enumerate().fold(choices(skin, "glances", "Memory shows"), |group, (at, (_, name))| {
            group.child(choice(skin, *name, name, at == on, move |ui: &mut Ui, _: &mut Tx| set(ui, at)))
        })
    };
    section(skin, "glance", "Popover and overview", String::new(), vec![setting(skin, "memory-glance", "Memory shows", control).min_h(24.0)])
}

fn picture(skin: &Skin, preview: &Preview) -> El { inked(preview, skin.text) }

/// The same, made smaller if it is too wide for a swatch.
fn swatch_picture(skin: &Skin, preview: &Preview) -> El {
    let (width, height) = preview.size;
    let scale = (84.0 / width).min(1.0);
    picture(skin, preview).size(width * scale, height * scale)
}

fn inked(preview: &Preview, ink: Color) -> El {
    el().key("picture").size(preview.size.0, preview.size.1).a11y_hidden().pixels(&preview.pixels).pixels_tint(ink)
}

/// What marks the picked component, in the row and in the preview: lavender in Classic, a tint of
/// the accent in macOS, and Aqua's blue under white. The row's weight says it too.
fn picked(skin: &Skin, on: bool) -> Color {
    match skin.theme {
        _ if !on => Color::TRANSPARENT,
        Theme::Classic => Color::srgb(0xccccff),
        Theme::Instrument => skin.accent.alpha(0.16),
        Theme::Aqua => hex(aqua::CHOSEN),
    }
}

/// The component's metric, and the server it is from.
fn title(ui: &Ui, item: &Item) -> String {
    let name = item.metric.name();
    ui.config.server_of(item).map_or_else(|| name.to_owned(), |server| format!("{name} · {}", server.marker.label))
}

/// This Mac and the added servers, one of which is chosen.
fn servers(ui: &Ui, skin: &Skin, key: &'static str, label: &str, chosen: &Option<String>, pick: fn(&mut Ui, Option<String>)) -> El {
    let mac = choice(skin, "This Mac", "This Mac", chosen.is_none(), move |ui: &mut Ui, _: &mut Tx| pick(ui, None));
    let added = ui.config.servers.iter().map(|server| {
        let name = Some(server.name.clone());
        choice(skin, format!("target-{}", server.name), &server.marker.label, name == *chosen, move |ui: &mut Ui, _: &mut Tx| {
            pick(ui, name.clone());
        })
    });
    choices(skin, key, label).flex_wrap().child(mac).children(added)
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
    let place = |at: usize, preview: &Preview, pill: Option<MarkerColor>, online: bool| {
        let item = ui.config.items.get(at)?;
        let on = at == ui.picked;
        let ink = match pill {
            Some(color) if online => { let [r, g, b] = color.ink(); Color::srgb_u8(r, g, b) }
            None if aqua && on => Color::WHITE,
            _ => skin.text,
        };
        let server = item.server.as_ref().map_or_else(String::new, |name| format!(" on {name}"));
        Some(
            row()
                .key(format!("item{at}"))
                .role("button")
                .label(format!("Pick {}{server}", item.metric.name()))
                .focusable(true)
                .h(if pill.is_some() { 20.0 } else { 26.0 })
                .px(4.0)
                .center()
                .radius(if pill.is_some() { 10.0 } else if aqua { 0.0 } else { skin.corner().min(5.0) })
                .fill(if on && pill.is_some() { ink.alpha(0.25) } else { picked(skin, on) })
                .hover(skin.hover)
                .on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at))
                .child(inked(preview, ink).opacity(if item.quiet { 0.35 } else { 1.0 })),
        )
    };
    // Each group starts with the item that leads it.
    for group in ui.bar.chunk_by(|_, next| !next.1) {
        let first = group[0].0;
        let Some(item) = ui.config.items.get(first) else { continue };
        if first != ui.bar[0].0 {
            strip = strip.child(el().key(format!("gap{first}")).w(5.0));
        }
        let pill = ui.config.pill(item);
        let online = ui.fleet.frame_for(item, ui.frame.as_deref()).is_some();
        let places = group.iter().filter_map(|(at, _, preview)| place(*at, preview, pill, online));
        strip = match pill {
            Some(color) => {
                let faint = if online { 1.0 } else { strip::OFFLINE };
                strip.child(row().key(format!("pill{first}")).h(20.0).px(3.0).center_y().gap(1.0).radius(10.0).fill(Color::srgb(color.hex()).alpha(faint)).children(places))
            }
            None => strip.children(places),
        };
    }
    let words = "Drawn by the menu bar's own code, from live readings. A server's items sit together behind its marker, on a pill if it has a color, and faint items are quiet.";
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
    let rows = ui.config.items.iter().enumerate().map(|(at, item)| component(ui, skin, at, item));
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

fn component(ui: &Ui, skin: &Skin, at: usize, item: &Item) -> SortableItem {
    let (name, on, is_quiet) = (title(ui, item), at == ui.picked, item.quiet);
    let quiet = match item.metric.quiet_until(item.threshold) {
        Some(until) => toggle(skin, "quiet", &format!("Quiet: hide {name} until {until}"), item.quiet, move |ui: &mut Ui, _: &mut Tx| {
            ui.edit(|config| config.items[at].quiet = !is_quiet);
            // Its threshold is with its looks.
            if !is_quiet {
                ui.pick(at);
            }
        })
        .help(format!("Hidden until {until}")),
        // A clock is never news, so it can't be quiet.
        None => text("–").key("quiet").font(skin.body()).color(skin.dim).help("Always shown"),
    };
    // Named by title and occurrence, so a row keeps its identity while others move around it.
    let nth = ui.config.items[..at].iter().filter(|i| title(ui, i) == name).count();
    let key = format!("{name} {nth}");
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
            .child(text(name.clone()).key("name").font(skin.body()).color(ink).grow(1.0).flex_basis(0.0).min_w(0.0).truncate())
            .children(ui.items.get(at).map(|p| inked(p, ink).opacity(if item.quiet { 0.35 } else { 1.0 })))
            .child(row().key("quiet-cell").w(QUIET + 12.0).center().child(quiet));
        return SortableItem::new(key, name, body).selected(on).on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at));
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
        .child(text(name.clone()).key("name").font(if on { skin.strong() } else { skin.body() }).color(skin.text).grow(1.0).flex_basis(0.0).min_w(0.0).truncate())
        .children(ui.items.get(at).map(|p| picture(skin, p).opacity(if item.quiet { 0.35 } else { 1.0 })))
        .child(row().key("quiet-cell").w(QUIET).center().child(quiet))
        .child(remove);
    SortableItem::new(key, name, body).selected(on).on_press(move |ui: &mut Ui, _: &mut Tx| ui.pick(at))
}

/// A row of Aqua's list of components.
const COMPONENT: f32 = 28.0;

/// Aqua's plus opens a menu of what there is to add, and its minus removes the picked one.
fn add_button(ui: &Ui) -> El {
    let there: Vec<Metric> = Metric::ALL.into_iter().filter(|m| on_offer(ui, m)).collect();
    aqua::square("add", "Add an item", true).on_press(move |ui: &mut Ui, tx: &mut Tx| {
        let there = there.clone();
        menu::open(ui, tx, "add", there.iter().map(|m| m.name().to_owned()).collect(), None, move |ui, at, _| add(ui, there[at]));
    })
}

fn remove_button(ui: &Ui) -> El {
    let (at, any) = (ui.picked, ui.picked < ui.config.items.len());
    let made = aqua::square("remove", "Remove the picked item", false).ml(-1.0);
    if any { made.on_press(move |ui: &mut Ui, _: &mut Tx| ui.edit(|config| _ = config.items.remove(at))) } else { made.opacity(0.5) }
}

/// What this Mac doesn't have, a server may.
fn on_offer(ui: &Ui, metric: &Metric) -> bool {
    ui.add_target.is_some() || ui.frame.as_ref().is_none_or(|f| metric.present(f.now()))
}

/// Adds it after the others of its server.
fn add(ui: &mut Ui, metric: Metric) {
    let (items, server) = (&ui.config.items, ui.add_target.clone());
    let at = items.iter().rposition(|i| i.server == server).map_or(items.len(), |last| last + 1);
    // Named as the one before it, so a bar of captions stays one.
    let naming = at.checked_sub(1).map_or_else(Naming::default, |before| items[before].naming);
    ui.edit(|config| config.items.insert(at, Item { naming, ..Item::new(metric, metric.looks()[0], server) }));
    ui.pick(at);
}

fn adding(ui: &Ui, skin: &Skin) -> El {
    let mut all = row().key("add").w_full().flex_wrap().gap(6.0);
    for metric in Metric::ALL.into_iter().filter(|m| on_offer(ui, m)) {
        all = all.child(button(skin, metric.name(), metric.name(), move |ui: &mut Ui, _: &mut Tx| add(ui, metric)));
    }
    let target = (!ui.config.servers.is_empty()).then(|| {
        servers(ui, skin, "add-server-target", "Server for new component", &ui.add_target, |ui, server| ui.add_target = server)
    });
    section(skin, "adding", "Add a component", String::new(), target.into_iter().chain([all]).collect())
}

/// Which server the picked component reads, and which parts of the server's marker it shows.
fn origin(ui: &Ui, skin: &Skin, item: &Item) -> [El; 2] {
    let name = |words: &'static str| text(words).key("title").font(skin.body()).color(skin.dim);
    let picker = servers(ui, skin, "item-server", "Server", &item.server, |ui, server| {
        let at = ui.picked;
        ui.edit(|config| {
            let item = &mut config.items[at];
            if server.is_none() {
                item.marker = MarkerShow::default();
            } else if item.server.is_none() && item.marker.is_none() {
                item.marker = MarkerShow::ALL;
            }
            item.server = server;
        });
    });
    let (at, mut shown) = (ui.picked, item.marker);
    let mut part = |key: &'static str, name: &'static str, of: fn(&mut MarkerShow) -> &mut bool| {
        let switch = toggle(skin, format!("{key}-sw"), &format!("Show marker {name}"), *of(&mut shown), move |ui: &mut Ui, _: &mut Tx| {
            ui.edit(|config| {
                let part = of(&mut config.items[at].marker);
                *part = !*part;
            });
        });
        row().key(key).center_y().gap(5.0).child(switch).child(text(name).key("words").font(skin.small()).color(skin.text))
    };
    let mut parts = vec![part("marker-icon", "Icon", |m| &mut m.icon), part("marker-label", "Label", |m| &mut m.label)];
    if ui.config.server_of(item).is_some_and(|s| s.marker.color.is_some()) {
        parts.push(part("marker-color", "Color", |m| &mut m.color));
    }
    [
        row().key("server-row").w_full().center_y().gap(8.0).child(name("Server")).child(picker),
        row().key("marker-parts").w_full().center_y().flex_wrap().gap(10.0).child(name("Marker")).children(parts),
    ]
}

/// What says which metric the picked component is.
fn naming(ui: &Ui, skin: &Skin, item: &Item) -> El {
    let at = ui.picked;
    let set = move |ui: &mut Ui, naming: Naming| ui.edit(|config| config.items[at].naming = naming);
    let control = if skin.aqua_look() {
        let on = Naming::ALL.iter().position(|n| *n == item.naming).unwrap_or(0);
        aqua::segments(skin, "namings", "Named by", &Naming::ALL.map(Naming::name), on, move |ui, to, _| set(ui, Naming::ALL[to]))
    } else {
        Naming::ALL.into_iter().fold(choices(skin, "namings", "Named by"), |group, naming| {
            group.child(choice(skin, naming.name(), naming.name(), naming == item.naming, move |ui: &mut Ui, _: &mut Tx| set(ui, naming)))
        })
    };
    let title = text("Named by").key("title").font(skin.body()).color(skin.dim);
    let naming = item.naming;
    let differs = ui.config.items.iter().any(|i| i.takes_naming() && i.naming != naming);
    let all = differs.then(|| {
        button(skin, "naming-all", "Use for all", move |ui: &mut Ui, _: &mut Tx| {
            ui.edit(|config| config.items.iter_mut().for_each(|i| i.naming = naming));
        })
    });
    row().key("naming").w_full().center_y().flex_wrap().gap(8.0).child(title).child(control).children(all)
}

/// The reading at which the picked component stops being quiet.
fn threshold(ui: &Ui, skin: &Skin, item: &Item) -> El {
    let (at, metric, limit) = (ui.picked, item.metric, item.threshold);
    let step = |key: &'static str, sign: &str, about: &str, up: bool| {
        let to = metric.step_limit(limit, up);
        button(skin, key, sign, move |ui: &mut Ui, _: &mut Tx| {
            if let Some(to) = to {
                ui.edit(|config| config.items[at].threshold = to);
            }
        })
        .label(about)
        .opacity(if to.is_some() { 1.0 } else { 0.5 })
    };
    let words = metric.limit_words(limit).unwrap_or_else(|| "macOS decides".to_owned());
    let title = if metric == Metric::Battery { "Show under" } else { "Show over" };
    row()
        .key("threshold")
        .w_full()
        .center_y()
        .gap(8.0)
        .child(text(title).key("title").font(skin.body()).color(skin.dim))
        .child(step("lower", "−", "Lower the threshold", false))
        .child(text(words).key("value").font(skin.strong()).color(skin.text))
        .child(step("raise", "+", "Raise the threshold", true))
        .children(limit.is_some().then(|| {
            button(skin, "usual", "Default", move |ui: &mut Ui, _: &mut Tx| ui.edit(|config| config.items[at].threshold = None))
        }))
}

/// Every look the picked component can take, and what quiet means for it.
fn looks(ui: &Ui, skin: &Skin, item: &Item) -> El {
    let at = ui.picked;
    let mut gallery = row().key("looks").role("radiogroup").label("Look").w_full().flex_wrap().gap(6.0);
    for (look, preview) in &ui.looks {
        gallery = gallery.child(swatch(skin, at, *look, *look == item.look, preview));
    }
    let aqua = skin.aqua_look();
    if aqua {
        gallery = aqua::list_box(gallery.gap(0.0));
    }
    let mut body = Vec::new();
    if !ui.config.servers.is_empty() || !item.marker.is_none() {
        body.extend(origin(ui, skin, item));
    }
    body.push(gallery);
    body.extend(item.takes_naming().then(|| naming(ui, skin, item)));
    if let Some(until) = item.metric.quiet_until(item.threshold) {
        let now = match ui.fleet.frame_for(item, ui.frame.as_deref()) {
            Some(frame) if frame.matters(item) => "It is showing now.",
            Some(_) => "It is hidden now.",
            None => "Server is offline.",
        };
        let offline = match ui.config.server_of(item) {
            Some(server) if server.hide_when_offline => " Hidden when offline.",
            Some(_) => " Also shown dimmed when offline.",
            None => "",
        };
        let words = if item.quiet {
            format!("Quiet: hidden until {until}. {now}{offline}")
        } else {
            format!("Always in the menu bar. Make it quiet to hide it until {until}.")
        };
        body.extend(item.quiet.then(|| threshold(ui, skin, item)));
        body.push(note(skin, "quiet", &words));
    }
    if aqua {
        return aqua_pages::titled(skin, "inspector", &format!("Show {} as", title(ui, item)), body);
    }
    section(skin, "inspector", &title(ui, item), item.look.name(), body)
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
            .child(row().key("picture-cell").h(32.0).px(6.0).center().radius(4.0).fill(tinted(on, 0xcfcfcf)).child(swatch_picture(skin, preview)))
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
        .child(swatch_picture(skin, preview))
        .child(text(look.name()).key("name").font(if on { skin.font(10.5, 600.0) } else { skin.font(10.5, 400.0) }).color(if on { skin.text } else { skin.dim }).a11y_hidden());
    match skin.theme {
        Theme::Classic => made.border(1.0, Color::BLACK),
        _ if on => made.border(1.5, skin.accent),
        _ => made.border(1.0, skin.hairline),
    }
}
