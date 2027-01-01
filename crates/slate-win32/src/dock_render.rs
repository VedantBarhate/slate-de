//! Per-pixel alpha floating dock renderer using `tiny-skia`.
//! Output is premultiplied BGRA8 ready for Win32 `UpdateLayeredWindow`.

use slate_core::{ColorRgb, ThemePalette};
use slate_ui::{DockGlyph, DockItem, DockLayout};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

/// Render the floating bottom dock into a premultiplied BGRA8 pixel buffer.
pub fn render_dock_bgra(
    layout: &DockLayout,
    items: &[DockItem],
    theme: &ThemePalette,
    hovered_idx: Option<usize>,
) -> Option<Vec<u8>> {
    let w = layout.width.max(1) as u32;
    let h = layout.height.max(1) as u32;
    let mut pixmap = Pixmap::new(w, h)?;

    let surface = theme.surface_rgb();
    let raised = theme.raised_surface_rgb();
    let border = theme.border_rgb();
    let text_primary = theme.text_primary_rgb();
    let accent = theme.accent_rgb();

    // Rounded translucent dock pill background.
    if let Some(pill) = rounded_rect_path(
        0.5,
        0.5,
        w as f32 - 1.0,
        h as f32 - 1.0,
        layout.corner_radius,
    ) {
        let mut fill = paint_rgba(surface, 238);
        fill.anti_alias = true;
        pixmap.fill_path(&pill, &fill, FillRule::Winding, Transform::identity(), None);

        let mut stroke_paint = paint_rgba(border, 225);
        stroke_paint.anti_alias = true;
        let stroke = Stroke {
            width: 1.0,
            ..Default::default()
        };
        pixmap.stroke_path(&pill, &stroke_paint, &stroke, Transform::identity(), None);
    }

    // Draw each pinned/running app tile and glyph.
    for (idx, (rect, item)) in layout.item_rects.iter().zip(items.iter()).enumerate() {
        let is_hovered = hovered_idx == Some(idx);
        let tile_x = rect.x as f32;
        let tile_y = rect.y as f32;
        let tile_w = rect.w as f32;
        let tile_h = rect.h as f32;

        if let Some(tile) = rounded_rect_path(tile_x, tile_y, tile_w, tile_h, 11.0) {
            let bg = if is_hovered {
                paint_rgba(raised, 248)
            } else if item.active {
                paint_rgba(raised, 215)
            } else {
                paint_rgba(raised, 145)
            };
            pixmap.fill_path(&tile, &bg, FillRule::Winding, Transform::identity(), None);

            let rim = if is_hovered || item.active {
                paint_rgba(accent, 210)
            } else {
                paint_rgba(border, 125)
            };
            let stroke = Stroke {
                width: 1.0,
                ..Default::default()
            };
            pixmap.stroke_path(&tile, &rim, &stroke, Transform::identity(), None);
        }

        draw_glyph(
            &mut pixmap,
            item.glyph,
            tile_x + tile_w * 0.5,
            tile_y + tile_h * 0.5,
            if is_hovered || item.active {
                accent
            } else {
                text_primary
            },
            accent,
        );

        // Accent indicator pill/dots beneath running or hovered apps.
        if item.running || is_hovered {
            let ind_w = if item.active || is_hovered {
                16.0
            } else if item.window_count > 1 {
                12.0
            } else {
                6.0
            };
            let ind_h = 3.0;
            let ind_x = tile_x + (tile_w - ind_w) * 0.5;
            let ind_y = h as f32 - 6.0;
            if let Some(ind) = rounded_rect_path(ind_x, ind_y, ind_w, ind_h, 1.5) {
                let alpha = if item.active || is_hovered { 255 } else { 200 };
                let paint = paint_rgba(accent, alpha);
                pixmap.fill_path(&ind, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }

    // tiny-skia stores premultiplied RGBA8; UpdateLayeredWindow expects premultiplied BGRA8.
    let mut bgra = Vec::with_capacity(pixmap.data().len());
    for px in pixmap.data().chunks_exact(4) {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(px[3]);
    }
    Some(bgra)
}

fn paint_rgba(c: ColorRgb, alpha: u8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(c.r, c.g, c.b, alpha);
    paint.anti_alias = true;
    paint
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    // Cubic Bezier approximation constant for a quarter circle.
    let k = 0.552_284_8 * r;
    let x2 = x + w;
    let y2 = y + h;

    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x2 - r, y);
    pb.cubic_to(x2 - r + k, y, x2, y + r - k, x2, y + r);
    pb.line_to(x2, y2 - r);
    pb.cubic_to(x2, y2 - r + k, x2 - r + k, y2, x2 - r, y2);
    pb.line_to(x + r, y2);
    pb.cubic_to(x + r - k, y2, x, y2 - r + k, x, y2 - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn draw_glyph(
    pixmap: &mut Pixmap,
    glyph: DockGlyph,
    cx: f32,
    cy: f32,
    fg: ColorRgb,
    accent: ColorRgb,
) {
    let stroke = Stroke {
        width: 2.0,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    let fg_paint = paint_rgba(fg, 245);
    let accent_paint = paint_rgba(accent, 230);

    match glyph {
        DockGlyph::Files => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 10.0, cy - 6.0);
            pb.line_to(cx - 3.0, cy - 6.0);
            pb.line_to(cx - 1.0, cy - 3.5);
            pb.line_to(cx + 10.0, cy - 3.5);
            pb.line_to(cx + 10.0, cy + 7.5);
            pb.line_to(cx - 10.0, cy + 7.5);
            pb.close();
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &fg_paint, &stroke, Transform::identity(), None);
            }
        }
        DockGlyph::Terminal => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 8.0, cy - 5.5);
            pb.line_to(cx - 2.0, cy);
            pb.line_to(cx - 8.0, cy + 5.5);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &fg_paint, &stroke, Transform::identity(), None);
            }
            let mut line = PathBuilder::new();
            line.move_to(cx + 1.0, cy + 5.5);
            line.line_to(cx + 9.0, cy + 5.5);
            if let Some(p) = line.finish() {
                pixmap.stroke_path(&p, &accent_paint, &stroke, Transform::identity(), None);
            }
        }
        DockGlyph::Notepad => {
            if let Some(doc) = rounded_rect_path(cx - 8.0, cy - 10.0, 16.0, 20.0, 2.5) {
                pixmap.stroke_path(&doc, &fg_paint, &stroke, Transform::identity(), None);
            }
            let mut lines = PathBuilder::new();
            lines.move_to(cx - 4.0, cy - 3.0);
            lines.line_to(cx + 4.0, cy - 3.0);
            lines.move_to(cx - 4.0, cy + 2.5);
            lines.line_to(cx + 2.5, cy + 2.5);
            if let Some(p) = lines.finish() {
                pixmap.stroke_path(&p, &accent_paint, &stroke, Transform::identity(), None);
            }
        }
        DockGlyph::Settings => {
            if let Some(outer) = rounded_rect_path(cx - 7.0, cy - 7.0, 14.0, 14.0, 7.0) {
                pixmap.stroke_path(&outer, &fg_paint, &stroke, Transform::identity(), None);
            }
            if let Some(inner) = rounded_rect_path(cx - 2.5, cy - 2.5, 5.0, 5.0, 2.5) {
                pixmap.fill_path(
                    &inner,
                    &accent_paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            let mut ticks = PathBuilder::new();
            ticks.move_to(cx, cy - 10.5);
            ticks.line_to(cx, cy - 7.5);
            ticks.move_to(cx, cy + 7.5);
            ticks.line_to(cx, cy + 10.5);
            ticks.move_to(cx - 10.5, cy);
            ticks.line_to(cx - 7.5, cy);
            ticks.move_to(cx + 7.5, cy);
            ticks.line_to(cx + 10.5, cy);
            if let Some(p) = ticks.finish() {
                pixmap.stroke_path(&p, &fg_paint, &stroke, Transform::identity(), None);
            }
        }
        DockGlyph::Launcher => {
            // 3x3 app grid dots
            let offsets = [-6.5_f32, 0.0, 6.5];
            for &dy in &offsets {
                for &dx in &offsets {
                    if let Some(dot) =
                        rounded_rect_path(cx + dx - 2.0, cy + dy - 2.0, 4.0, 4.0, 1.2)
                    {
                        let paint = if dx == 0.0 && dy == 0.0 {
                            &accent_paint
                        } else {
                            &fg_paint
                        };
                        pixmap.fill_path(
                            dot_ref(&dot),
                            paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
        }
        DockGlyph::Generic(_) => {
            if let Some(sq) = rounded_rect_path(cx - 8.0, cy - 8.0, 16.0, 16.0, 4.5) {
                pixmap.stroke_path(&sq, &fg_paint, &stroke, Transform::identity(), None);
            }
            if let Some(core) = rounded_rect_path(cx - 3.0, cy - 3.0, 6.0, 6.0, 2.0) {
                pixmap.fill_path(
                    &core,
                    &accent_paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

fn dot_ref(p: &Path) -> &Path {
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_default_dock_pixels() {
        let items = DockItem::defaults();
        let layout = DockLayout::compute(items.len());
        let theme = ThemePalette::default();
        let bgra = render_dock_bgra(&layout, &items, &theme, Some(1)).expect("dock should render");
        assert_eq!(bgra.len(), (layout.width * layout.height * 4) as usize);
        let center_idx = (((layout.height / 2) * layout.width + layout.width / 2) * 4) as usize;
        assert!(bgra[center_idx + 3] > 0);
    }
}
