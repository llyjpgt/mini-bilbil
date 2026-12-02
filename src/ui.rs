#![allow(dead_code)]
use crate::config::GlassTier;
use ::image::imageops::FilterType;
use iced::gradient::{ColorStop, Linear};
use iced::widget::{
    button, canvas, container, image, row, scrollable, slider, stack, text, text_input, Space,
};
use iced::{
    Alignment, Background, Border, Color, Degrees, Element, Font, Length, Point, Rectangle,
    Renderer, Size, Theme,
};
use qrcode::QrCode;
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

// ============================================================================
// Typography Helpers (Georgia Serif for pure Latin brand + Noto Sans SC default + Mono for pure ASCII digits)
// ============================================================================
pub fn editorial_latin_serif() -> Font {
    Font::with_name("Georgia")
}

pub fn editorial_mono() -> Font {
    Font::MONOSPACE
}

// ============================================================================
// CubicEase EaseOut Motion Engine (170ms tabs / 190ms page enter, 0% idle cost)
// ============================================================================
#[derive(Debug, Clone)]
pub struct SmoothAnim {
    from: f32,
    to: f32,
    started: Instant,
    dur_ms: f32,
}

impl SmoothAnim {
    pub fn settled(val: f32) -> Self {
        Self {
            from: val,
            to: val,
            started: Instant::now(),
            dur_ms: 0.0,
        }
    }

    pub fn value(&self) -> f32 {
        if self.dur_ms <= 0.0 || (self.to - self.from).abs() < 0.001 {
            return self.to;
        }
        let elapsed = self.started.elapsed().as_secs_f32() * 1000.0;
        let t = (elapsed / self.dur_ms).clamp(0.0, 1.0);
        // CubicEase EaseOut: 1 - (1 - t)^3
        let eased = 1.0 - (1.0 - t).powi(3);
        self.from + (self.to - self.from) * eased
    }

    pub fn is_active(&self) -> bool {
        if self.dur_ms <= 0.0 || (self.to - self.from).abs() < 0.001 {
            return false;
        }
        (self.started.elapsed().as_secs_f32() * 1000.0) < self.dur_ms
    }

    pub fn animate_to(&mut self, target: f32, dur_ms: f32) {
        let cur = self.value();
        if (cur - target).abs() < 0.05 {
            self.from = target;
            self.to = target;
            self.dur_ms = 0.0;
            return;
        }
        self.from = cur;
        self.to = target;
        self.started = Instant::now();
        self.dur_ms = dur_ms;
    }

    pub fn trigger_from(&mut self, start: f32, end: f32, dur_ms: f32) {
        self.from = start;
        self.to = end;
        self.started = Instant::now();
        self.dur_ms = dur_ms;
    }
}

// ============================================================================
// Claude Warm-Canvas Editorial Palette (exact tokens from Claude-design-analysis)
// ============================================================================
const fn rgb_u8(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

const fn rgba_u8(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::from_rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a)
}

// Shared brand & semantic tokens
pub const CORAL_PRIMARY: Color = rgb_u8(0xCC, 0x78, 0x5C); // #cc785c
pub const CORAL_ACTIVE: Color = rgb_u8(0xA9, 0x58, 0x3E); // #a9583e
pub const ACCENT_TEAL: Color = rgb_u8(0x5D, 0xB8, 0xA6); // #5db8a6
pub const ACCENT_AMBER: Color = rgb_u8(0xE8, 0xA5, 0x5A); // #e8a55a
pub const SEMANTIC_SUCCESS: Color = rgb_u8(0x5D, 0xB8, 0x72); // #5db872
pub const SEMANTIC_ERROR: Color = rgb_u8(0xC6, 0x45, 0x45); // #c64545

// Cream surface ramp (Light Mode)
pub const CREAM_CANVAS: Color = rgb_u8(0xFA, 0xF9, 0xF5); // #faf9f5
pub const CREAM_SOFT: Color = rgb_u8(0xF5, 0xF0, 0xE8); // #f5f0e8
pub const CREAM_CARD: Color = rgb_u8(0xEF, 0xE9, 0xDE); // #efe9de
pub const CREAM_STRONG: Color = rgb_u8(0xE8, 0xE0, 0xD2); // #e8e0d2
pub const CREAM_HAIRLINE: Color = rgb_u8(0xE6, 0xDF, 0xD8); // #e6dfd8
pub const CREAM_HAIRLINE_SOFT: Color = rgb_u8(0xEB, 0xE6, 0xDF); // #ebe6df

// Dark warm-espresso surface ramp (Dark Mode & Featured Dark Showcase Cards)
pub const DARK_SURFACE: Color = rgb_u8(0x18, 0x17, 0x15); // #181715
pub const DARK_SOFT: Color = rgb_u8(0x1F, 0x1E, 0x1B); // #1f1e1b
pub const DARK_ELEVATED: Color = rgb_u8(0x25, 0x23, 0x20); // #252320
pub const DARK_HAIRLINE: Color = rgb_u8(0x31, 0x2E, 0x2A); // warm subtle dark hairline
pub const ON_DARK: Color = CREAM_CANVAS; // #faf9f5
pub const ON_DARK_SOFT: Color = rgb_u8(0xA0, 0x9D, 0x96); // #a09d96

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub light: bool,
    pub tier: GlassTier,
    pub accent: Color,
    pub accent_active: Color,
    pub accent_soft: Color,
    pub accent_rim: Color,
    pub status_teal: Color,
    pub status_green: Color,
    pub status_red: Color,
    pub ink_primary: Color,
    pub ink_body: Color,
    pub ink_secondary: Color,
    pub ink_tertiary: Color,
    pub surface_soft: Color,
    pub surface_card: Color,
    pub surface_strong: Color,
    pub hairline: Color,
    pub hero_play_icon: Color,
}

impl Palette {
    pub fn for_mode(light: bool, tier: GlassTier) -> Self {
        if light {
            Self {
                light: true,
                tier,
                accent: CORAL_PRIMARY,
                accent_active: CORAL_ACTIVE,
                accent_soft: rgba_u8(0xCC, 0x78, 0x5C, 0.12),
                accent_rim: rgba_u8(0xCC, 0x78, 0x5C, 0.45),
                status_teal: ACCENT_TEAL,
                status_green: SEMANTIC_SUCCESS,
                status_red: SEMANTIC_ERROR,
                ink_primary: rgb_u8(0x14, 0x14, 0x13), // #141413
                ink_body: rgb_u8(0x3D, 0x3D, 0x3A),    // #3d3d3a
                ink_secondary: rgb_u8(0x6C, 0x6A, 0x64), // #6c6a64
                ink_tertiary: rgb_u8(0x8E, 0x8B, 0x82), // #8e8b82
                surface_soft: CREAM_SOFT,
                surface_card: CREAM_CARD,
                surface_strong: CREAM_STRONG,
                hairline: CREAM_HAIRLINE,
                hero_play_icon: Color::WHITE,
            }
        } else {
            Self {
                light: false,
                tier,
                accent: CORAL_PRIMARY,
                accent_active: CORAL_ACTIVE,
                accent_soft: rgba_u8(0xCC, 0x78, 0x5C, 0.16),
                accent_rim: rgba_u8(0xCC, 0x78, 0x5C, 0.55),
                status_teal: ACCENT_TEAL,
                status_green: SEMANTIC_SUCCESS,
                status_red: rgb_u8(0xE0, 0x63, 0x5C),
                ink_primary: ON_DARK,                  // #faf9f5
                ink_body: rgb_u8(0xD8, 0xD4, 0xCC),
                ink_secondary: ON_DARK_SOFT,           // #a09d96
                ink_tertiary: rgb_u8(0x7B, 0x78, 0x71),
                surface_soft: DARK_SOFT,
                surface_card: DARK_ELEVATED,
                surface_strong: rgb_u8(0x2F, 0x2C, 0x28),
                hairline: DARK_HAIRLINE,
                hero_play_icon: Color::WHITE,
            }
        }
    }
}

/// Strip Emoji, supplementary-plane pictographs, math fancy glyphs, dingbats, and invisible
/// variation selectors that Noto Sans SC cannot render, preventing any □/☒ tofu boxes in UI text!
pub fn sanitize_display_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        let cp = ch as u32;
        let ok = match cp {
            // Standard printable ASCII
            0x0020..=0x007E => true,
            // Common Latin accents / punctuation / bullets / dashes / quotes / arrows
            0x00A0..=0x024F => true,
            0x2010..=0x2027 => true, // –, —, ‘, ’, “, ”, •, …
            0x2030..=0x205E => true,
            0x2190..=0x2199 => true, // ← ↑ → ↓
            0x21B3 => true,          // ↳
            0x25CB | 0x25CF => true,
            // CJK punctuation, Hiragana, Katakana, Bopomofo, Hangul, CJK Unified Ideographs, Fullwidth forms
            0x3000..=0x303F => true, // CJK punctuation 《》【】、。
            0x3040..=0x30FF => true, // Japanese Kana
            0x3100..=0x312F => true,
            0x3400..=0x4DBF => true, // CJK Extension A
            0x4E00..=0x9FFF => true, // CJK Unified Ideographs
            0xAC00..=0xD7AF => true, // Korean Hangul
            0xF900..=0xFAFF => true, // CJK Compatibility Ideographs
            0xFF01..=0xFF60 => true, // Fullwidth ASCII & punctuation （），！？：
            0xFFE0..=0xFFE6 => true, // Fullwidth currency/symbols
            _ => false,
        };
        if !ok {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim_end().to_string()
}

/// Sanitize and truncate text cleanly by visual width (CJK char = 2 units, ASCII = 1 unit) with ellipsis.
pub fn truncate_visual(s: &str, max_units: usize) -> String {
    let clean = sanitize_display_text(s);
    let mut used = 0usize;
    let mut out = String::new();
    let mut truncated = false;
    for ch in clean.chars() {
        let w = if (ch as u32) > 0x2E7F { 2 } else { 1 };
        if used + w > max_units {
            truncated = true;
            break;
        }
        out.push(ch);
        used += w;
    }
    if truncated {
        out.push('…');
    }
    out
}

// ============================================================================
// Cover LRU Cache + True Rounded Anti-Aliased 16:9 Cover Decoder
// ============================================================================
pub struct CoverCache {
    map: HashMap<String, image::Handle>,
    order: VecDeque<String>,
    max_entries: usize,
}

impl CoverCache {
    pub fn new(max_entries: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            max_entries,
        }
    }

    pub fn get(&self, url: &str) -> Option<&image::Handle> {
        self.map.get(url)
    }

    pub fn contains(&self, url: &str) -> bool {
        self.map.contains_key(url)
    }

    pub fn insert(&mut self, url: String, handle: image::Handle) {
        if self.map.contains_key(&url) {
            return;
        }
        if self.order.len() >= self.max_entries {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
        self.order.push_back(url.clone());
        self.map.insert(url, handle);
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}

/// Decode cover bytes into crisp rounded RGBA thumbnail with smooth anti-aliased corners.
pub fn decode_rounded_thumbnail(bytes: &[u8], w: u32, h: u32, r: f32) -> Option<(u32, u32, Vec<u8>)> {
    let img = ::image::load_from_memory(bytes).ok()?;
    let resized = img.resize_to_fill(w, h, FilterType::Triangle);
    let mut rgba = resized.to_rgba8();

    let fw = w as f32;
    let fh = h as f32;
    for y in 0..h {
        for x in 0..w {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let cx = fx.clamp(r, fw - r);
            let cy = fy.clamp(r, fh - r);
            let dx = fx - cx;
            let dy = fy - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist >= r + 0.75 {
                rgba.get_pixel_mut(x, y)[3] = 0;
            } else if dist > r - 0.75 {
                let coverage = ((r + 0.75 - dist) / 1.5).clamp(0.0, 1.0);
                let p = rgba.get_pixel_mut(x, y);
                p[3] = ((p[3] as f32) * coverage) as u8;
            }
        }
    }

    Some((w, h, rgba.into_raw()))
}

/// Decode avatar bytes into a crisp circular anti-aliased RGBA image (tiny ~36 KB for 96x96!).
pub fn decode_circular_avatar(bytes: &[u8], size: u32) -> Option<(u32, u32, Vec<u8>)> {
    let img = ::image::load_from_memory(bytes).ok()?;
    let resized = img.resize_to_fill(size, size, FilterType::Lanczos3);
    let mut rgba = resized.to_rgba8();
    let center = size as f32 * 0.5;
    let radius = center - 0.75;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - center;
            let dy = y as f32 + 0.5 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist >= radius + 0.75 {
                rgba.get_pixel_mut(x, y)[3] = 0;
            } else if dist > radius - 0.75 {
                let cov = ((radius + 0.75 - dist) / 1.5).clamp(0.0, 1.0);
                let p = rgba.get_pixel_mut(x, y);
                p[3] = ((p[3] as f32) * cov) as u8;
            }
        }
    }
    Some((size, size, rgba.into_raw()))
}

pub fn render_qr_handle(url: &str) -> Option<image::Handle> {
    let code = QrCode::new(url.as_bytes()).ok()?;
    let width = code.width();
    let quiet = 4usize;
    let scale = 5usize;
    let total = (width + quiet * 2) * scale;
    // Warm cream quiet zone matching #FAF9F5
    let mut rgba = vec![0u8; total * total * 4];
    for px in rgba.chunks_exact_mut(4) {
        px[0] = 0xFA;
        px[1] = 0xF9;
        px[2] = 0xF5;
        px[3] = 255;
    }

    for y in 0..width {
        for x in 0..width {
            if matches!(code[(x, y)], qrcode::Color::Dark) {
                for dy in 0..scale {
                    for dx in 0..scale {
                        let px = (x + quiet) * scale + dx;
                        let py = (y + quiet) * scale + dy;
                        let idx = (py * total + px) * 4;
                        rgba[idx] = 0x14;
                        rgba[idx + 1] = 0x14;
                        rgba[idx + 2] = 0x13;
                        rgba[idx + 3] = 255;
                    }
                }
            }
        }
    }
    Some(image::Handle::from_rgba(total as u32, total as u32, rgba))
}

// ============================================================================
// Animated 3-bar Equalizer (Coral #CC785C)
// ============================================================================
pub struct WaveformIndicator {
    pub phase: f32,
    pub playing: bool,
    pub color: Color,
}

impl<Message> canvas::Program<Message> for WaveformIndicator {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let bar_w = 2.4_f32;
        let gap = 2.0_f32;
        let total_w = bar_w * 3.0 + gap * 2.0;
        let start_x = (bounds.width - total_w) * 0.5;
        let max_h = bounds.height - 2.0;

        let heights = if self.playing {
            [
                0.30 + 0.65 * ((self.phase * 4.2).sin() * 0.5 + 0.5),
                0.35 + 0.65 * ((self.phase * 5.6 + 1.4).sin() * 0.5 + 0.5),
                0.28 + 0.65 * ((self.phase * 3.8 + 2.8).sin() * 0.5 + 0.5),
            ]
        } else {
            [0.32, 0.55, 0.38]
        };

        for (i, h_ratio) in heights.iter().enumerate() {
            let bh = (max_h * h_ratio).max(3.0);
            let x = start_x + (i as f32) * (bar_w + gap);
            let y = bounds.height - bh - 1.0;
            let path = canvas::Path::rounded_rectangle(
                Point::new(x, y),
                Size::new(bar_w, bh),
                1.2.into(),
            );
            frame.fill(&path, self.color);
        }

        vec![frame.into_geometry()]
    }
}

// ============================================================================
// Claude Category Tab Rail with 170ms CubicEase Sliding Active Tab (rounded.md = 8px)
// ============================================================================
pub fn sliding_segmented<'a, M: Clone + 'a>(
    labels: &[String],
    selected_idx: usize,
    anim_index: f32,
    seg_w: f32,
    height: f32,
    font_size: f32,
    p: Palette,
    on_select: impl Fn(usize) -> M + 'a,
) -> Element<'a, M> {
    let pad = 3.0_f32;
    let total_w = seg_w * (labels.len() as f32) + pad * 2.0;
    let pill_h = height - pad * 2.0;
    let max_offset = (labels.len().saturating_sub(1) as f32) * seg_w;
    let offset_x = (anim_index * seg_w).clamp(0.0, max_offset);

    let pill = container(Space::new(Length::Fixed(seg_w), Length::Fixed(pill_h)))
        .style(editorial_active_tab_pill(p.light));

    let slider_layer = container(
        row![Space::with_width(Length::Fixed(offset_x)), pill].align_y(Alignment::Center),
    )
    .width(Length::Fixed(total_w))
    .height(Length::Fixed(height))
    .padding(pad);

    let mut btns = row![].align_y(Alignment::Center);
    for (i, label) in labels.iter().enumerate() {
        let active = i == selected_idx;
        let btn = button(
            container(
                text(label.clone())
                    .size(font_size)
                    .color(if active { p.ink_primary } else { p.ink_secondary }),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
        )
        .width(Length::Fixed(seg_w))
        .height(Length::Fixed(pill_h))
        .padding(0)
        .style(transparent_seg_hit_btn(p.light, active))
        .on_press(on_select(i));
        btns = btns.push(btn);
    }

    let hit_layer = container(btns)
        .width(Length::Fixed(total_w))
        .height(Length::Fixed(height))
        .padding(pad);

    container(stack![slider_layer, hit_layer])
        .width(Length::Fixed(total_w))
        .height(Length::Fixed(height))
        .style(editorial_tab_track_style(p.light))
        .into()
}

pub fn editorial_tab_track_style(light: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(if light {
            CREAM_SOFT // #f5f0e8
        } else {
            DARK_SOFT // #1f1e1b
        })),
        border: Border {
            color: if light { CREAM_HAIRLINE } else { DARK_HAIRLINE },
            width: 1.0,
            radius: 10.0.into(),
        },
        ..Default::default()
    }
}

pub fn editorial_active_tab_pill(light: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(if light {
            CREAM_CARD // #efe9de (exact Claude category-tab-active!)
        } else {
            DARK_ELEVATED // #252320
        })),
        border: Border {
            color: if light {
                rgb_u8(0xDF, 0xD6, 0xC8)
            } else {
                rgb_u8(0x3D, 0x39, 0x33)
            },
            width: 1.0,
            radius: 7.0.into(),
        },
        ..Default::default()
    }
}

fn transparent_seg_hit_btn(
    light: bool,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = if !active && matches!(status, button::Status::Hovered) {
            if light {
                rgba_u8(0xE8, 0xE0, 0xD2, 0.55)
            } else {
                rgba_u8(0x25, 0x23, 0x20, 0.55)
            }
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                radius: 7.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

// ============================================================================
// Warm-Canvas Editorial Window Sheet (3-tier opacity over Win11 DWM Acrylic)
// ============================================================================
pub fn unified_glass_sheet(light: bool, tier: GlassTier) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        // Regular stays rich unmistakable Claude warm cream (#FAF9F5) / espresso (#181715);
        // Clear opens up subtle frosted translucency; Tinted is 100% solid editorial paper.
        let alpha: f32 = match tier {
            GlassTier::Clear => if light { 0.84 } else { 0.82 },
            GlassTier::Regular => if light { 0.96 } else { 0.95 },
            GlassTier::Tinted => 1.0,
        };

        let bg = if light {
            rgba_u8(0xFA, 0xF9, 0xF5, alpha) // #faf9f5
        } else {
            rgba_u8(0x18, 0x17, 0x15, alpha) // #181715
        };

        // Radius 0 fills 100% edge-to-edge into Win11 DWM DWMWCP_ROUND clip -> ZERO white corners!
        container::Style {
            background: Some(Background::Color(bg)),
            ..Default::default()
        }
    }
}

/// Subtle warm top candlelight micro-sheen (preserves editorial cream tone).
pub fn top_sheen_style(light: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let top = if light {
            rgba_u8(0xFF, 0xFD, 0xF8, 0.28)
        } else {
            rgba_u8(0xFA, 0xF9, 0xF5, 0.045)
        };
        let grad = Linear::new(Degrees(180.0)).add_stops([
            ColorStop {
                offset: 0.0,
                color: top,
            },
            ColorStop {
                offset: 1.0,
                color: Color::TRANSPARENT,
            },
        ]);
        container::Style {
            background: Some(Background::Gradient(iced::Gradient::Linear(grad))),
            ..Default::default()
        }
    }
}

/// Soft warm editorial surface band (used for integrated bottom player dock & subtle panels).
pub fn dock_surface_style(light: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(if light {
            rgba_u8(0xF5, 0xF0, 0xE8, 0.88) // surface-soft #f5f0e8
        } else {
            rgba_u8(0x1F, 0x1E, 0x1B, 0.92) // surface-dark-soft #1f1e1b
        })),
        ..Default::default()
    }
}

/// Signature Claude Dark Product Showcase Card (#181715) — stays dark even on Cream Canvas!
/// Delivers the signature cream-to-dark pacing rhythm on the Now Playing page.
pub fn dark_product_card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(DARK_SURFACE)), // #181715
        border: Border {
            color: DARK_HAIRLINE,
            width: 1.0,
            radius: 12.0.into(), // rounded.lg
        },
        ..Default::default()
    }
}

/// Standard warm editorial content card (`feature-card`: #EFE9DE on light, #1F1E1B on dark).
pub fn hero_glass_panel(light: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(if light {
            CREAM_CARD // #efe9de
        } else {
            DARK_SOFT // #1f1e1b
        })),
        border: Border {
            color: if light { CREAM_HAIRLINE } else { DARK_HAIRLINE },
            width: 1.0,
            radius: 12.0.into(), // rounded.lg
        },
        ..Default::default()
    }
}

pub fn segmented_track_style(light: bool) -> impl Fn(&Theme) -> container::Style {
    editorial_tab_track_style(light)
}

/// Claude `text-input` shell: rounded.md (8px), warm canvas bg, 1px #e6dfd8 hairline.
pub fn search_shell_style(light: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(if light {
            CREAM_CANVAS
        } else {
            DARK_SOFT
        })),
        border: Border {
            color: if light { CREAM_HAIRLINE } else { DARK_HAIRLINE },
            width: 1.0,
            radius: 8.0.into(), // rounded.md
        },
        ..Default::default()
    }
}

/// Claude `badge-pill` (#EFE9DE) or `badge-coral` (#CC785C)
pub fn badge_pill_style(light: bool, coral: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        if coral {
            container::Style {
                background: Some(Background::Color(CORAL_PRIMARY)),
                border: Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        } else {
            container::Style {
                background: Some(Background::Color(if light {
                    CREAM_CARD
                } else {
                    DARK_ELEVATED
                })),
                border: Border {
                    color: if light { CREAM_HAIRLINE } else { DARK_HAIRLINE },
                    width: 1.0,
                    radius: 999.0.into(),
                },
                ..Default::default()
            }
        }
    }
}

pub fn video_stage_style(_light: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(DARK_SURFACE)),
        border: Border {
            color: DARK_HAIRLINE,
            width: 1.0,
            radius: 12.0.into(), // rounded.lg
        },
        ..Default::default()
    }
}

pub fn hairline_style(light: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(if light {
            CREAM_HAIRLINE
        } else {
            DARK_HAIRLINE
        })),
        ..Default::default()
    }
}

/// Warm Coral Avatar Circle (#CC785C)
pub fn avatar_badge_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(CORAL_PRIMARY)),
        border: Border {
            color: rgba_u8(0xA9, 0x58, 0x3E, 0.35),
            width: 1.0,
            radius: 999.0.into(),
        },
        ..Default::default()
    }
}

pub fn thumb_placeholder_style(light: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(if light {
            CREAM_STRONG
        } else {
            DARK_ELEVATED
        })),
        border: Border {
            color: if light { CREAM_HAIRLINE } else { DARK_HAIRLINE },
            width: 1.0,
            radius: 10.0.into(),
        },
        ..Default::default()
    }
}

// ============================================================================
// Claude Editorial Buttons (Color-block first, 8px buttons, 12px cards, Coral CTA)
// ============================================================================

/// Warm editorial cover card container (`surface-card` #EFE9DE / #1F1E1B, 12px radius, coral border when playing)
pub fn editorial_card_box(light: bool, is_playing: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(if is_playing {
            if light {
                rgba_u8(0xCC, 0x78, 0x5C, 0.11)
            } else {
                rgba_u8(0xCC, 0x78, 0x5C, 0.14)
            }
        } else if light {
            CREAM_CARD
        } else {
            DARK_SOFT
        })),
        border: Border {
            color: if is_playing {
                CORAL_PRIMARY
            } else if light {
                CREAM_HAIRLINE_SOFT
            } else {
                DARK_HAIRLINE
            },
            width: if is_playing { 1.25 } else { 1.0 },
            radius: 12.0.into(), // rounded.lg
        },
        ..Default::default()
    }
}

/// Transparent hit target inside an editorial card (cover + title play action)
pub fn transparent_card_play_btn(light: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, status| {
        let bg = match status {
            button::Status::Hovered => {
                if light {
                    rgba_u8(0xE8, 0xE0, 0xD2, 0.45)
                } else {
                    rgba_u8(0x25, 0x23, 0x20, 0.55)
                }
            }
            button::Status::Pressed => {
                if light {
                    rgba_u8(0xDF, 0xD5, 0xC5, 0.65)
                } else {
                    rgba_u8(0x2F, 0x2C, 0x28, 0.70)
                }
            }
            _ => Color::TRANSPARENT,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: p.ink_primary,
            border: Border {
                radius: 8.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

/// Claude inline author link button (subtle muted text -> shifts to warm Coral #CC785C on hover!)
pub fn inline_author_link_btn(
    light: bool,
    on_dark: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let base_txt = if on_dark { ON_DARK_SOFT } else { p.ink_secondary };
        button::Style {
            background: Some(Background::Color(if hovered {
                rgba_u8(0xCC, 0x78, 0x5C, 0.12)
            } else {
                Color::TRANSPARENT
            })),
            text_color: if hovered { CORAL_PRIMARY } else { base_txt },
            border: Border {
                radius: 5.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

/// Warm editorial cover card (`surface-card` #EFE9DE / #1F1E1B, 12px radius, coral border when playing)
pub fn cover_card_btn(
    light: bool,
    is_playing: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, status| {
        let bg = if is_playing {
            if light {
                rgba_u8(0xCC, 0x78, 0x5C, 0.11)
            } else {
                rgba_u8(0xCC, 0x78, 0x5C, 0.14)
            }
        } else {
            match status {
                button::Status::Hovered => if light { CREAM_STRONG } else { DARK_ELEVATED },
                button::Status::Pressed => {
                    if light {
                        rgb_u8(0xDF, 0xD5, 0xC5)
                    } else {
                        rgb_u8(0x2F, 0x2C, 0x28)
                    }
                }
                _ => if light { CREAM_CARD } else { DARK_SOFT },
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: p.ink_primary,
            border: Border {
                color: if is_playing {
                    CORAL_PRIMARY
                } else if light {
                    CREAM_HAIRLINE_SOFT
                } else {
                    DARK_HAIRLINE
                },
                width: if is_playing { 1.25 } else { 1.0 },
                radius: 12.0.into(), // rounded.lg
            },
            ..Default::default()
        }
    }
}

/// Queue row / flat list item button
pub fn editorial_list_row_btn(
    light: bool,
    is_playing: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, status| {
        let bg = if is_playing {
            p.accent_soft
        } else {
            match status {
                button::Status::Hovered => if light { CREAM_CARD } else { DARK_SOFT },
                button::Status::Pressed => if light { CREAM_STRONG } else { DARK_ELEVATED },
                _ => Color::TRANSPARENT,
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: p.ink_primary,
            border: Border {
                color: if is_playing {
                    p.accent_rim
                } else {
                    Color::TRANSPARENT
                },
                width: if is_playing { 1.0 } else { 0.0 },
                radius: 8.0.into(), // rounded.md
            },
            ..Default::default()
        }
    }
}

/// Signature Claude `button-primary` (Coral #CC785C, white text, rounded.md 8px, active #A9583E)
pub fn button_primary_coral() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = match status {
            button::Status::Hovered | button::Status::Pressed => CORAL_ACTIVE,
            button::Status::Disabled => CREAM_HAIRLINE,
            _ => CORAL_PRIMARY,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::WHITE,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 8.0.into(), // rounded.md
            },
            ..Default::default()
        }
    }
}

/// Claude `button-secondary` (Warm canvas/dark with 1px hairline border, rounded.md 8px)
pub fn glass_capsule_btn(
    light: bool,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, status| {
        if active {
            let bg = match status {
                button::Status::Hovered | button::Status::Pressed => CORAL_ACTIVE,
                _ => CORAL_PRIMARY,
            };
            return button::Style {
                background: Some(Background::Color(bg)),
                text_color: Color::WHITE,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 8.0.into(),
                },
                ..Default::default()
            };
        }
        let bg = match status {
            button::Status::Hovered => if light { CREAM_CARD } else { DARK_ELEVATED },
            button::Status::Pressed => if light { CREAM_STRONG } else { p.surface_strong },
            _ => if light { CREAM_CANVAS } else { DARK_SOFT },
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: p.ink_primary,
            border: Border {
                color: if light { CREAM_HAIRLINE } else { DARK_HAIRLINE },
                width: 1.0,
                radius: 8.0.into(), // rounded.md
            },
            ..Default::default()
        }
    }
}

/// Claude `button-secondary-on-dark` (#252320 on #181715 dark hero cards, never inverts to white!)
pub fn button_secondary_on_dark(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        if active {
            let bg = match status {
                button::Status::Hovered | button::Status::Pressed => CORAL_ACTIVE,
                _ => CORAL_PRIMARY,
            };
            return button::Style {
                background: Some(Background::Color(bg)),
                text_color: Color::WHITE,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 8.0.into(),
                },
                ..Default::default()
            };
        }
        let bg = match status {
            button::Status::Hovered => rgb_u8(0x30, 0x2D, 0x29),
            button::Status::Pressed => rgb_u8(0x3B, 0x37, 0x32),
            _ => DARK_ELEVATED, // #252320
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: ON_DARK, // #faf9f5
            border: Border {
                color: DARK_HAIRLINE,
                width: 1.0,
                radius: 8.0.into(), // rounded.md
            },
            ..Default::default()
        }
    }
}

/// Claude `category-tab` / `category-tab-active` (rounded.md 8px)
pub fn segment_pill_btn(
    light: bool,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, status| {
        let bg = if active {
            if light {
                CREAM_CARD
            } else {
                DARK_ELEVATED
            }
        } else if matches!(status, button::Status::Hovered) {
            if light {
                rgba_u8(0xE8, 0xE0, 0xD2, 0.65)
            } else {
                rgba_u8(0x25, 0x23, 0x20, 0.65)
            }
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active { p.ink_primary } else { p.ink_secondary },
            border: Border {
                color: if active {
                    if light {
                        rgb_u8(0xDF, 0xD6, 0xC8)
                    } else {
                        rgb_u8(0x3D, 0x39, 0x33)
                    }
                } else {
                    Color::TRANSPARENT
                },
                width: if active { 1.0 } else { 0.0 },
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    }
}

/// Claude `button-icon-circular`
pub fn ghost_circle_btn(
    light: bool,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, status| {
        let bg = if active {
            p.accent_soft
        } else if matches!(status, button::Status::Hovered) {
            if light {
                CREAM_CARD
            } else {
                DARK_ELEVATED
            }
        } else if matches!(status, button::Status::Pressed) {
            if light {
                CREAM_STRONG
            } else {
                p.surface_strong
            }
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active { p.accent } else { p.ink_primary },
            border: Border {
                color: if active {
                    p.accent_rim
                } else {
                    Color::TRANSPARENT
                },
                width: if active { 1.0 } else { 0.0 },
                radius: 999.0.into(),
            },
            ..Default::default()
        }
    }
}

/// Signature Coral Circular Primary Play/Pause Button (#CC785C -> #A9583E on press)
pub fn hero_play_btn(_light: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = match status {
            button::Status::Hovered | button::Status::Pressed => CORAL_ACTIVE,
            _ => CORAL_PRIMARY,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::WHITE,
            border: Border {
                color: rgba_u8(0xA9, 0x58, 0x3E, 0.30),
                width: 1.0,
                radius: 999.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn popover_menu_btn(
    light: bool,
    danger: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if hovered {
            if danger {
                rgba_u8(0xC6, 0x45, 0x45, 0.14)
            } else {
                CORAL_PRIMARY
            }
        } else {
            Color::TRANSPARENT
        };
        let txt = if hovered {
            if danger {
                p.status_red
            } else {
                Color::WHITE
            }
        } else if danger {
            p.status_red
        } else {
            p.ink_primary
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: txt,
            border: Border {
                radius: 8.0.into(), // rounded.md
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn window_close_btn(light: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                rgba_u8(0xC6, 0x45, 0x45, 0.15)
            } else {
                Color::TRANSPARENT
            })),
            text_color: if hovered { p.status_red } else { p.ink_secondary },
            border: Border {
                radius: 999.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

// ============================================================================
// Inputs, Sliders & Scrollbar (Claude Warm Hairline & Coral Focus)
// ============================================================================
pub fn borderless_search_input(
    light: bool,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, _status| text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 0.0.into(),
        },
        icon: p.ink_tertiary,
        placeholder: p.ink_tertiary,
        value: p.ink_primary,
        selection: p.accent_soft,
    }
}

/// Claude `text-input` + `text-input-focused` (8px radius, coral border on focus!)
pub fn glass_comment_input(
    light: bool,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    let p = Palette::for_mode(light, GlassTier::Regular);
    move |_theme, status| {
        let focused = matches!(status, text_input::Status::Focused);
        text_input::Style {
            background: Background::Color(if light { CREAM_CANVAS } else { DARK_SOFT }),
            border: Border {
                color: if focused {
                    CORAL_PRIMARY
                } else if light {
                    CREAM_HAIRLINE
                } else {
                    DARK_HAIRLINE
                },
                width: if focused { 1.25 } else { 1.0 },
                radius: 8.0.into(), // rounded.md
            },
            icon: p.ink_tertiary,
            placeholder: p.ink_tertiary,
            value: p.ink_primary,
            selection: p.accent_soft,
        }
    }
}

pub fn apple_slider(
    light: bool,
    accent_fill: Color,
) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |_theme, status| {
        let active = matches!(status, slider::Status::Hovered | slider::Status::Dragged);
        let track_bg = if light {
            CREAM_STRONG // #e8e0d2
        } else {
            rgb_u8(0x33, 0x30, 0x2B)
        };
        slider::Style {
            rail: slider::Rail {
                backgrounds: (Background::Color(accent_fill), Background::Color(track_bg)),
                width: if active { 4.0 } else { 3.0 },
                border: Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle {
                    radius: if active { 5.5 } else { 4.2 },
                },
                background: Background::Color(if light { CREAM_CANVAS } else { ON_DARK }),
                border_width: 1.25,
                border_color: if active {
                    CORAL_PRIMARY
                } else if light {
                    rgb_u8(0xB8, 0xAF, 0xA2)
                } else {
                    rgb_u8(0x52, 0x4E, 0x47)
                },
            },
        }
    }
}

pub fn slim_scrollable(light: bool) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |_theme, status| {
        let scroller_alpha = match status {
            scrollable::Status::Active => 0.22,
            scrollable::Status::Hovered { .. } => 0.42,
            scrollable::Status::Dragged { .. } => 0.60,
        };
        let scroller_color = if light {
            rgba_u8(0x6C, 0x6A, 0x64, scroller_alpha)
        } else {
            rgba_u8(0xA0, 0x9D, 0x96, scroller_alpha)
        };
        let rail = scrollable::Rail {
            background: None,
            border: Border::default(),
            scroller: scrollable::Scroller {
                color: scroller_color,
                border: Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
            },
        };
        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: rail,
            horizontal_rail: rail,
            gap: None,
        }
    }
}
