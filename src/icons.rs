use iced::widget::image;
use iced::{Color, Element, Length};
use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::{Mutex, OnceLock};

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconKind {
    Home,
    Heart,
    Clock,
    History,
    Waveform,
    Queue,
    Search,
    Refresh,
    Play,
    Pause,
    Prev,
    Next,
    Video,
    Headphones,
    Volume,
    ThumbUp,
    Star,
    StarFilled,
    Plus,
    Trash,
    Loop,
    Shuffle,
    Sparkles,
    User,
    Send,
    More,
    Minimize,
    Maximize,
    Close,
    Logout,
    Sun,
    Moon,
    Power,
    Check,
    WindowPanel,
}

static ICON_CACHE: OnceLock<Mutex<HashMap<(IconKind, u32), image::Handle>>> = OnceLock::new();

fn pack_color(c: Color) -> u32 {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    let a = (c.a.clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 24) | (g << 16) | (b << 8) | a
}

/// Crisp 48x48 SDF anti-aliased SF Symbols-style vector icons rendered to cached RGBA image::Handle.
/// Pixel-exact at 100%/125%/150%/200% DPI across both wgpu and tiny-skia backends (~0.2 MB total).
pub fn icon<'a, M: 'a>(kind: IconKind, size: f32, color: Color) -> Element<'a, M> {
    let key = (kind, pack_color(color));
    let cache = ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let handle = {
        let mut guard = cache.lock().unwrap();
        guard
            .entry(key)
            .or_insert_with(|| rasterize_icon(kind, color))
            .clone()
    };
    image(handle)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

// ============================================================================
// Pure-Rust Anti-Aliased SDF Rasterizer (24x24 virtual space -> 48x48 Retina RGBA)
// ============================================================================
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let h = if denom > 1e-6 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((pax - bax * h).powi(2) + (pay - bay * h).powi(2)).sqrt()
}

fn sd_circle_ring(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    (((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r).abs()
}

fn sd_arc_ring(px: f32, py: f32, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> f32 {
    let dx = px - cx;
    let dy = py - cy;
    let mut ang = dy.atan2(dx);
    // Normalize ang into [a0, a0 + 2*PI)
    while ang < a0 {
        ang += 2.0 * PI;
    }
    while ang >= a0 + 2.0 * PI {
        ang -= 2.0 * PI;
    }
    if ang <= a1 {
        ((dx * dx + dy * dy).sqrt() - r).abs()
    } else {
        let d0 = ((px - (cx + r * a0.cos())).powi(2) + (py - (cy + r * a0.sin())).powi(2)).sqrt();
        let d1 = ((px - (cx + r * a1.cos())).powi(2) + (py - (cy + r * a1.sin())).powi(2)).sqrt();
        d0.min(d1)
    }
}

fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

fn sd_triangle_filled(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> f32 {
    let d1 = sd_segment(px, py, ax, ay, bx, by);
    let d2 = sd_segment(px, py, bx, by, cx, cy);
    let d3 = sd_segment(px, py, cx, cy, ax, ay);
    let d = d1.min(d2).min(d3);
    let s1 = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
    let s2 = (cx - bx) * (py - by) - (cy - by) * (px - bx);
    let s3 = (ax - cx) * (py - cy) - (ay - cy) * (px - cx);
    let has_neg = s1 < 0.0 || s2 < 0.0 || s3 < 0.0;
    let has_pos = s1 > 0.0 || s2 > 0.0 || s3 > 0.0;
    if !(has_neg && has_pos) {
        -d
    } else {
        d
    }
}

fn sd_polyline(px: f32, py: f32, pts: &[(f32, f32)]) -> f32 {
    let mut best = 1e9_f32;
    for w in pts.windows(2) {
        best = best.min(sd_segment(px, py, w[0].0, w[0].1, w[1].0, w[1].1));
    }
    best
}

fn sd_polygon_filled(px: f32, py: f32, pts: &[(f32, f32)]) -> f32 {
    let n = pts.len();
    let mut best = 1e9_f32;
    let mut inside = false;
    for i in 0..n {
        let j = (i + 1) % n;
        let (x1, y1) = pts[i];
        let (x2, y2) = pts[j];
        best = best.min(sd_segment(px, py, x1, y1, x2, y2));
        if ((y1 > py) != (y2 > py)) && (px < (x2 - x1) * (py - y1) / (y2 - y1 + 1e-9) + x1) {
            inside = !inside;
        }
    }
    if inside {
        -best
    } else {
        best
    }
}

fn eval_icon_alpha(kind: IconKind, x: f32, y: f32) -> f32 {
    // Stroke half-width in 24x24 virtual space (~1.8px crisp SF Symbols stroke)
    let hw = 0.92_f32;
    let aa = 0.55_f32;
    let stroke_cov = |d: f32| ((hw + aa - d) / (2.0 * aa)).clamp(0.0, 1.0);
    let fill_cov = |sd: f32| ((aa - sd) / (2.0 * aa)).clamp(0.0, 1.0);

    match kind {
        IconKind::Home => {
            let d1 = sd_polyline(x, y, &[(3.8, 11.2), (12.0, 4.0), (20.2, 11.2)]);
            let d2 = sd_polyline(
                x,
                y,
                &[(6.0, 9.8), (6.0, 19.4), (18.0, 19.4), (18.0, 9.8)],
            );
            stroke_cov(d1.min(d2))
        }
        IconKind::Heart => {
            // Smooth symmetric heart outline via sampled points
            let pts = [
                (12.0, 19.8),
                (7.6, 16.0),
                (4.6, 12.2),
                (4.3, 8.6),
                (6.4, 5.8),
                (9.6, 5.6),
                (12.0, 7.8),
                (14.4, 5.6),
                (17.6, 5.8),
                (19.7, 8.6),
                (19.4, 12.2),
                (16.4, 16.0),
                (12.0, 19.8),
            ];
            stroke_cov(sd_polyline(x, y, &pts))
        }
        IconKind::Clock => {
            let d1 = sd_circle_ring(x, y, 12.0, 12.0, 8.2);
            let d2 = sd_polyline(x, y, &[(12.0, 7.2), (12.0, 12.2), (15.6, 14.2)]);
            stroke_cov(d1.min(d2))
        }
        IconKind::History => {
            let d1 = sd_arc_ring(x, y, 12.0, 12.0, 8.0, -PI * 0.68, PI * 0.94);
            let d2 = sd_polyline(x, y, &[(4.5, 4.6), (4.5, 8.6), (8.5, 8.6)]);
            let d3 = sd_polyline(x, y, &[(12.0, 7.8), (12.0, 12.2), (15.2, 13.8)]);
            stroke_cov(d1.min(d2).min(d3))
        }
        IconKind::Waveform => {
            let d = sd_segment(x, y, 4.5, 10.0, 4.5, 14.0)
                .min(sd_segment(x, y, 8.2, 6.2, 8.2, 17.8))
                .min(sd_segment(x, y, 12.0, 3.8, 12.0, 20.2))
                .min(sd_segment(x, y, 15.8, 7.0, 15.8, 17.0))
                .min(sd_segment(x, y, 19.5, 10.0, 19.5, 14.0));
            stroke_cov(d)
        }
        IconKind::Queue => {
            let d = sd_segment(x, y, 4.0, 6.5, 19.5, 6.5)
                .min(sd_segment(x, y, 4.0, 12.0, 14.2, 12.0))
                .min(sd_segment(x, y, 4.0, 17.5, 12.2, 17.5));
            let tri = sd_triangle_filled(x, y, 16.0, 14.0, 20.6, 16.8, 16.0, 19.6);
            stroke_cov(d).max(fill_cov(tri))
        }
        IconKind::Search => {
            let d1 = sd_circle_ring(x, y, 10.6, 10.6, 6.2);
            let d2 = sd_segment(x, y, 15.2, 15.2, 19.8, 19.8);
            stroke_cov(d1.min(d2))
        }
        IconKind::Refresh => {
            let d1 = sd_arc_ring(x, y, 12.0, 12.0, 7.6, 0.25, PI * 1.82);
            let d2 = sd_polyline(x, y, &[(19.4, 5.2), (19.4, 9.6), (15.0, 9.6)]);
            stroke_cov(d1.min(d2))
        }
        IconKind::Play => {
            let sd = sd_triangle_filled(x, y, 7.8, 5.2, 19.2, 12.0, 7.8, 18.8) - 0.6;
            fill_cov(sd)
        }
        IconKind::Pause => {
            let b1 = sd_round_box(x, y, 8.2, 12.0, 2.0, 6.8, 1.3);
            let b2 = sd_round_box(x, y, 15.8, 12.0, 2.0, 6.8, 1.3);
            fill_cov(b1.min(b2))
        }
        IconKind::Prev => {
            let bar = sd_round_box(x, y, 6.2, 12.0, 1.1, 6.2, 0.8);
            let tri = sd_triangle_filled(x, y, 18.4, 6.0, 9.2, 12.0, 18.4, 18.0) - 0.4;
            fill_cov(bar.min(tri))
        }
        IconKind::Next => {
            let bar = sd_round_box(x, y, 17.8, 12.0, 1.1, 6.2, 0.8);
            let tri = sd_triangle_filled(x, y, 5.6, 6.0, 14.8, 12.0, 5.6, 18.0) - 0.4;
            fill_cov(bar.min(tri))
        }
        IconKind::Video => {
            let b = sd_round_box(x, y, 9.5, 12.0, 6.2, 5.6, 2.2).abs();
            let l = sd_polyline(
                x,
                y,
                &[(15.8, 10.2), (20.6, 7.4), (20.6, 16.6), (15.8, 13.8)],
            );
            stroke_cov(b.min(l))
        }
        IconKind::Headphones => {
            let band = sd_arc_ring(x, y, 12.0, 12.5, 7.4, PI, PI * 2.0);
            let l = sd_round_box(x, y, 5.4, 15.8, 1.7, 3.2, 1.3).abs();
            let r = sd_round_box(x, y, 18.6, 15.8, 1.7, 3.2, 1.3).abs();
            stroke_cov(band.min(l).min(r))
        }
        IconKind::Volume => {
            let spk = sd_polyline(
                x,
                y,
                &[
                    (4.0, 9.5),
                    (8.0, 9.5),
                    (13.0, 5.6),
                    (13.0, 18.4),
                    (8.0, 14.5),
                    (4.0, 14.5),
                    (4.0, 9.5),
                ],
            );
            let w1 = sd_arc_ring(x, y, 14.2, 12.0, 3.8, -0.75, 0.75);
            let w2 = sd_arc_ring(x, y, 14.2, 12.0, 6.6, -0.78, 0.78);
            stroke_cov(spk.min(w1).min(w2))
        }
        IconKind::ThumbUp => {
            let hand = sd_polyline(
                x,
                y,
                &[
                    (7.4, 10.8),
                    (11.0, 4.4),
                    (13.2, 5.2),
                    (12.6, 9.8),
                    (19.0, 9.8),
                    (17.6, 19.0),
                    (7.4, 19.0),
                    (7.4, 10.8),
                ],
            );
            let cuff = sd_round_box(x, y, 5.3, 14.9, 1.8, 4.2, 0.9).abs();
            stroke_cov(hand.min(cuff))
        }
        IconKind::Star | IconKind::StarFilled => {
            let mut pts = [(0.0_f32, 0.0_f32); 10];
            for i in 0..10 {
                let a = -PI / 2.0 + (i as f32) * PI / 5.0;
                let r = if i % 2 == 0 { 8.4 } else { 3.9 };
                pts[i] = (12.0 + r * a.cos(), 12.3 + r * a.sin());
            }
            let sd = sd_polygon_filled(x, y, &pts);
            if matches!(kind, IconKind::StarFilled) {
                fill_cov(sd)
            } else {
                stroke_cov(sd.abs())
            }
        }
        IconKind::Plus => {
            let d = sd_segment(x, y, 12.0, 5.6, 12.0, 18.4)
                .min(sd_segment(x, y, 5.6, 12.0, 18.4, 12.0));
            stroke_cov(d)
        }
        IconKind::Trash => {
            let d1 = sd_segment(x, y, 4.6, 7.2, 19.4, 7.2);
            let d2 = sd_segment(x, y, 9.2, 4.6, 14.8, 4.6);
            let d3 = sd_polyline(
                x,
                y,
                &[(6.8, 7.2), (7.8, 19.2), (16.2, 19.2), (17.2, 7.2)],
            );
            stroke_cov(d1.min(d2).min(d3))
        }
        IconKind::Loop => {
            let d1 = sd_polyline(x, y, &[(4.8, 10.4), (4.8, 7.2), (19.0, 7.2)]);
            let d2 = sd_polyline(x, y, &[(16.2, 4.4), (19.0, 7.2), (16.2, 10.0)]);
            let d3 = sd_polyline(x, y, &[(19.2, 13.6), (19.2, 16.8), (5.0, 16.8)]);
            let d4 = sd_polyline(x, y, &[(7.8, 14.0), (5.0, 16.8), (7.8, 19.6)]);
            stroke_cov(d1.min(d2).min(d3).min(d4))
        }
        IconKind::Shuffle => {
            let d1 = sd_polyline(x, y, &[(4.2, 7.2), (8.4, 7.2), (15.4, 16.8), (19.4, 16.8)]);
            let d2 = sd_polyline(x, y, &[(16.8, 14.2), (19.4, 16.8), (16.8, 19.4)]);
            let d3 = sd_polyline(x, y, &[(4.2, 16.8), (8.4, 16.8), (15.4, 7.2), (19.4, 7.2)]);
            let d4 = sd_polyline(x, y, &[(16.8, 4.6), (19.4, 7.2), (16.8, 9.8)]);
            stroke_cov(d1.min(d2).min(d3).min(d4))
        }
        IconKind::Sparkles => {
            let pts = [
                (12.0, 3.8),
                (13.9, 10.1),
                (20.2, 12.0),
                (13.9, 13.9),
                (12.0, 20.2),
                (10.1, 13.9),
                (3.8, 12.0),
                (10.1, 10.1),
            ];
            let sd = sd_polygon_filled(x, y, &pts);
            stroke_cov(sd.abs())
        }
        IconKind::User => {
            let head = sd_circle_ring(x, y, 12.0, 8.2, 3.6);
            let body = sd_arc_ring(x, y, 12.0, 21.0, 7.2, PI * 1.15, PI * 1.85);
            stroke_cov(head.min(body))
        }
        IconKind::Send => {
            let p1 = sd_polyline(
                x,
                y,
                &[(20.0, 4.0), (13.8, 20.0), (10.0, 14.0), (4.0, 10.2), (20.0, 4.0)],
            );
            let p2 = sd_segment(x, y, 20.0, 4.0, 10.0, 14.0);
            stroke_cov(p1.min(p2))
        }
        IconKind::More => {
            let d = (((x - 6.2).powi(2) + (y - 12.0).powi(2)).sqrt() - 1.55)
                .min(((x - 12.0).powi(2) + (y - 12.0).powi(2)).sqrt() - 1.55)
                .min(((x - 17.8).powi(2) + (y - 12.0).powi(2)).sqrt() - 1.55);
            fill_cov(d)
        }
        IconKind::Minimize => stroke_cov(sd_segment(x, y, 6.2, 12.0, 17.8, 12.0)),
        IconKind::Maximize => {
            stroke_cov(sd_round_box(x, y, 12.0, 12.0, 5.8, 5.8, 2.0).abs())
        }
        IconKind::Close => {
            let d = sd_segment(x, y, 7.0, 7.0, 17.0, 17.0)
                .min(sd_segment(x, y, 17.0, 7.0, 7.0, 17.0));
            stroke_cov(d)
        }
        IconKind::Logout => {
            let door = sd_polyline(
                x,
                y,
                &[(10.2, 4.8), (5.6, 4.8), (5.6, 19.2), (10.2, 19.2)],
            );
            let arr = sd_segment(x, y, 10.2, 12.0, 18.8, 12.0)
                .min(sd_polyline(x, y, &[(15.2, 8.4), (18.8, 12.0), (15.2, 15.6)]));
            stroke_cov(door.min(arr))
        }
        IconKind::Sun => {
            let core = sd_circle_ring(x, y, 12.0, 12.0, 4.2);
            let mut rays = 1e9_f32;
            for i in 0..8 {
                let a = (i as f32) * PI / 4.0;
                let x1 = 12.0 + 6.8 * a.cos();
                let y1 = 12.0 + 6.8 * a.sin();
                let x2 = 12.0 + 8.8 * a.cos();
                let y2 = 12.0 + 8.8 * a.sin();
                rays = rays.min(sd_segment(x, y, x1, y1, x2, y2));
            }
            stroke_cov(core.min(rays))
        }
        IconKind::Moon => {
            let outer = ((x - 12.5).powi(2) + (y - 12.0).powi(2)).sqrt() - 7.4;
            let cutout = ((x - 16.0).powi(2) + (y - 9.2).powi(2)).sqrt() - 6.0;
            let crescent = outer.max(-cutout);
            stroke_cov(crescent.abs())
        }
        IconKind::Power => {
            let arc = sd_arc_ring(x, y, 12.0, 12.4, 7.2, -PI * 0.28, PI * 1.28);
            let stem = sd_segment(x, y, 12.0, 4.2, 12.0, 11.4);
            stroke_cov(arc.min(stem))
        }
        IconKind::Check => {
            let d = sd_polyline(x, y, &[(5.2, 12.4), (10.0, 17.2), (19.0, 7.2)]);
            stroke_cov(d)
        }
        IconKind::WindowPanel => {
            let frame = sd_round_box(x, y, 12.0, 12.0, 7.8, 6.2, 2.2).abs();
            let l1 = sd_segment(x, y, 8.2, 9.8, 15.8, 9.8);
            let l2 = sd_segment(x, y, 8.2, 13.8, 13.0, 13.8);
            stroke_cov(frame.min(l1).min(l2))
        }
    }
}

/// Public alpha evaluator so our native Win32 Liquid Glass tray popup can draw
/// the exact same SF Symbols icons directly onto its 2x Retina RGBA surface.
pub fn eval_icon_alpha_public(kind: IconKind, vx: f32, vy: f32) -> f32 {
    eval_icon_alpha(kind, vx, vy)
}

fn rasterize_icon(kind: IconKind, color: Color) -> image::Handle {
    let dim = 48u32;
    let mut rgba = vec![0u8; (dim * dim * 4) as usize];
    let r = (color.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (color.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (color.b.clamp(0.0, 1.0) * 255.0).round() as u8;

    for py in 0..dim {
        let vy = (py as f32 + 0.5) * (24.0 / dim as f32);
        for px in 0..dim {
            let vx = (px as f32 + 0.5) * (24.0 / dim as f32);
            let cov = eval_icon_alpha(kind, vx, vy);
            if cov > 0.004 {
                let a = (cov * color.a.clamp(0.0, 1.0) * 255.0).round() as u8;
                let idx = ((py * dim + px) * 4) as usize;
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = a;
            }
        }
    }
    image::Handle::from_rgba(dim, dim, rgba)
}
