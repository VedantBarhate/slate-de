//! Wallpaper decoding and cover-scaling into BGRA pixels for GDI rendering.
//! Supports vector SVGs (`resvg`, no font bloat) as well as PNG/JPEG (`image`).

use std::fs;
use std::path::Path;

use image::imageops::FilterType;
use slate_core::ColorRgb;

/// Load and render a wallpaper image scaled to cover `target_w x target_h`,
/// returning tightly packed top-down BGRA8 pixels suitable for a Win32 DIB.
pub fn render_wallpaper_bgra(
    path: &Path,
    target_w: u32,
    target_h: u32,
    fallback_bg: ColorRgb,
) -> Result<Vec<u8>, String> {
    if target_w == 0 || target_h == 0 {
        return Err("target dimensions must be non-zero".to_string());
    }

    let bytes =
        fs::read(path).map_err(|err| format!("failed to read '{}': {err}", path.display()))?;
    if looks_like_svg(path, &bytes) {
        render_svg_cover(&bytes, target_w, target_h, fallback_bg)
    } else {
        render_raster_cover(&bytes, target_w, target_h)
    }
}

fn looks_like_svg(path: &Path, bytes: &[u8]) -> bool {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("svg") {
            return true;
        }
    }
    let head = &bytes[..bytes.len().min(256)];
    let trimmed = head
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|idx| &head[idx..])
        .unwrap_or(&[]);
    trimmed.starts_with(b"<svg") || trimmed.starts_with(b"<?xml")
}

fn render_svg_cover(
    bytes: &[u8],
    target_w: u32,
    target_h: u32,
    fallback_bg: ColorRgb,
) -> Result<Vec<u8>, String> {
    let options = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(bytes, &options)
        .map_err(|err| format!("failed to parse SVG wallpaper: {err}"))?;

    let src = tree.size();
    let src_w = src.width().max(1.0);
    let src_h = src.height().max(1.0);
    let scale = (target_w as f32 / src_w).max(target_h as f32 / src_h);
    let tx = (target_w as f32 - src_w * scale) * 0.5;
    let ty = (target_h as f32 - src_h * scale) * 0.5;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_w, target_h)
        .ok_or_else(|| "failed to allocate wallpaper pixmap".to_string())?;
    pixmap.fill(resvg::tiny_skia::Color::from_rgba8(
        fallback_bg.r,
        fallback_bg.g,
        fallback_bg.b,
        255,
    ));

    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    Ok(rgba_to_bgra(pixmap.data()))
}

fn render_raster_cover(bytes: &[u8], target_w: u32, target_h: u32) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|err| format!("failed to decode raster wallpaper: {err}"))?
        .to_rgba8();

    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 {
        return Err("wallpaper image has zero dimensions".to_string());
    }

    let target_ratio = target_w as f64 / target_h as f64;
    let src_ratio = src_w as f64 / src_h as f64;

    let (crop_x, crop_y, crop_w, crop_h) = if src_ratio > target_ratio {
        let cw = ((src_h as f64) * target_ratio).round().max(1.0) as u32;
        ((src_w - cw) / 2, 0, cw.min(src_w), src_h)
    } else {
        let ch = ((src_w as f64) / target_ratio).round().max(1.0) as u32;
        (0, (src_h - ch) / 2, src_w, ch.min(src_h))
    };

    let cropped = image::imageops::crop_imm(&img, crop_x, crop_y, crop_w, crop_h).to_image();
    let resized = image::imageops::resize(&cropped, target_w, target_h, FilterType::Triangle);

    Ok(rgba_to_bgra(resized.as_raw()))
}

fn rgba_to_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(px[3]);
    }
    bgra
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_default_svg_wallpaper() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets")
            .join("wallpapers")
            .join("default.svg");
        let pixels = render_wallpaper_bgra(&path, 320, 180, ColorRgb::new(0x0B, 0x0D, 0x10))
            .expect("default.svg should render");
        assert_eq!(pixels.len(), 320 * 180 * 4);
    }
}
