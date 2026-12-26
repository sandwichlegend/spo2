//! The desktop window: a page in each theme's frame.

use rune::{Cx, El, ScrollSpec, Titlebar, col, el};

use super::skin::Skin;
use super::{Page, Ui, aqua, aqua_pages, general, instrument, menu, menu_bar, pages, platinum, platinum_pages, recorder, servers, welcome};

pub const SIZE: (f32, f32) = (920.0, 660.0);
pub const MIN_SIZE: (f32, f32) = (760.0, 480.0);
/// The band the window's own controls sit in. Classic draws a title bar of its own height.
pub const BAR: f32 = 54.0;

pub fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    let skin = Skin { active: cx.window_focused(), ..ui.skin(cx) };
    ui.size.set(cx.window_size());
    let framed = skin.framed();
    cx.focus_ring(2.0, 1.0, skin.accent);
    // A frame of our own has its own buttons, so the traffic lights go.
    let bar = Titlebar::new(if skin.classic_look() { platinum::TITLE } else { BAR }).controls(!framed);
    cx.set_titlebar(if framed { bar } else { bar.traffic_lights(instrument::LIGHTS, (BAR - 14.0) / 2.0) });
    // Until the first questions are answered they are all there is.
    if ui.config.save_history.is_none() {
        let page = scroller("Welcome", 0.0).child(welcome::page(ui, &skin, cx.system_dark(), cx.accent()));
        let inside = |page: El| col().key("welcome-page").child(page.pt(if skin.aqua_look() { 4.0 } else { 28.0 }));
        return if skin.aqua_look() {
            aqua::window(&skin, aqua_pages::title(&skin, "Welcome"), inside(page))
        } else if framed {
            platinum::window(ui, &skin, "SpO2", inside(page))
        } else {
            col().key("window").w_full().h_full().fill(skin.window).child(el().key("bar").w_full().h(BAR).window_drag()).child(page)
        };
    }
    if skin.aqua_look() {
        let page = match ui.page {
            Page::Overview => aqua_pages::overview(ui, &skin, cx),
            Page::General => aqua_pages::page(aqua_pages::general(ui, &skin)),
            Page::Servers => aqua_pages::page(servers::page(ui, &skin)),
            Page::MenuBar => aqua_pages::page(menu_bar::page(ui, &skin)),
            Page::Recorder => match ui.source() {
                Some(frame) => aqua_pages::page(recorder::page(ui, &skin, frame)),
                None => aqua_pages::overview(ui, &skin, cx),
            },
            page => match (ui.source(), ui.shown()) {
                (Some(frame), Some(s)) => aqua_pages::page(pages::metric(ui, &skin, page, frame, s)),
                _ => aqua_pages::overview(ui, &skin, cx),
            },
        };
        let page = col().key("page-cell").pr(if aqua::bar_room(ui, ui.page.name()) > 0.0 { aqua::BAR_AIR[1] } else { 0.0 }).child(aqua::scrolled(ui, ui.page.name(), page));
        return menu::over(ui, &skin, aqua::window(&skin, aqua_pages::header(ui, &skin, cx), page));
    }
    if framed {
        let page = match ui.page {
            Page::Overview => platinum_pages::overview(ui, &skin, cx),
            Page::General => general::page(ui, &skin, cx.system_dark(), cx.accent()),
            Page::Servers => servers::page(ui, &skin),
            Page::MenuBar => menu_bar::page(ui, &skin),
            Page::Recorder => match ui.source() {
                Some(frame) => recorder::page(ui, &skin, frame),
                None => platinum_pages::overview(ui, &skin, cx),
            },
            page => match (ui.source(), ui.shown()) {
                (Some(frame), Some(s)) => pages::metric(ui, &skin, page, frame, s),
                _ => platinum_pages::overview(ui, &skin, cx),
            },
        };
        let page = scroller(ui.page.name(), platinum_pages::EDGE).pt(platinum_pages::TOP).child(page);
        return menu::over(ui, &skin, platinum::window(ui, &skin, "SpO2", col().key("content").child(platinum_pages::header(ui, &skin, cx)).child(page)));
    }
    let content = match ui.page {
        Page::Overview => scroller("Overview", 0.0).child(instrument::overview(ui, &skin, cx)),
        Page::General => scroller("General", 16.0).pt(4.0).child(general::page(ui, &skin, cx.system_dark(), cx.accent())),
        Page::Servers => scroller("Servers", 16.0).pt(4.0).child(servers::page(ui, &skin)),
        Page::MenuBar => scroller("Menu Bar", 16.0).pt(4.0).child(menu_bar::page(ui, &skin)),
        Page::Recorder => {
            let body = if ui.viewed.is_some() && ui.source().is_none() {
                let fill_h = (cx.window_size().1 - 74.0).max(380.0);
                instrument::offline_display(ui, &skin, false, fill_h)
            } else {
                ui.source().map_or_else(|| pages::waiting(&skin), |f| recorder::page(ui, &skin, f))
            };
            scroller("Recorder", 16.0).pt(4.0).child(body)
        }
        page => {
            let body = if ui.viewed.is_some() && ui.source().is_none() {
                let fill_h = (cx.window_size().1 - 74.0).max(380.0);
                instrument::offline_display(ui, &skin, false, fill_h)
            } else if let (Some(frame), Some(s)) = (ui.source(), ui.shown()) {
                pages::metric(ui, &skin, page, frame, s)
            } else {
                pages::waiting(&skin)
            };
            scroller(page.name(), 16.0).child(body)
        }
    };
    col()
        .key("window")
        .w_full()
        .h_full()
        .fill(skin.window)
        .child(instrument::header(ui, &skin, cx))
        .child(content)
}

/// Where a page goes. Each keeps its own scroll position.
fn scroller(key: &'static str, edge: f32) -> El {
    col().key(key).w_full().grow(1.0).flex_basis(0.0).min_h(0.0).min_w(0.0).scroll(ScrollSpec::default()).px(edge).pb(edge)
}

/// The pages this Mac has something to say on, in order.
pub fn pages(ui: &Ui) -> Vec<Page> {
    let present = |p: &Page| ui.frame.as_ref().map_or(*p != Page::Battery, |f| p.present(f.now()));
    Page::ALL.into_iter().filter(present).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};

    use rune::{Env, Key, KeyEvent, Runtime};

    use super::*;
    use crate::config::{Config, Look, MarkerShow, Metric, Theme};
    use crate::fleet::{FleetSnapshot, ServerSnapshot, ServerState};
    use crate::monitor::Command;
    use crate::server_list::{Marker, MarkerColor, MarkerIcon, ServerEntry};
    use crate::ssh::{HostKey, System, Trouble};

    const MEMORY: &str = "components-item-Memory 0/inner/component";

    fn settings() -> (Runtime<Ui>, Receiver<Command>) {
        let (commands, inbox) = channel();
        let mut ui = Ui::new(Config { save_history: Some(false), ..Config::default() }, commands, |_, _| {});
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

    /// Turning saved history off deletes it, so a click beside the words must not.
    #[test]
    fn a_click_past_an_aqua_checkbox_leaves_it() {
        let config = Config { theme: crate::config::Theme::Aqua, save_history: Some(true), ..Config::default() };
        let mut ui = Ui::new(config, channel().0, |_, _| {});
        ui.receive(crate::sample_frame());
        ui.go(Page::General);
        let mut rt = Runtime::new(ui, view, SIZE, Env::new(true, 2.0));
        settle(&mut rt);
        let [x, y, w, h] = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("Save history on this Mac")).unwrap().rect;
        for (x, saves) in [(x + w + 30.0, true), (x + w / 2.0, false)] {
            rt.pointer_move(x, y + h / 2.0);
            rt.pointer_down(x, y + h / 2.0);
            rt.pointer_up(x, y + h / 2.0);
            settle(&mut rt);
            assert_eq!(rt.state.config.save_history, Some(saves));
        }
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
        let mut ui = Ui::new(Config { save_history: Some(true), ..Config::default() }, commands, |_, _| {});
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
        let mut ui = Ui::new(Config { save_history: Some(true), ..Config::default() }, commands, |_, _| {});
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

    /// A window on the page, tall enough to click all of it.
    fn window(config: Config, page: Page) -> (Runtime<Ui>, Receiver<Command>) {
        let (commands, inbox) = channel();
        let mut ui = Ui::new(Config { save_history: Some(false), ..config }, commands, |_, _| {});
        ui.receive(crate::sample_frame());
        ui.go(page);
        let mut rt = Runtime::new(ui, view, (920.0, 960.0), Env::new(true, 2.0));
        settle(&mut rt);
        (rt, inbox)
    }

    fn last_saved(inbox: &Receiver<Command>) -> Config {
        let Some(Command::Configure { after, .. }) = inbox.try_iter().last() else { panic!("nothing was sent to save") };
        after
    }

    #[test]
    fn servers_page_adds_configures_trusts_installs_and_removes_servers() {
        let (mut rt, inbox) = window(Config::default(), Page::Servers);
        assert!(matches!(inbox.try_recv(), Ok(Command::RefreshSuggestions)));
        let hear = |rt: &mut Runtime<Ui>, fleet: FleetSnapshot| {
            rt.update(move |ui, _| ui.receive_fleet(Arc::new(fleet)));
            settle(rt);
        };
        hear(&mut rt, FleetSnapshot { suggestions: vec!["prod".into()], ..FleetSnapshot::default() });
        click(&mut rt, "add-server-section/suggestions-list/suggest-prod");
        assert!(matches!(inbox.try_recv(), Ok(Command::Configure { after, .. }) if after.servers == [ServerEntry::new("prod")]));
        assert!(matches!(inbox.try_recv(), Ok(Command::TestServer(name)) if name == "prod"));

        click(&mut rt, "server-prod/marker-editor/icon-row/icons/Cloud");
        click(&mut rt, "server-prod/marker-editor/color-row/colors/Orange");
        click(&mut rt, "server-prod/hide-offline-row/hide-when-offline");
        let marker = Marker { label: "prod".into(), icon: MarkerIcon::Cloud, color: Some(MarkerColor::Orange) };
        assert_eq!(last_saved(&inbox).servers, [ServerEntry { name: "prod".into(), marker, hide_when_offline: true }]);

        let down = |trouble| {
            let server = ServerSnapshot { state: ServerState::Down(trouble), ..ServerSnapshot::default() };
            FleetSnapshot { servers: BTreeMap::from([("prod".into(), server)]), ..FleetSnapshot::default() }
        };
        let fingerprint = "256 SHA256:abc123 [10.0.0.5]:22 (ED25519)".into();
        hear(&mut rt, down(Trouble::Untrusted(HostKey { fingerprint, lines: Vec::new(), known_hosts: "/tmp/kh".into() })));
        click(&mut rt, "server-prod/trust-prompt/trust-actions/trust-button");
        assert!(matches!(inbox.try_recv(), Ok(Command::TrustServer(name)) if name == "prod"));

        hear(&mut rt, down(Trouble::MissingSpo2(System { os: "Linux".into(), arch: "x86_64".into() })));
        click(&mut rt, "server-prod/install-prompt/linux-history-row/linux-history");
        click(&mut rt, "server-prod/install-prompt/install-actions/install-button");
        assert!(matches!(inbox.try_recv(), Ok(Command::InstallServer { name, enable_history: true }) if name == "prod"));

        click(&mut rt, "server-prod/top/actions/remove");
        assert!(last_saved(&inbox).servers.is_empty());
    }

    #[test]
    fn menu_bar_adds_remote_item_and_toggles_marker_parts() {
        let mut prod = ServerEntry::new("prod");
        prod.marker.color = Some(MarkerColor::Blue);
        let (mut rt, inbox) = window(Config { servers: vec![prod], ..Config::default() }, Page::MenuBar);

        click(&mut rt, "adding/add-server-target/target-prod");
        click(&mut rt, "adding/add/CPU");
        let added = last_saved(&inbox).items.pop().unwrap();
        assert_eq!((added.server.as_deref(), added.marker), (Some("prod"), MarkerShow::ALL));

        click(&mut rt, "inspector/marker-parts/marker-label/marker-label-sw");
        click(&mut rt, "inspector/marker-parts/marker-color/marker-color-sw");
        let changed = last_saved(&inbox).items.pop().unwrap();
        assert_eq!(changed.marker, MarkerShow { icon: true, ..MarkerShow::default() });
    }

    #[test]
    fn a_label_changed_elsewhere_reaches_its_field_unless_the_user_is_typing() {
        let mut ui = Ui::new(Config { servers: vec![ServerEntry::new("box")], ..Config::default() }, channel().0, |_, _| {});
        // What the field holds once clicked, if it isn't the label.
        let renamed = |ui: &mut Ui, label: &str| {
            let mut config = ui.config.clone();
            config.servers[0].marker.label = label.into();
            ui.configure(config);
            ui.label_edits.get("box").map(|edit| edit.text.clone())
        };
        ui.label_edits.insert("box".into(), rune::TextEdit::new("box"));
        assert_eq!(renamed(&mut ui, "web"), None);
        ui.label_edits.insert("box".into(), rune::TextEdit::new("half typ"));
        assert_eq!(renamed(&mut ui, "db").as_deref(), Some("half typ"));
    }

    #[test]
    fn escape_in_server_input_blurs_without_leaving_page_and_overview_follows_lead() {
        let (mut rt, _) = window(Config::default(), Page::Servers);
        rt.on_key = Some(crate::on_window_key);
        // Focus the "Add a server" field and type into it.
        click(&mut rt, "add-server-section/entry/box/server-input");
        rt.key(KeyEvent { key: Key::Text("prod".into()), mods: rune::Mods::default() });
        settle(&mut rt);
        assert!(rt.state.typing());
        assert_eq!(rt.state.server_draft.text, "prod");

        // First Escape leaves the field without throwing the user back to the overview.
        rt.key(KeyEvent { key: Key::Escape, mods: rune::Mods::default() });
        settle(&mut rt);
        assert_eq!(rt.state.page, Page::Servers);
        assert!(!rt.state.typing());

        // Returning to the overview when Memory leads restores memory sorting.
        rt.state.set_lead(crate::ui::Channel::Memory);
        rt.state.go(Page::Cpu);
        assert!(!rt.state.by_memory);
        rt.state.go(Page::Overview);
        assert!(rt.state.by_memory);

        // Escape outside a text field returns to the overview.
        rt.state.go(Page::Servers);
        settle(&mut rt);
        rt.key(KeyEvent { key: Key::Escape, mods: rune::Mods::default() });
        settle(&mut rt);
        assert_eq!(rt.state.page, Page::Overview);
    }

    #[test]
    fn memory_page_setting_shows_in_every_theme_and_each_view_toggles_its_face() {
        use crate::config::MemoryView;

        let (mut rt, inbox) = window(Config::default(), Page::General);
        assert!(rt.find("general/theme/memory-view").is_some());
        click(&mut rt, "general/theme/memory-view/memory-views/Display map");
        assert_eq!(last_saved(&inbox).memory_view, MemoryView::DisplayMap);

        click(&mut rt, "general/theme/themes/Classic");
        click(&mut rt, "general/theme/memory-view/memory-views/Color blocks");
        assert_eq!(last_saved(&inbox).memory_view, MemoryView::ColorBlocks);

        // Aqua's is a pop-up button, whose menu opens with the view it shows picked out.
        let (mut rt, inbox) = window(Config { theme: Theme::Aqua, memory_view: MemoryView::DisplayMap, ..Config::default() }, Page::General);
        click(&mut rt, "memory-view");
        rt.key(KeyEvent { key: Key::Down, mods: rune::Mods::default() });
        rt.key(KeyEvent { key: Key::Enter, mods: rune::Mods::default() });
        settle(&mut rt);
        assert_eq!(last_saved(&inbox).memory_view, MemoryView::ALL[1]);

        // Welcome never shows the Memory page choice.
        let mut welcome_ui = Ui::new(Config { save_history: None, ..Config::default() }, channel().0, |_, _| {});
        welcome_ui.receive(crate::sample_frame());
        let mut welcome_rt = Runtime::new(welcome_ui, view, SIZE, Env::new(true, 2.0));
        settle(&mut welcome_rt);
        assert!(welcome_rt.find("welcome/theme/memory-view").is_none());

        // Test all three views and their alternate faces on a snapshot with memory data.
        let snap = crate::engine::Snapshot {
            memory_total: 32 << 30,
            memory_used: 18 << 30,
            memory_app: 11 << 30,
            memory_wired: 4 << 30,
            memory_compressed: 3 << 30,
            memory_cached: 9 << 30,
            swap_used: 512 << 20,
            memory_pressure: 2,
            task_memory: 14 << 30,
            top_memory: vec![crate::engine::Task {
                pid: 42,
                cpu: 25.0,
                memory: 4 << 30,
                disk_read: 0.0,
                disk_write: 0.0,
                net_down: 0.0,
                net_up: 0.0,
                name: "Xcode".into(),
            }],
            ..crate::engine::Snapshot::default()
        };
        let frame = Arc::new(crate::frame::Frame::new(
            std::collections::VecDeque::from([Arc::new(snap)]),
            crate::recorder::Record::default(),
            Arc::default(),
            None,
        ));
        let mut ui = Ui::new(Config { save_history: Some(false), memory_view: MemoryView::DisplayMap, ..Config::default() }, channel().0, |_, _| {});
        ui.receive(frame);
        ui.go(Page::Memory);
        let mut rt = Runtime::new(ui, view, (920.0, 960.0), Env::new(true, 2.0));
        settle(&mut rt);

        // View A: Map -> Graph
        assert!(rt.find("Memory/screen/display-map").is_some());
        click(&mut rt, "Memory/screen/metric-headline/right/a-controls/view-switch/graph");
        assert!(rt.state.memory_alt);
        assert!(rt.find("Memory/screen/display-map").is_none());

        // Changing memory_view resets memory_alt. View B: All memory -> Open processes
        rt.update(|ui, _| ui.configure(Config { memory_view: MemoryView::ColorBlocks, ..ui.config.clone() }));
        settle(&mut rt);
        assert!(!rt.state.memory_alt);
        assert!(rt.find("Memory/details/color-blocks/swap-slot").is_some());
        click(&mut rt, "Memory/details/head/zoom-toggle");
        assert!(rt.state.memory_alt);
        assert!(rt.find("Memory/details/color-blocks/swap-slot").is_none());

        // View C: Map -> List, and go() resets memory_alt.
        rt.update(|ui, _| ui.configure(Config { memory_view: MemoryView::ProcessTiles, ..ui.config.clone() }));
        settle(&mut rt);
        assert!(!rt.state.memory_alt);
        assert!(rt.find("Memory/biggest-processes/map-wrap/process-tiles/tile-42").is_some());
        click(&mut rt, "Memory/biggest-processes/head/proc-mode/list");
        assert!(rt.state.memory_alt);
        assert!(rt.find("Memory/biggest-processes/processes").is_some());

        rt.update(|ui, _| ui.go(Page::Memory));
        assert!(!rt.state.memory_alt);
    }

    #[test]
    fn memory_pressure_switch_updates_config_graphs_and_falls_back_when_absent() {
        Theme::ALL.into_iter().for_each(switches_memory_and_pressure);
    }

    fn switches_memory_and_pressure(theme: Theme) {
        use std::time::SystemTime;

        use crate::config::{MemoryGraph, MemoryView};
        use crate::history::{Minute, minute_of};

        let now = minute_of(SystemTime::now());
        let snap = |pct, level| crate::engine::Snapshot {
            memory_total: 32 << 30,
            memory_used: 18 << 30,
            memory_app: 11 << 30,
            memory_wired: 4 << 30,
            memory_compressed: 3 << 30,
            memory_cached: 9 << 30,
            memory_pressure: level,
            memory_pressure_percent: pct,
            ..crate::engine::Snapshot::default()
        };
        let day = vec![
            Minute { at: now - 120, memory: Some(55.0), pressure: Some(40.0), pressure_level: Some(1), ..Minute::default() },
            Minute { at: now - 60, memory: Some(60.0), pressure: Some(72.0), pressure_level: Some(2), ..Minute::default() },
        ];
        let frame = Arc::new(crate::frame::Frame::new(
            std::collections::VecDeque::from([Arc::new(snap(45.0, 1)), Arc::new(snap(51.0, 1))]),
            crate::recorder::Record::default(),
            Arc::new(day),
            None,
        ));

        let (commands, inbox) = channel();
        let mut ui = Ui::new(
            Config { theme, save_history: Some(true), memory_view: MemoryView::ProcessTiles, ..Config::default() },
            commands,
            |_, _| {},
        );
        ui.receive(frame);
        ui.go(Page::Memory);
        let mut rt = Runtime::new(ui, view, (920.0, 1100.0), Env::new(true, 2.0));
        settle(&mut rt);

        let has_text = |rt: &Runtime<Ui>, needle: &str| rt.elements().iter().any(|e| e.text.as_deref() == Some(needle));
        let has_label = |rt: &Runtime<Ui>, needle: &str| {
            rt.elements().iter().any(|e| e.label.as_deref().is_some_and(|l| l.contains(needle)))
        };

        // Default is Pressure: meter shows numeric pressure, 24h title and live scope show Pressure.
        assert_eq!(rt.state.config.memory_graph, MemoryGraph::Pressure);
        assert!(has_text(&rt, "Pressure 51%"));
        assert!(has_text(&rt, "Memory pressure, last 24 hours"));
        assert!(has_label(&rt, "Pressure over the last"));

        // Clicking Memory in Process tiles updates config and both graphs.
        click(&mut rt, "view-switch/memory");
        assert_eq!(last_saved(&inbox).memory_graph, MemoryGraph::Memory);
        assert!(has_text(&rt, "Memory used, last 24 hours"));
        assert!(has_label(&rt, "Memory over the last"));

        // Color blocks has the same Pressure | Memory switch.
        rt.update(|ui, _| ui.configure(Config { memory_view: MemoryView::ColorBlocks, ..ui.config.clone() }));
        settle(&mut rt);
        click(&mut rt, "view-switch/pressure");
        assert_eq!(last_saved(&inbox).memory_graph, MemoryGraph::Pressure);
        assert!(has_text(&rt, "Memory pressure, last 24 hours"));

        // Display map has Map | Pressure | Memory; Pressure and Memory set memory_alt and config.
        rt.update(|ui, _| ui.configure(Config { memory_view: MemoryView::DisplayMap, ..ui.config.clone() }));
        settle(&mut rt);
        assert!(rt.find("display-map").is_some());
        click(&mut rt, "view-switch/memory");
        assert!(rt.state.memory_alt);
        assert_eq!(last_saved(&inbox).memory_graph, MemoryGraph::Memory);
        assert!(rt.find("display-map").is_none());
        assert!(has_text(&rt, "Memory used, last 24 hours"));
        assert!(has_label(&rt, "Memory over the last"));

        click(&mut rt, "view-switch/pressure");
        assert!(rt.state.memory_alt);
        assert_eq!(last_saved(&inbox).memory_graph, MemoryGraph::Pressure);
        assert!(has_text(&rt, "Memory pressure, last 24 hours"));
        assert!(has_label(&rt, "Pressure over the last"));

        click(&mut rt, "view-switch/map");
        assert!(!rt.state.memory_alt);
        assert!(rt.find("display-map").is_some());

        // First day after update: live has pressure percent, saved history lacks it -> normal empty state.
        let old_day = vec![Minute { at: now - 60, memory: Some(55.0), ..Minute::default() }];
        let partial = Arc::new(crate::frame::Frame::new(
            std::collections::VecDeque::from([Arc::new(snap(51.0, 1))]),
            crate::recorder::Record::default(),
            Arc::new(old_day),
            None,
        ));
        rt.update(move |ui, _| ui.receive(partial));
        settle(&mut rt);
        assert!(has_text(&rt, "Memory pressure, last 24 hours"));
        assert!(has_text(&rt, "Nothing recorded yet"));

        // Source without numeric pressure hides Pressure from the switch and falls back to Memory.
        let no_pressure = Arc::new(crate::frame::Frame::new(
            std::collections::VecDeque::from([Arc::new(snap(f32::NAN, 1))]),
            crate::recorder::Record::default(),
            Arc::default(),
            None,
        ));
        rt.update(move |ui, _| {
            ui.receive(no_pressure);
            ui.configure(Config { memory_view: MemoryView::ProcessTiles, memory_graph: MemoryGraph::Pressure, ..ui.config.clone() });
        });
        settle(&mut rt);
        assert!(rt.find("view-switch").is_none());
        assert!(has_text(&rt, "Pressure"));
        assert!(has_text(&rt, "Memory used, last 24 hours"));
        assert!(has_label(&rt, "Memory over the last"));

        rt.update(|ui, _| ui.configure(Config { memory_view: MemoryView::DisplayMap, ..ui.config.clone() }));
        settle(&mut rt);
        assert!(rt.find("view-switch/graph").is_some());
        assert!(rt.find("view-switch/pressure").is_none());
    }

    #[test]
    fn a_drawn_menu_opens_picks_and_closes() {
        for theme in [Theme::Aqua, Theme::Classic] {
            let (mut rt, _) = window(Config { theme, ..Config::default() }, Page::Overview);
            rt.on_key = Some(crate::on_window_key);
            click(&mut rt, "settings");
            assert!(rt.find("menu/item0").is_some(), "{theme:?}");
            rt.key(KeyEvent { key: Key::Escape, mods: rune::Mods::default() });
            settle(&mut rt);
            assert!(rt.find("menu/item0").is_none(), "{theme:?}");

            click(&mut rt, "settings");
            rt.pointer_down(300.0, 940.0);
            rt.pointer_up(300.0, 940.0);
            settle(&mut rt);
            assert!(rt.find("menu/item0").is_none(), "{theme:?}");
            assert_eq!(rt.state.page, Page::Overview);

            click(&mut rt, "settings");
            rt.window_focus(false);
            settle(&mut rt);
            assert!(rt.find("menu/item0").is_none(), "{theme:?}");

            // A shortcut can leave the page whose control let the menu down.
            click(&mut rt, "settings");
            rt.key(KeyEvent { key: Key::Command('2'), mods: rune::Mods::default() });
            settle(&mut rt);
            assert_ne!(rt.state.page, Page::Overview);
            assert!(rt.find("menu/item0").is_none(), "{theme:?}");

            click(&mut rt, "settings");
            click(&mut rt, "menu/item1");
            assert!(rt.find("menu/item0").is_none(), "{theme:?}");
            assert_eq!(rt.state.page, crate::ui::readout::APP_PAGES[1]);
        }
    }

    #[test]
    fn added_server_pages_show_day_charts_incidents_connections_and_history_off_guidance() {
        use std::collections::VecDeque;
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        use crate::connections::Connection;
        use crate::engine::Snapshot;
        use crate::frame::Frame;
        use crate::history::{Minute, minute_of};
        use crate::recorder::{Incident, Record, Trouble as RecTrouble};

        let now = minute_of(SystemTime::now());
        let hour = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 3600 * 3600;
        let snap = Snapshot {
            cpu_usage: 42.0,
            memory_total: 32 << 30,
            memory_used: 16 << 30,
            memory_pressure: 1,
            ..Snapshot::default()
        };
        let day = vec![Minute { at: now - 60, cpu: Some(65.0), busiest: Some("postgres".into()), ..Minute::default() }];
        let record = Record {
            incidents: vec![Incident {
                trouble: RecTrouble::Cpu,
                began: SystemTime::now() - Duration::from_secs(120),
                secs: 30.0,
                peak: 95.0,
                culprit: Some("postgres".into()),
                ongoing: false,
            }],
            ..Record::default()
        };
        let conns = vec![Connection {
            at: hour,
            app: "Safari".into(),
            remote: "192.0.2.10".into(),
            port: 443,
            protocol: "tcp".into(),
            count: 2,
            down: 50_000,
            up: 4_000,
            first: hour + 10,
            last: hour + 60,
        }];
        let with_history = ServerSnapshot {
            state: ServerState::Online,
            frame: Some(Arc::new(Frame::new(
                VecDeque::from([Arc::new(snap.clone())]),
                record,
                Arc::new(day),
                Some(Arc::new(conns)),
            ))),
            interval_secs: 5,
            saves_history: Some(true),
            history_hours: 72,
            os: Some("linux".into()),
            ..ServerSnapshot::default()
        };
        let without_history = ServerSnapshot {
            state: ServerState::Online,
            frame: Some(Arc::new(Frame::new(
                VecDeque::from([Arc::new(snap)]),
                Record::default(),
                Arc::default(),
                None,
            ))),
            interval_secs: 5,
            saves_history: Some(false),
            history_hours: 24,
            os: Some("linux".into()),
            ..ServerSnapshot::default()
        };

        for theme in Theme::ALL {
            let config = Config {
                theme,
                save_history: Some(true),
                interval_secs: 2,
                history_hours: 24,
                servers: vec![ServerEntry::new("prod"), ServerEntry::new("bare")],
                ..Config::default()
            };
            let mut ui = Ui::new(config, channel().0, |_, _| {});
            ui.receive(crate::sample_frame());
            ui.receive_fleet(Arc::new(FleetSnapshot {
                servers: BTreeMap::from([("prod".into(), with_history.clone()), ("bare".into(), without_history.clone())]),
                suggestions: Vec::new(),
            }));
            ui.view(Some("prod".into()));
            ui.go(Page::Cpu);
            let mut rt = Runtime::new(ui, view, (920.0, 960.0), Env::new(true, 2.0));
            settle(&mut rt);

            let has_text = |rt: &Runtime<Ui>, needle: &str| {
                rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains(needle)))
            };
            // Uses server's own interval_secs (5s) and history_hours (3 days), not Mac's (2s / 24h).
            assert!(has_text(&rt, "5 s / sample"), "{theme:?}");
            assert!(has_text(&rt, "Last 3 days"), "{theme:?}");
            assert!(rt.find("day").is_some(), "{theme:?}");

            // Network page shows server's Apps connections.
            rt.update(|ui, _| ui.go(Page::Network));
            settle(&mut rt);
            assert!(rt.find("app-Safari").is_some(), "{theme:?}");

            // Recorder page shows server's incidents.
            rt.update(|ui, _| ui.go(Page::Recorder));
            settle(&mut rt);
            assert!(has_text(&rt, "Incidents on prod"), "{theme:?}");
            assert!(has_text(&rt, "postgres"), "{theme:?}");

            // Server with history off tells how to turn it on.
            rt.update(|ui, _| {
                ui.view(Some("bare".into()));
                ui.go(Page::Cpu);
            });
            settle(&mut rt);
            assert!(has_text(&rt, "spo2 history on"), "{theme:?}");
        }
    }
}
