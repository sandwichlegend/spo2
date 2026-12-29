//! The icon: a pulse on a dark tile, drawn at every size an iconset holds.

use std::fs::File;
use std::io;
use std::path::Path;

/// The pulse, in fractions of the side, measured up from the bottom.
const BEAT: [[f64; 2]; 7] = [[0.2, 0.47], [0.35, 0.47], [0.41, 0.57], [0.47, 0.3], [0.55, 0.72], [0.61, 0.47], [0.8, 0.47]];
const GREEN: [f64; 3] = [0.56, 0.84, 0.58];
/// The tile is lighter at the top than at the bottom.
const TOP: [f64; 3] = [0.13, 0.15, 0.14];
const BOTTOM: [f64; 3] = [0.04, 0.05, 0.04];

/// How far a point is outside a rounded square of half-width `half` and corner `radius`, centred
/// at `c`. Negative inside.
fn tile_distance([x, y]: [f64; 2], c: f64, half: f64, radius: f64) -> f64 {
    let (qx, qy) = ((x - c).abs() - half + radius, (y - c).abs() - half + radius);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

/// How far a point is from the pulse. Round joins and caps come free.
fn line_distance([x, y]: [f64; 2], side: f64) -> f64 {
    let to_segment = |ends: &[[f64; 2]]| {
        let [ax, ay] = ends[0].map(|v| v * side);
        let [bx, by] = ends[1].map(|v| v * side);
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - ax - t * dx).hypot(y - ay - t * dy)
    };
    BEAT.windows(2).map(to_segment).fold(f64::INFINITY, f64::min)
}

/// How much of the side is left empty on each side of the tile.
const MARGIN: f64 = 0.098;

/// RGBA rows, top first, sampled 4 × 4 times a pixel. `filled` is the tile alone, to its square corners.
fn draw(side: u32, filled: bool) -> Vec<u8> {
    let s = if filled { f64::from(side) / (1.0 - 2.0 * MARGIN) } else { f64::from(side) };
    let inset = s * MARGIN;
    let (cut, radius, width) = (if filled { inset } else { 0.0 }, if filled { 0.0 } else { s * 0.18 }, s * 0.042);
    let half = s / 2.0 - inset;
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for (row, col) in (0..side).flat_map(|row| (0..side).map(move |col| (f64::from(row) + cut, f64::from(col) + cut))) {
        let (mut tile, mut pen) = (0.0, 0.0);
        for sample in 0..16 {
            let [sx, sy] = [sample % 4, sample / 4].map(|i| (f64::from(i) + 0.5) / 4.0);
            let at = [col + sx, s - row - sy];
            tile += f64::from(tile_distance(at, s / 2.0, half, radius) <= 0.0) / 16.0;
            pen += f64::from(line_distance(at, s) <= width / 2.0) / 16.0;
        }
        let down = ((row + 0.5 - inset) / (2.0 * half)).clamp(0.0, 1.0);
        let alpha = pen + tile * (1.0 - pen);
        for k in 0..3 {
            let base = TOP[k] + (BOTTOM[k] - TOP[k]) * down;
            let color = if alpha > 0.0 { (GREEN[k] * pen + base * tile * (1.0 - pen)) / alpha } else { 0.0 };
            pixels.push((color * 255.0).round() as u8);
        }
        pixels.push((alpha * 255.0).round() as u8);
    }
    pixels
}

/// Fills `folder` with what `iconutil` turns into an icon.
pub fn write(folder: &Path) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    for size in [16, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            let side = size * scale;
            let mut png = png::Encoder::new(File::create(folder.join(format!("icon_{size}x{size}{suffix}.png")))?, side, side);
            png.set_color(png::ColorType::Rgba);
            png.write_header()?.write_image_data(&draw(side, false))?;
        }
    }
    Ok(())
}

/// Fills `folder` with what `actool` turns into an iPhone icon. iOS rounds the corners itself, and refuses
/// transparency.
pub fn write_phone(folder: &Path) -> io::Result<()> {
    const SIDE: u32 = 1024;
    let set = folder.join("AppIcon.appiconset");
    std::fs::create_dir_all(&set)?;
    let mut png = png::Encoder::new(File::create(set.join("icon.png"))?, SIDE, SIDE);
    png.set_color(png::ColorType::Rgb);
    let pixels: Vec<u8> = draw(SIDE, true).chunks(4).flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect();
    png.write_header()?.write_image_data(&pixels)?;
    let contents = r#"{"images":[{"filename":"icon.png","idiom":"universal","platform":"ios","size":"1024x1024"}],"info":{"author":"xcode","version":1}}"#;
    std::fs::write(set.join("Contents.json"), contents)
}
