//! Pictures drawn once and kept: SF Symbols, our own SVGs, Classic's pixel icons and the icons of processes.

use std::cell::RefCell;
use std::collections::HashMap;

use rune::{Color, El, ImageFilter, LineCap, Path, Pixels, Shape, el};

use super::Page;
use super::skin::hex;
use crate::engine::Task;
use crate::mac;

/// Classic's icons, one after another in the order of [`Page::ALL`].
const PIXEL_ART: &[u8] = include_bytes!("../../assets/classic-icons.rgba");
const ART_SIDE: usize = 16;
/// Symbols are drawn for a Retina screen, and scaled down on any other. An iPhone's is finer.
const SCALE: f32 = if cfg!(target_os = "ios") { 4.0 } else { 2.0 };
/// More processes than any page lists, but not every one that ever was.
const MOST_PROCESSES: usize = 128;

#[derive(Default)]
struct Drawn {
    symbols: HashMap<(&'static str, u32), Pixels>,
    /// By where the SVG is in the program.
    glyphs: HashMap<(*const u8, u32), Pixels>,
    art: HashMap<u8, Pixels>,
    /// `None` where this macOS has no such picture.
    system: HashMap<(&'static str, u32), Option<Pixels>>,
    /// `None` for a process that had gone before it could be asked.
    processes: HashMap<(i32, String, bool, usize), Option<Pixels>>,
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

/// An SVG in `color`, `side` points square.
pub fn glyph(svg: &'static str, side: f32, color: Color) -> El {
    let pixels = DRAWN.with_borrow_mut(|drawn| {
        let wide = (side * SCALE) as u32;
        drawn.glyphs.entry((svg.as_ptr(), wide)).or_insert_with(|| Pixels::from_rgba(wide, wide, mac::glyph(svg, wide as usize))).clone()
    });
    el().key("glyph").size(side, side).pixels(&pixels).pixels_tint(color).a11y_hidden()
}

/// A page's pixel icon, `side` points square: 16, or 32 with every pixel doubled.
pub fn art(page: Page, side: f32) -> El {
    let at = Page::ALL.iter().position(|&p| p == page).unwrap_or(0);
    let pixels = DRAWN.with_borrow_mut(|drawn| {
        let bytes = ART_SIDE * ART_SIDE * 4;
        let draw = || Pixels::from_rgba(ART_SIDE as u32, ART_SIDE as u32, PIXEL_ART[at * bytes..][..bytes].to_vec());
        drawn.art.entry(at as u8).or_insert_with(draw).clone()
    });
    el().key("art").size(side, side).pixels(&pixels).image_filter(ImageFilter::Nearest).a11y_hidden()
}

/// A battery's picture, `side` points square, with a bolt over it.
pub fn charging(battery: El, side: f32) -> El {
    let k = side / 32.0;
    let bolt = Path::new().polygon([[17.0, 5.0], [8.5, 17.5], [14.0, 17.5], [12.0, 27.0], [21.5, 14.0], [15.5, 14.0]].map(|p| p.map(|v| v * k)));
    let shape = Shape::new().stroke_path(&bolt, 4.0 * k, LineCap::Round, Color::BLACK).fill_path(&bolt, hex(0xffd83d));
    el().key("charging").size(side, side).a11y_hidden().child(battery).child(el().key("bolt").absolute(0.0, 0.0).size(side, side).shape(shape))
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
    let place = el().key("icon").size(SIDE, SIDE).a11y_hidden();
    match process_pixels(task, app_only, SIDE) {
        Some(pixels) => place.pixels(&pixels),
        None => place,
    }
}

/// The icon of the app a process belongs to, its visible part `side` points square, if it has an app.
pub fn app(task: &Task, side: f32) -> Option<El> {
    // Apple's grid leaves a tenth of the picture clear on each side.
    let whole = (side / 0.805).round();
    let pixels = process_pixels(task, true, whole)?;
    let out = (side - whole) / 2.0;
    Some(el().key("icon").size(side, side).a11y_hidden().child(el().key("picture").absolute(out, out).size(whole, whole).pixels(&pixels)))
}

fn process_pixels(task: &Task, app_only: bool, side: f32) -> Option<Pixels> {
    DRAWN.with_borrow_mut(|drawn| {
        if drawn.processes.len() > MOST_PROCESSES {
            drawn.processes.clear();
        }
        let side = (side * SCALE) as usize;
        let draw = || Some(Pixels::from_rgba(side as u32, side as u32, mac::process_icon(task.pid, &task.name(), app_only, side)?));
        drawn.processes.entry((task.pid, task.name(), app_only, side)).or_insert_with(draw).clone()
    })
}
