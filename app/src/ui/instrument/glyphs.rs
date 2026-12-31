//! The Instrument theme's own line icons, on a 24-unit grid with one stroke weight.

use rune::{Color, El, Icon};

macro_rules! glyphs {
    ($($name:ident = $path:literal),* $(,)?) => {
        $(pub static $name: Icon = Icon {
            name: concat!("instrument-", stringify!($name)),
            view: 24.0,
            body: concat!(
                r#"<path fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" d=""#,
                $path,
                r#""/>"#
            ),
        };)*
    };
}

glyphs! {
    MAC = "M3 4h18v12H3Z M9 20h6m-3-4v4",
    MEMORY = "M2 6h20v11h-7v-2h-2v2H2ZM6 9v4m4-4v4m4-4v4m4-4v4M4 17v2m4-2v2m9-2v2m3-2v2",
    HEAT = "M9 13V5a3 3 0 0 1 6 0v8a5 5 0 1 1-6 0M12 9v9m6-13h2m-2 4h2",
    NETWORK = "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M3 12h18M12 3q-8 9 0 18 8-9 0-18M5 7q7 3 14 0M5 17q7-3 14 0",
    DISK = "M2 14l4-9h12l4 9v4q0 2-2 2H4q-2 0-2-2ZM2 14h20m-4 3h.1m-3 0h.1",
    GEAR = "M9.4 4.4l.8-2.2h3.6l.8 2.2 2.3 1.3 2.4-.4 1.9 3.2-1.8 1.9v3.2l1.8 1.9-1.9 3.2-2.4-.4-2.3 1.3-.8 2.2h-3.6l-.8-2.2-2.3-1.3-2.4.4-1.9-3.2 1.8-1.9v-3.2L2.8 8.5l1.9-3.2 2.4.4zM15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0",
    CLOCK = "M3 11a9 9 0 1 1 9 10 9 9 0 0 1-7-3M3 5v6h5M12 7v5l3 2",
    CHECK = "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M8 12.5l2.8 2.8L16 9.5",
    BATTERY = "M2 8h17v8H2ZM22 11v2M5 11v2m3-2v2m3-2v2",
    CHARGING = "M5 8H2v8h2.5M16.5 8H19v8h-3M22 11v2M12 5l-4.5 7.5h6L9 19",
    PULSE = "M1 12h5l3-8 5 16 3-8h6",
    FAN = "M12 11C4 9 8-1 14 3q3 3-1 8M13 12c2-8 12-4 8 2q-3 3-8-1M12 13c8 2 4 12-2 8q-3-3 1-8M11 12c-2 8-12 4-8-2q3-3 8 1",
    BOLT = "M14 2L5 14h6l-1 8 9-12h-6Z",
    DOWN = "M5 9l7 7 7-7",
    RIGHT = "M9 5l7 7-7 7",
    BACK = "M15 5l-7 7 7 7",
}

pub fn glyph(icon: &'static Icon, size: f32, color: Color) -> El { rune::icon(icon, size).color(color).a11y_hidden() }
