//! The desktop window: a list of pages beside the one that is open, in each theme's frame.

use rune::{Color, Cx, El, Key, KeyEvent, ScrollSpec, SystemMaterial, Titlebar, Tx, col, el, row, text};

use super::parts::{Mark, mark, pill};
use super::skin::{Skin, hex};
use super::{Page, Ui, aqua, aqua_pages, general, icons, menu_bar, pages, platinum, recorder, servers, welcome};
use crate::frame::duration;

pub const SIZE: (f32, f32) = (920.0, 660.0);
pub const MIN_SIZE: (f32, f32) = (760.0, 480.0);
/// The band the window's own controls sit in. Classic draws a title bar of its own height.
pub const BAR: f32 = 52.0;
const SIDEBAR: f32 = 212.0;

pub fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    let skin = Skin { active: cx.window_focused(), ..ui.skin(cx) };
    ui.size.set(cx.window_size());
    let framed = skin.framed();
    cx.focus_ring(2.0, 1.0, skin.accent);
    // A frame of our own has its own buttons, so the traffic lights go.
    cx.set_titlebar(Titlebar::new(if framed { platinum::TITLE } else { BAR }).controls(!framed));
    // Until the first questions are answered they are all there is.
    if ui.config.save_history.is_none() {
        let page = scroller("Welcome", 0.0).child(welcome::page(ui, &skin, cx.system_dark(), cx.accent()));
        let inside = |page: El| col().key("welcome-page").child(page.pt(28.0));
        return if skin.aqua_look() {
            aqua::window(ui, &skin, "Welcome", None, String::new(), inside(page))
        } else if framed {
            platinum::window(ui, &skin, "SpO2", inside(page))
        } else {
            made_of(ui, &skin, cx, col().key("window").fill(skin.window).child(el().key("bar").w_full().h(BAR).window_drag()).child(page))
        };
    }
    if skin.aqua_look() {
        let (title, page) = match (ui.page, ui.shown()) {
            (Page::Overview, Some(s)) => ("SpO2", aqua_pages::overview(ui, &skin, s)),
            (page, s) => {
                let made = match (page, &ui.frame, s) {
                    (Page::General, ..) => aqua_pages::general(ui, &skin),
                    (Page::Servers, ..) => servers::page(ui, &skin),
                    (Page::MenuBar, ..) => menu_bar::page(ui, &skin),
                    (Page::Recorder, Some(frame), _) => recorder::page(ui, &skin, frame),
                    (page, Some(frame), Some(s)) => pages::metric(ui, &skin, page, frame, s),
                    _ => pages::waiting(&skin),
                };
                let inside = col().key("page").w_full().px(7.0).pt(4.0).pb(10.0).child(made);
                (page.name(), col().key("page-cell").child(aqua::scrolled(ui, page.name(), true, inside)))
            }
        };
        return aqua::window(ui, &skin, title, Some(source_list(ui, &skin)), aqua_pages::status(ui), page);
    }
    let page = match (ui.page, &ui.frame, ui.shown()) {
        (Page::General, ..) => general::page(ui, &skin, cx.system_dark(), cx.accent()),
        (Page::Servers, ..) => servers::page(ui, &skin),
        (Page::MenuBar, ..) => menu_bar::page(ui, &skin),
        (_, Some(frame), Some(s)) => match ui.page {
            Page::Recorder => recorder::page(ui, &skin, frame),
            Page::Overview => pages::overview(ui, &skin, s),
            page => pages::metric(ui, &skin, page, frame, s),
        },
        _ => pages::waiting(&skin),
    };
    if framed {
        let body = row()
            .key("body")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(classic_list(ui, &skin))
            .child(scroller(ui.page.name(), 12.0).pt(7.0).child(page));
        return platinum::window(ui, &skin, "SpO2", col().key("content").child(info_line(ui, &skin)).child(body));
    }
    let main = col()
        .key("main")
        .h_full()
        .grow(1.0)
        .flex_basis(0.0)
        .min_w(0.0)
        .fill(skin.window)
        .child(header(ui, &skin))
        .child(scroller(ui.page.name(), 20.0).pt(4.0).child(page));
    made_of(ui, &skin, cx, row().key("window").child(sidebar(ui, &skin)).child(main))
}

/// The whole window, on what the theme makes it of. The macOS theme's sidebar is a material of its own, so nothing goes behind it.
fn made_of(ui: &Ui, skin: &Skin, cx: &Cx<Ui>, inside: El) -> El {
    let inside = inside.w_full().h_full();
    match skin.plastic {
        Some(plastic) => plastic.behind(inside, 0.0, ui.load(), cx.system_reduced_transparency()),
        None => inside,
    }
}

/// Where a page goes. Each keeps its own scroll position.
fn scroller(key: &'static str, edge: f32) -> El {
    col().key(key).w_full().grow(1.0).flex_basis(0.0).min_h(0.0).min_w(0.0).scroll(ScrollSpec::default()).px(edge).pb(edge)
}

/// The pages in their groups, those this Mac has something to say about.
fn groups(ui: &Ui) -> [(&'static str, Vec<Page>); 4] {
    let present = |p: &Page| ui.frame.as_ref().map_or(*p != Page::Battery, |f| p.present(f.now()));
    [
        ("", vec![Page::Overview]),
        ("Monitors", Page::METRICS.into_iter().filter(present).collect()),
        ("Tools", vec![Page::Recorder, Page::Servers]),
        ("Settings", vec![Page::MenuBar, Page::General]),
    ]
}

/// The pages on offer, in order.
pub fn pages(ui: &Ui) -> Vec<Page> { groups(ui).into_iter().flat_map(|(_, pages)| pages).collect() }

/// The list of pages, whichever theme draws it. The arrows walk it, as they do a Finder list.
fn list(key: &'static str) -> El { walked(col().key(key)) }

/// Lets the arrow keys walk the pages listed in `el`.
fn walked(el: El) -> El {
    el.role("tablist").label("Pages").on_key(|ui: &mut Ui, event: &KeyEvent, _: &mut Tx| {
        let all = pages(ui);
        let at = all.iter().position(|&p| p == ui.page).unwrap_or(0);
        let to = match event.key {
            Key::Up | Key::Left => at.saturating_sub(1),
            Key::Down | Key::Right => (at + 1).min(all.len() - 1),
            _ => return false,
        };
        ui.go(all[to]);
        true
    })
}

fn entry(ui: &Ui, page: Page) -> El {
    row()
        .key(page.name())
        .role("tab")
        .label(page.name())
        .checked(ui.page == page)
        .focusable(true)
        .w_full()
        .center_y()
        .on_press(move |ui: &mut Ui, _: &mut Tx| ui.go(page))
}

/// What a page's row says at its end.
fn reading(ui: &Ui, page: Page) -> String { ui.shown().map_or(String::new(), |s| pages::glance(page, s).0) }

/// Aqua's pages: a picture and a name each down a white pane, as the Finder listed places.
fn source_list(ui: &Ui, skin: &Skin) -> El {
    let [tall, picture] = aqua::SOURCE;
    let live = skin.active;
    let mut all = list("source-list").w_full();
    for (at, (_, group)) in groups(ui).into_iter().enumerate() {
        if at > 0 {
            all = all.child(aqua::source_line(format!("line{at}")));
        }
        for page in group {
            let on = ui.page == page;
            all = all.child(
                entry(ui, page)
                    .h(tall)
                    .pl(6.0)
                    .pr(8.0)
                    .gap(6.0)
                    .shape_with(move |size, _| if on { aqua::chosen_source(rune::Shape::new(), size, live) } else { rune::Shape::new() })
                    .child(aqua::icon(page, picture))
                    .child(text(page.name()).key("name").truncate().font(skin.font(13.0, 400.0)).color(if on { Color::WHITE } else { Color::BLACK }).a11y_hidden()),
            );
        }
    }
    aqua::list_box(col().key("source").w(132.0).h_full().child(all))
}

fn sidebar(ui: &Ui, skin: &Skin) -> El {
    let accent = if skin.active { skin.accent } else { skin.dim };
    let mut all = list("sidebar-list").w_full().px(10.0);
    for (title, group) in groups(ui) {
        if !title.is_empty() {
            all = all.child(text(title).key(format!("{title}-label")).px(9.0).pt(14.0).pb(5.0).font(skin.font(11.0, 600.0)).color(skin.dim.alpha(skin.dim.a * 0.85)));
        }
        for page in group {
            let on = ui.page == page;
            all = all.child(
                entry(ui, page)
                    .h(30.0)
                    .pl(5.0)
                    .pr(9.0)
                    .gap(6.0)
                    .radius(8.0)
                    .fill(if on { skin.text.alpha(0.09) } else { Color::TRANSPARENT })
                    .child(icons::symbol(page.symbol(), 14.0, accent))
                    .child(text(page.name()).key("name").grow(1.0).font(skin.font(13.0, if on { 500.0 } else { 400.0 })).color(skin.text).a11y_hidden())
                    .child(text(reading(ui, page)).key("reading").font(skin.font(12.0, 400.0)).color(skin.dim).a11y_hidden()),
            );
        }
    }
    let side = col().key("sidebar").w(SIDEBAR).h_full();
    let side = if skin.plastic.is_some() {
        side.fill(Color::BLACK.alpha(0.07))
    } else {
        // The fill stands in for the material where there is no desktop behind, as in a snapshot.
        side.fill(if skin.dark { hex(0x2a2a2d) } else { hex(0xeceef2) }).system_material(SystemMaterial::Sidebar)
    };
    side
        .border_sides([0.0, 0.5, 0.0, 0.0], skin.hairline)
        .child(el().key("drag").w_full().h(BAR).window_drag())
        .child(all.scroll(ScrollSpec::default()).grow(1.0).min_h(0.0).pb(10.0))
}

/// The page's name, a line about it, and what is going on now.
fn header(ui: &Ui, skin: &Skin) -> El {
    let ink = if skin.active { skin.text } else { skin.dim };
    let mut bar = row().key("header").w_full().h(BAR).center_y().gap(10.0).pl(20.0).pr(16.0).window_drag();
    let mut words = col().key("words").grow(1.0).flex_basis(0.0).min_w(0.0);
    words = words.child(text(ui.page.name()).key("title").font(skin.font(15.0, 700.0).lh(18.0)).color(ink));
    let Some(frame) = &ui.frame else { return bar.child(words) };
    let trouble = !pages::verdict(frame).0;
    let about = pages::about(ui, ui.page, frame).join(" · ");
    let color = if trouble && ui.page == Page::Overview && skin.plastic.is_none() { skin.bad } else { skin.dim };
    bar = bar.child(words.child(text(about).key("about").truncate().font(skin.font(11.0, 400.0).lh(14.0)).color(color)));
    // Pages with no readings of the moment have no moment to show.
    let timeless = matches!(ui.page, Page::Recorder | Page::Servers | Page::MenuBar | Page::General);
    let moment = (!timeless).then(|| moment(ui, skin));
    if let Some(run) = &frame.record.run {
        let stop = pill(skin, "measure", mark(Mark::Dot, skin.bad), format!("Stop · {}", duration(run.secs)));
        return bar.children(moment).child(stop.role("button").label("Stop measuring").focusable(true).on_press(|ui: &mut Ui, _: &mut Tx| ui.measure(false)));
    }
    let start = pill(skin, "measure", mark(Mark::Dot, skin.bad), "Measure".into());
    bar.children(moment).child(start.role("button").label("Start measuring a run").focusable(true).on_press(|ui: &mut Ui, _: &mut Tx| ui.measure(true)))
}

/// Whether the readings are live or from a moment ago. Its box never changes size.
fn moment(ui: &Ui, skin: &Skin) -> El {
    let (sign, words) = match ui.ago_secs() {
        Some(secs) => (mark(Mark::Rewind, skin.on_accent), format!("{} ago", duration(secs as f32))),
        None => (mark(Mark::Dot, skin.good), "Live".to_owned()),
    };
    let label = format!("Showing readings: {words}");
    let back = ui.ago_secs().is_some();
    let made = pill(&Skin { text: if back { skin.on_accent } else { skin.text }, ..*skin }, "moment", sign, words).w(106.0).role("status").label(label);
    if back { made.fill(skin.accent) } else { made }
}

/// The line under Classic's title bar, as the Finder's windows had.
fn info_line(ui: &Ui, skin: &Skin) -> El {
    let mut line = row()
        .key("info")
        .w_full()
        .h(22.0)
        .center()
        .gap(22.0);
    line = line.border_sides([0.0, 0.0, 1.0, 0.0], Color::BLACK);
    let Some(frame) = &ui.frame else { return line };
    let mut words = pages::about(ui, ui.page, frame);
    if ui.page == Page::Overview {
        words.push(format!("{} available", crate::frame::storage(frame.now().disk_free)));
    }
    if let Some(run) = &frame.record.run {
        words.push(format!("Measuring run {}: {}", run.number, duration(run.secs)));
    }
    if let Some(secs) = ui.ago_secs() {
        words = vec![format!("Showing {} ago", duration(secs as f32))];
    }
    for (i, words) in words.into_iter().enumerate() {
        line = line.child(text(words).key(format!("words{i}")).truncate().font(skin.body()).color(skin.text));
    }
    line
}

fn classic_list(ui: &Ui, skin: &Skin) -> El {
    let mut all = list("list").w_full().h_full().padding(1.0);
    for (i, (_, group)) in groups(ui).into_iter().enumerate() {
        if i > 0 {
            all = all.child(row().key(format!("rule{i}")).w_full().h(9.0).px(4.0).center_y().child(el().key("line").w_full().h(1.0).fill(hex(0xaaaaaa))));
        }
        for page in group {
            let on = ui.page == page;
            // A list in a window that isn't in use keeps its choice, greyed.
            let (face, ink) = match (on, skin.active) {
                (true, true) => (skin.accent, Color::WHITE),
                (true, false) => (hex(0xcccccc), skin.text),
                _ => (Color::TRANSPARENT, skin.text),
            };
            all = all.child(
                entry(ui, page)
                    .h(24.0)
                    .pl(5.0)
                    .pr(7.0)
                    .gap(7.0)
                    .fill(face)
                    .child(icons::art(page, 16.0))
                    .child(text(page.name()).key("name").grow(1.0).font(skin.body()).color(ink).a11y_hidden())
                    .child(text(reading(ui, page)).key("reading").font(skin.body()).color(ink).a11y_hidden()),
            );
        }
    }
    el().key("list-cell").w(190.0).h_full().pl(12.0).py(12.0).child(platinum::sunken(el().key("list-well").w_full().h_full().child(all)))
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
        let Some(Command::Configure { after: config, .. }) = inbox.try_iter().last() else { panic!("nothing was sent to save") };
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

    #[test]
    fn network_apps_expand_collapse_and_switch_period() {
        use std::sync::Arc;
        use std::time::{SystemTime, UNIX_EPOCH};

        use crate::connections::{Connection, Period};
        use crate::frame::Frame;

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let hour = now / 3600 * 3600;
        let rows = vec![
            Connection {
                at: hour,
                app: "Safari".into(),
                remote: "17.253.144.10".into(),
                port: 443,
                protocol: "tcp".into(),
                count: 2,
                down: 50_000,
                up: 4_000,
                first: hour + 10,
                last: hour + 60,
            },
        ];

        // Older server (connections: None) omits the Apps section.
        let (commands, _) = channel();
        let mut ui = Ui::new(Config { save_history: Some(true), ..Config::default() }, commands, |_| {});
        let older = Arc::new(Frame::new(
            std::collections::VecDeque::from([Arc::new(crate::engine::Snapshot::default())]),
            crate::recorder::Record::default(),
            Arc::default(),
            None,
        ));
        ui.receive(older);
        ui.go(Page::Network);
        let mut rt = Runtime::new(ui, view, (920.0, 900.0), Env::new(true, 2.0));
        settle(&mut rt);
        assert!(rt.find("apps").is_none());

        // Newer server shows Apps; clicking an app opens and closes its servers, and clicking a period asks the server.
        let (commands, inbox) = channel();
        let mut ui = Ui::new(Config { save_history: Some(true), ..Config::default() }, commands, |_| {});
        let frame = Arc::new(Frame::new(
            std::collections::VecDeque::from([Arc::new(crate::engine::Snapshot::default())]),
            crate::recorder::Record::default(),
            Arc::default(),
            Some(Arc::new(rows)),
        ));
        ui.receive(frame);
        ui.go(Page::Network);
        assert!(matches!(inbox.try_recv(), Ok(Command::Connections(Some(Period::Day)))));
        let mut rt = Runtime::new(ui, view, (920.0, 900.0), Env::new(true, 2.0));
        settle(&mut rt);

        assert!(rt.find("apps/list/app-Safari").is_some());
        assert!(rt.find("apps/list/app-Safari-servers").is_none());

        click(&mut rt, "apps/list/app-Safari");
        assert!(rt.find("apps/list/app-Safari-servers/srv0").is_some());

        click(&mut rt, "apps/list/app-Safari");
        assert!(rt.find("apps/list/app-Safari-servers").is_none());

        click(&mut rt, "apps/head/period/1–2 hours");
        assert!(matches!(inbox.try_recv(), Ok(Command::Connections(Some(Period::Hour)))));
    }

    #[test]
    fn servers_page_adds_configures_trusts_installs_and_removes_servers() {
        use std::collections::BTreeMap;
        use std::path::PathBuf;
        use std::sync::Arc;

        use crate::config::{MarkerColor, MarkerIcon};
        use crate::fleet::{FleetSnapshot, ServerSnapshot, ServerState};

        let (commands, inbox) = channel();
        let mut ui = Ui::new(Config { save_history: Some(true), ..Config::default() }, commands, |_| {});
        ui.receive(crate::sample_frame());
        ui.receive_fleet(Arc::new(FleetSnapshot {
            servers: BTreeMap::new(),
            suggestions: vec!["prod".into()],
        }));
        ui.go(Page::Servers);
        assert!(matches!(inbox.try_recv(), Ok(Command::RefreshSuggestions)));

        let mut rt = Runtime::new(ui, view, (920.0, 960.0), Env::new(true, 2.0));
        settle(&mut rt);

        click(&mut rt, "add-server-section/suggestions-list/suggest-prod");
        let mut saw_cfg = false;
        let mut saw_test = false;
        for cmd in inbox.try_iter() {
            match cmd {
                Command::Configure { after: c, .. } => {
                    assert_eq!(c.servers.len(), 1);
                    assert_eq!(c.servers[0].name, "prod");
                    assert_eq!(c.servers[0].marker.label, "prod");
                    saw_cfg = true;
                }
                Command::TestServer(n) if n == "prod" => saw_test = true,
                _ => {}
            }
        }
        assert!(saw_cfg && saw_test);

        click(&mut rt, "server-prod/marker-editor/icon-row/icons/Cloud");
        click(&mut rt, "server-prod/marker-editor/color-row/colors/Orange");
        click(&mut rt, "server-prod/hide-offline-row/hide-when-offline");
        let Some(Command::Configure { after: cfg, .. }) = inbox.try_iter().last() else { panic!("expected configure") };
        assert_eq!(cfg.servers[0].marker.icon, MarkerIcon::Cloud);
        assert_eq!(cfg.servers[0].marker.color, Some(MarkerColor::Orange));
        assert!(cfg.servers[0].hide_when_offline);

        rt.update(|ui, _| {
            ui.receive_fleet(Arc::new(FleetSnapshot {
                servers: BTreeMap::from([(
                    "prod".into(),
                    ServerSnapshot {
                        state: ServerState::Untrusted {
                            fingerprint: "256 SHA256:abc123 [10.0.0.5]:22 (ED25519)".into(),
                            key_lines: vec!["10.0.0.5 ssh-ed25519 AAAA".into()],
                            known_hosts: PathBuf::from("/tmp/kh"),
                        },
                        frame: None,
                        power_step: None,
                        note: None,
                    },
                )]),
                suggestions: Vec::new(),
            }));
        });
        settle(&mut rt);
        click(&mut rt, "server-prod/trust-prompt/trust-actions/trust-button");
        assert!(matches!(inbox.try_recv(), Ok(Command::TrustServer(n)) if n == "prod"));

        rt.update(|ui, _| {
            ui.receive_fleet(Arc::new(FleetSnapshot {
                servers: BTreeMap::from([(
                    "prod".into(),
                    ServerSnapshot {
                        state: ServerState::MissingSpo2 { os: "Linux".into(), arch: "x86_64".into() },
                        frame: None,
                        power_step: None,
                        note: None,
                    },
                )]),
                suggestions: Vec::new(),
            }));
        });
        settle(&mut rt);
        click(&mut rt, "server-prod/install-prompt/linux-history-row/linux-history");
        click(&mut rt, "server-prod/install-prompt/install-actions/install-button");
        assert!(matches!(
            inbox.try_recv(),
            Ok(Command::InstallServer { name, enable_history: true }) if name == "prod"
        ));

        click(&mut rt, "server-prod/top/actions/remove");
        let Some(Command::Configure { after: cfg, .. }) = inbox.try_iter().last() else { panic!("expected configure") };
        assert!(cfg.servers.is_empty());
    }

    #[test]
    fn menu_bar_adds_remote_item_and_toggles_marker_parts() {
        use crate::config::{MarkerColor, ServerConfig};

        let (commands, inbox) = channel();
        let mut prod = ServerConfig::new("prod");
        prod.marker.color = Some(MarkerColor::Blue);
        let config = Config { save_history: Some(false), servers: vec![prod], ..Config::default() };
        let mut ui = Ui::new(config, commands, |_| {});
        ui.receive(crate::sample_frame());
        ui.go(Page::MenuBar);
        let mut rt = Runtime::new(ui, view, (920.0, 820.0), Env::new(true, 2.0));
        settle(&mut rt);

        click(&mut rt, "adding/add-server-target/target-prod");
        click(&mut rt, "adding/add/CPU");
        let Some(Command::Configure { after: cfg, .. }) = inbox.try_iter().last() else { panic!("expected configure") };
        let added = cfg.items.last().unwrap();
        assert_eq!(added.server.as_deref(), Some("prod"));
        assert!(added.marker.icon && added.marker.label && added.marker.color);

        click(&mut rt, "inspector/marker-parts/marker-label/marker-label-sw");
        click(&mut rt, "inspector/marker-parts/marker-color/marker-color-sw");
        let Some(Command::Configure { after: cfg, .. }) = inbox.try_iter().last() else { panic!("expected configure") };
        let updated = cfg.items.last().unwrap();
        assert!(updated.marker.icon && !updated.marker.label && !updated.marker.color);
    }
    #[test]
    fn a_label_changed_elsewhere_reaches_its_field_unless_the_user_is_typing() {
        use crate::config::ServerConfig;

        let mut ui = Ui::new(Config { servers: vec![ServerConfig::new("box")], ..Config::default() }, channel().0, |_| {});
        let renamed = |ui: &mut Ui, label: &str| {
            let mut config = ui.config.clone();
            config.servers[0].marker.label = label.into();
            ui.configure(config);
            ui.label_edits["box"].text.to_string()
        };
        assert_eq!(renamed(&mut ui, "web"), "web");
        ui.label_edits.insert("box".into(), rune::TextEdit::new("half typ"));
        assert_eq!(renamed(&mut ui, "db"), "half typ");
    }
}
