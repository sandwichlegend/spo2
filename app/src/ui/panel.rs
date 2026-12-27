//! The popover under the menu bar: everything at a glance, with nothing to scroll.

use rune::{Color, Cx, El, SystemMaterial, el};

use super::skin::{Skin, hex};
use super::{Ui, aqua_pages, instrument, menu, platinum_pages};
use crate::config::Theme;

const WIDTH: f32 = 332.0;
/// Clear space at its sides and foot, for its shadow to fall on.
pub const ROOM: f32 = 32.0;
/// The whole width, with that space.
pub const OUTER: f32 = WIDTH + 2.0 * ROOM;
pub fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    let skin = ui.skin(cx).floating();
    // Aqua's hangs from the menu bar as a menu does. The others float a little under it.
    let gap = if skin.aqua_look() { 0.0 } else { 6.0 };
    // Only the popover itself takes clicks. The space round it lets them through.
    menu::over(ui, &skin, el().key("room").w_full().px(ROOM).pt(gap).pb(ROOM).child(surface(ui, &skin, cx).hit()))
}

fn surface(ui: &Ui, skin: &Skin, cx: &mut Cx<Ui>) -> El {
    cx.focus_ring(2.0, 1.0, skin.accent);
    if skin.theme == Theme::Instrument {
        return instrument::popover(ui, skin)
            .radius(18.0)
            .continuous_corners()
            .clip_rounded(18.0)
            .fill(if skin.dark { hex(0x28282b) } else { hex(0xf2f2f4) })
            .border(0.7, if skin.dark { Color::WHITE.alpha(0.11) } else { Color::BLACK.alpha(0.11) })
            .system_material(SystemMaterial::Popover);
    }
    if skin.aqua_look() {
        return aqua_pages::popover(ui, skin, WIDTH);
    }
    platinum_pages::popover(ui, skin, WIDTH)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Arc;
    use std::sync::mpsc::channel;

    use rune::{Env, Runtime};

    use super::*;
    use crate::config::{Config, MemoryGraph};
    use crate::fleet::{FleetSnapshot, ServerSnapshot, ServerState};
    use crate::frame::Frame;
    use crate::monitor::{Command, Surface};
    use crate::recorder::Record;
    use crate::server_list::{Marker, MarkerColor, MarkerIcon, ServerEntry};
    use crate::ssh::Trouble;
    use crate::engine::Snapshot;
    use crate::ui::{Channel, Page};

    thread_local! {
        static OPENED_WITH: RefCell<Option<(Page, Option<String>)>> = const { RefCell::new(None) };
    }

        #[test]
    fn one_display_popover_switches_server_swaps_channel_and_opens_page() {
        Theme::ALL.into_iter().for_each(switches_swaps_and_opens);
    }

    fn switches_swaps_and_opens(theme: Theme) {
        let (commands, inbox) = channel();
        let prod = ServerEntry {
            marker: Marker { label: "prod".into(), icon: MarkerIcon::Server, color: Some(MarkerColor::Orange) },
            ..ServerEntry::new("prod-linux")
        };
        let stg = ServerEntry {
            marker: Marker { label: "stg".into(), icon: MarkerIcon::Cloud, color: Some(MarkerColor::Purple) },
            ..ServerEntry::new("staging")
        };
        let config = Config { theme, servers: vec![prod, stg], ..Config::default() };
        let mut ui = Ui::new(config, commands, |page, viewed| OPENED_WITH.with_borrow_mut(|slot| *slot = Some((page, viewed))))
            .for_surface(Surface::Popover);
        ui.receive(crate::sample_frame());
        let prod_snap = Snapshot {
            cpu_usage: 64.0,
            cpu_temp: 71.0,
            memory_used: 41 << 30,
            memory_total: 64 << 30,
            load: [6.8, 6.2, 5.9],
            uptime_secs: 43 * 86400,
            ..Snapshot::default()
        };
        let prod_frame = Arc::new(Frame::new(VecDeque::from([Arc::new(prod_snap)]), Record::default(), Arc::default(), None));
        let fleet = FleetSnapshot {
            servers: BTreeMap::from([
                ("prod-linux".into(), ServerSnapshot { state: ServerState::Online, frame: Some(prod_frame), ..ServerSnapshot::default() }),
                ("staging".into(), ServerSnapshot { state: ServerState::Down(Trouble::Unreachable("Connection refused".into())), ..ServerSnapshot::default() }),
            ]),
            suggestions: Vec::new(),
            pairing: None,
        };
        ui.receive_fleet(Arc::new(fleet));

        let mut rt = Runtime::new(ui, view, (OUTER, 700.0), Env::new(true, 2.0));
        let click = |rt: &mut Runtime<Ui>, path: &str| {
            let [x, y]: [f32; 2] = rt.find(path).unwrap_or_else(|| panic!("no {path}")).into();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            (0..10).for_each(|_| _ = rt.frame(1.0 / 60.0));
        };
        (0..10).for_each(|_| _ = rt.frame(1.0 / 60.0));

        // Choose a server.
        click(&mut rt, "panel/pop-header/switcher/seg-prod-linux");
        assert_eq!(rt.state.viewed.as_deref(), Some("prod-linux"));
        assert!(matches!(
            inbox.try_iter().last(),
            Some(Command::View { surface: Surface::Popover, server: Some(ref name) }) if name == "prod-linux"
        ));
        let online_h = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("panel")).unwrap().rect[3];

        // Press a secondary channel (Memory) to swap it into lead.
        click(&mut rt, "secondary/half0/channel-Memory");
        assert_eq!(rt.state.lead, Channel::Memory);
        assert!(rt.state.by_memory);

        // Press the enlarged reading to open its page in the window with the server carried along.
        click(&mut rt, "primary/lead-figure");
        assert_eq!(OPENED_WITH.with_borrow_mut(Option::take), Some((Page::Memory, Some("prod-linux".into()))));

        // Switching to an offline server keeps popover height steady.
        click(&mut rt, "panel/pop-header/switcher/seg-staging");
        let offline_h = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("panel")).unwrap().rect[3];
        assert!((online_h - offline_h).abs() <= 10.0, "{theme:?}: online={online_h}, offline={offline_h}");
    }

    #[test]
    fn memory_can_show_as_pressure_and_a_server_that_tells_none_shows_memory() {
        for theme in Theme::ALL {
            let frame = |pressure| {
                let snap = Snapshot { memory_used: 18 << 30, memory_total: 32 << 30, memory_pressure: 1, memory_pressure_percent: pressure, ..Snapshot::default() };
                Arc::new(Frame::new(VecDeque::from([Arc::new(snap)]), Record::default(), Arc::default(), None))
            };
            let config = Config { theme, memory_glance: MemoryGraph::Pressure, servers: vec![ServerEntry::new("prod")], ..Config::default() };
            let mut ui = Ui::new(config, channel().0, |_, _| {}).for_surface(Surface::Popover);
            ui.receive(frame(51.0));
            let server = ServerSnapshot { state: ServerState::Online, frame: Some(frame(f32::NAN)), ..ServerSnapshot::default() };
            ui.receive_fleet(Arc::new(FleetSnapshot { servers: BTreeMap::from([("prod".into(), server)]), ..FleetSnapshot::default() }));
            let mut rt = Runtime::new(ui, view, (OUTER, 700.0), Env::new(true, 2.0));
            (0..10).for_each(|_| _ = rt.frame(1.0 / 60.0));
            assert!(rt.find("channel-Pressure").is_some(), "{theme:?}");

            rt.update(|ui, _| ui.view(Some("prod".into())));
            (0..10).for_each(|_| _ = rt.frame(1.0 / 60.0));
            assert!(rt.find("channel-Pressure").is_none(), "{theme:?}");
            assert!(rt.find("channel-Memory").is_some(), "{theme:?}");
        }
    }
}
