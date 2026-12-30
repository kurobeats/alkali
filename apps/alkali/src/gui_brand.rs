//! Alkali branding, drawn in code to match `assets/branding/*.svg`:
//! a bold single-colour letter A with a waveform cut through it as the
//! crossbar. Original artwork; no reference trade dress.

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke};

fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn wave_points() -> Vec<(f32, f32)> {
    (0..=60)
        .map(|i| {
            let x = 110.0 + 292.0 * i as f32 / 60.0;
            let y = 320.0 - 45.0 * ((x - 110.0) / 292.0 * 4.0 * std::f32::consts::PI).sin();
            (x, y)
        })
        .collect()
}

/// Draw the logo inside `rect` (assumed roughly square). `dark` picks
/// the dark-tile variant used on dark surfaces / the window icon.
pub fn draw_logo(painter: &egui::Painter, rect: Rect, dark: bool) {
    if !rect.is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    // Fit inside the rect (centred) instead of scaling by width
    // alone, which overflowed vertically in wide-short rects.
    let u = rect.width().min(rect.height()) / 512.0;
    let origin = Pos2::new(
        rect.left() + (rect.width() - 512.0 * u) / 2.0,
        rect.top() + (rect.height() - 512.0 * u) / 2.0,
    );
    let p = |x: f32, y: f32| Pos2::new(origin.x + x * u, origin.y + y * u);
    let (tile, border, mark) = if dark {
        (
            c(0x23, 0x2A, 0x35),
            c(0x3C, 0x47, 0x57),
            c(0x8F, 0xAD, 0xD6),
        )
    } else {
        (
            c(0xF0, 0xF0, 0xF0),
            c(0xB8, 0xB8, 0xB8),
            c(0x59, 0x73, 0xA8),
        )
    };
    let tile_rect = Rect::from_min_max(p(16.0, 16.0), p(496.0, 496.0));
    painter.rect_filled(tile_rect, 92.0 * u, tile);
    painter.rect_stroke(
        tile_rect,
        92.0 * u,
        Stroke::new((4.0 * u).max(1.0), border),
        egui::StrokeKind::Inside,
    );
    // A as two leg polygons (apex to inner notch).
    painter.add(Shape::convex_polygon(
        vec![p(256.0, 72.0), p(172.0, 440.0), p(72.0, 440.0)],
        mark,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![p(256.0, 72.0), p(440.0, 440.0), p(340.0, 440.0)],
        mark,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![p(256.0, 72.0), p(340.0, 440.0), p(172.0, 440.0)],
        mark,
        Stroke::NONE,
    ));
    // Counter (tile-coloured triangle under apex).
    painter.add(Shape::convex_polygon(
        vec![p(256.0, 235.0), p(340.0, 440.0), p(172.0, 440.0)],
        tile,
        Stroke::NONE,
    ));
    // Waveform crossbar in tile colour.
    let pts: Vec<Pos2> = wave_points().iter().map(|(x, y)| p(*x, *y)).collect();
    painter.add(Shape::line(pts, Stroke::new(34.0 * u, tile)));
}

/// Rasterise the dark-tile logo to RGBA bytes for the window icon,
/// supersampled 4x. Mirrors `assets/branding/alkali-dark.svg`.
///
/// Sizes outside `1..=1024` return an empty buffer instead of
/// overflowing `size * size * 4` or attempting a multi-gigabyte
/// allocation (the window icon only ever asks for 64).
pub fn icon_rgba(size: u32) -> Vec<u8> {
    if size == 0 || size > 1024 {
        return Vec::new();
    }
    fn inside_poly(x: f32, y: f32, poly: &[(f32, f32)]) -> bool {
        let mut inside = false;
        let mut j = poly.len() - 1;
        for i in 0..poly.len() {
            let (xi, yi) = poly[i];
            let (xj, yj) = poly[j];
            if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
                inside = !inside;
            }
            j = i;
        }
        inside
    }
    fn sample(x: f32, y: f32) -> [u8; 4] {
        let (cx, cy) = (x.clamp(108.0, 404.0), y.clamp(108.0, 404.0));
        if !(16.0..=496.0).contains(&x)
            || !(16.0..=496.0).contains(&y)
            || (x - cx).hypot(y - cy) > 92.0
        {
            return [0, 0, 0, 0];
        }
        let tile = [0x23, 0x2A, 0x35, 255];
        let mut col = tile;
        if inside_poly(
            x,
            y,
            &[
                (256.0, 72.0),
                (440.0, 440.0),
                (340.0, 440.0),
                (256.0, 235.0),
                (172.0, 440.0),
                (72.0, 440.0),
            ],
        ) {
            col = [0x8F, 0xAD, 0xD6, 255];
        }
        // Waveform: distance to sine curve.
        if (110.0..=402.0).contains(&x) {
            let wy = 320.0 - 45.0 * ((x - 110.0) / 292.0 * 4.0 * std::f32::consts::PI).sin();
            if (y - wy).abs() <= 17.0 {
                col = tile;
            }
        }
        col
    }
    let ss = 4u32;
    let mut out = Vec::with_capacity(size as usize * size as usize * 4);
    for py in 0..size {
        for px in 0..size {
            let mut acc = [0u32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let x = (px * ss + sx) as f32 * 512.0 / (size * ss) as f32;
                    let y = (py * ss + sy) as f32 * 512.0 / (size * ss) as f32;
                    let s = sample(x, y);
                    for (a, v) in acc.iter_mut().zip(s) {
                        *a += v as u32;
                    }
                }
            }
            out.extend(acc.iter().map(|a| (a / (ss * ss)) as u8));
        }
    }
    out
}

pub fn window_icon() -> std::sync::Arc<egui::IconData> {
    std::sync::Arc::new(egui::IconData {
        rgba: icon_rgba(64),
        width: 64,
        height: 64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_rgba_shape_and_legibility() {
        let rgba = icon_rgba(16);
        assert_eq!(rgba.len(), 16 * 16 * 4);
        assert_eq!(rgba[3], 0);
        let centre = (8 * 16 + 8) * 4;
        assert_eq!(rgba[centre + 3], 255);
        assert!(rgba.chunks(4).any(|p| p[2] > 160 && p[0] > 100));
    }
    #[test]
    fn icon_rgba_rejects_absurd_sizes() {
        assert!(icon_rgba(0).is_empty());
        assert!(icon_rgba(1025).is_empty());
        assert!(icon_rgba(u32::MAX).is_empty());
        assert_eq!(icon_rgba(1).len(), 4);
    }

    #[test]
    fn draw_logo_degenerate_rects_do_not_panic() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 200.0))),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            for rect in [
                Rect::from_min_size(Pos2::ZERO, egui::vec2(0.0, 0.0)),
                Rect::from_min_size(Pos2::ZERO, egui::vec2(-10.0, 50.0)),
                Rect::from_min_max(Pos2::new(f32::NAN, 0.0), Pos2::new(50.0, 50.0)),
                Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 20.0)),
                Rect::from_min_size(Pos2::ZERO, egui::vec2(1.0, 1.0)),
            ] {
                draw_logo(ui.painter(), rect, true);
                draw_logo(ui.painter(), rect, false);
            }
        });
    }
}
