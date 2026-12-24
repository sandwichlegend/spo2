//! Pictures drawn once and kept: SF Symbols, Classic's pixel icons and the icons of processes.

use std::cell::RefCell;
use std::collections::HashMap;

use rune::{Color, El, ImageFilter, Pixels, el};

use super::Page;
use crate::engine::Task;
use crate::mac;

/// Classic's icons, one after another in the order of [`Page::ALL`].
const PIXEL_ART: &[u8] = include_bytes!("../../assets/classic-icons.rgba");
const ART_SIDE: usize = 16;
/// Symbols are drawn for a Retina screen, and scaled down on any other.
const SCALE: f32 = 2.0;
/// More processes than any page lists, but not every one that ever was.
const MOST_PROCESSES: usize = 128;

#[derive(Default)]
struct Drawn {
    symbols: HashMap<(&'static str, u32), Pixels>,
    art: HashMap<u8, Pixels>,
    /// `None` where this macOS has no such picture.
    system: HashMap<(&'static str, u32), Option<Pixels>>,
    /// `None` for a process that had gone before it could be asked.
    processes: HashMap<(i32, String, bool), Option<Pixels>>,
}

thread_local! {
    static DRAWN: RefCell<Drawn> = RefCell::default();
}

/// An SF Symbol of `size` points in `color`, in a box wide enough for any of them.
pub fn symbol(name: &'static str, size: f32, color: Color) -> El {
    let (wide, tall) = ((size * 1.55).ceil(), (size * 1.3).ceil());
    let pixels = DRAWN.with_borrow_mut(|drawn| {
        let draw = || {
            let [w, h] = [wide, tall].map(|side| (side * SCALE) as usize);
            // Only the shape counts, as the tint gives the colour.
            Pixels::from_rgba(w as u32, h as u32, mac::symbol(name, size, [w, h], SCALE))
        };
        drawn.symbols.entry((name, size.to_bits())).or_insert_with(draw).clone()
    });
    el().key("symbol").size(wide, tall).pixels(&pixels).pixels_tint(color).a11y_hidden()
}

/// A page's pixel icon, `side` points square: 16, or 32 with every pixel doubled.
pub fn art(page: Page, side: f32) -> El {
    let slot = match page {
        Page::Overview => Some(0u8),
        Page::Cpu => Some(1),
        Page::Gpu => Some(2),
        Page::Memory => Some(3),
        Page::Sensors => Some(4),
        Page::Network => Some(5),
        Page::Disk => Some(6),
        Page::Battery => Some(7),
        Page::Recorder => Some(8),
        Page::MenuBar => Some(9),
        Page::General => Some(10),
        Page::Servers => None,
    };
    let cache_key = slot.unwrap_or(11);
    let pixels = DRAWN.with_borrow_mut(|drawn| {
        let bytes = ART_SIDE * ART_SIDE * 4;
        let draw = || match slot {
            Some(at) => Pixels::from_rgba(ART_SIDE as u32, ART_SIDE as u32, PIXEL_ART[usize::from(at) * bytes..][..bytes].to_vec()),
            None => Pixels::from_rgba(ART_SIDE as u32, ART_SIDE as u32, classic_servers_rgba()),
        };
        drawn.art.entry(cache_key).or_insert_with(draw).clone()
    });
    el().key("art").size(side, side).pixels(&pixels).image_filter(ImageFilter::Nearest).a11y_hidden()
}

/// 16x16 Classic Mac OS 8 server rack icon matching the pixel-art palette of `classic-icons.rgba`.
fn classic_servers_rgba() -> Vec<u8> {
    let mut px = vec![0u8; ART_SIDE * ART_SIDE * 4];
    let mut put = |x: usize, y: usize, rgba: [u8; 4]| {
        let i = (y * ART_SIDE + x) * 4;
        px[i..i + 4].copy_from_slice(&rgba);
    };
    let black = [0, 0, 0, 255];
    let light = [221, 221, 221, 255];
    let mid = [170, 170, 170, 255];
    let dark = [102, 102, 102, 255];
    let green = [51, 170, 51, 255];
    let blue = [51, 102, 204, 255];
    for unit in [1usize, 6, 11] {
        for x in 2..14 {
            put(x, unit, black);
            put(x, unit + 3, black);
        }
        for y in unit..=unit + 3 {
            put(2, y, black);
            put(13, y, black);
        }
        for x in 3..13 {
            put(x, unit + 1, light);
            put(x, unit + 2, mid);
        }
        put(4, unit + 1, if unit == 6 { blue } else { green });
        for x in 7..12 {
            put(x, unit + 2, dark);
        }
    }
    px
}

/// One of the pictures macOS itself keeps, `side` points square.
pub fn system(path: &'static str, side: f32) -> Option<El> {
    let pixels = DRAWN.with_borrow_mut(|drawn| {
        let pixels = (side * SCALE) as u32;
        let draw = || Some(Pixels::from_rgba(pixels, pixels, mac::picture(path, pixels as usize)?));
        drawn.system.entry((path, pixels)).or_insert_with(draw).clone()
    })?;
    Some(el().key("picture").size(side, side).pixels(&pixels).a11y_hidden())
}

/// The icon of the app a process belongs to. A plain program has one of its own, unless `app_only`.
pub fn process(task: &Task, app_only: bool) -> El {
    const SIDE: f32 = 16.0;
    let pixels = DRAWN.with_borrow_mut(|drawn| {
        if drawn.processes.len() > MOST_PROCESSES {
            drawn.processes.clear();
        }
        let side = (SIDE * SCALE) as usize;
        let draw = || Some(Pixels::from_rgba(side as u32, side as u32, mac::process_icon(task.pid, &task.name(), app_only, side)?));
        drawn.processes.entry((task.pid, task.name(), app_only)).or_insert_with(draw).clone()
    });
    let place = el().key("icon").size(SIDE, SIDE).a11y_hidden();
    match pixels {
        Some(pixels) => place.pixels(&pixels),
        None => place,
    }
}
