use crate::icons::{eval_icon_alpha_public, IconKind};
use cosmic_text::{Attrs, Buffer, Color as CtColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetDeviceCaps,
    GetMonitorInfoW, MonitorFromPoint, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, LOGPIXELSX,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, PostMessageW,
    RegisterClassW, SetForegroundWindow, ShowWindow, TranslateMessage, UpdateLayeredWindow,
    MSG, SW_HIDE, SW_SHOW, ULW_ALPHA, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_KEYDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

const WM_SHOW_POPUP: u32 = WM_APP + 101;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const VK_ESCAPE_CODE: usize = 0x1B;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupAction {
    ShowWindow,
    TogglePlay,
    NextTrack,
    PrevTrack,
    ToggleTheme,
    Quit,
}

#[derive(Debug, Clone)]
pub struct PopupSnapshot {
    pub track_title: String,
    pub is_playing: bool,
    pub light_mode: bool,
    pub private_ram_mb: f64,
}

#[derive(Clone)]
struct MenuEntry {
    action: PopupAction,
    icon: IconKind,
    label: String,
    hint: String,
    checked: bool,
    danger: bool,
    divider_before: bool,
}

struct LayoutMetrics {
    scale: f32,
    pad: i32,
    panel_w: i32,
    panel_h: i32,
    total_w: i32,
    total_h: i32,
    radius: f32,
    row_rects: Vec<(i32, i32, i32, i32)>, // (x, y, w, h) in total surface physical px
    header_y: i32,
    dividers_y: Vec<i32>,
}

struct ActivePopupState {
    snapshot: PopupSnapshot,
    entries: Vec<MenuEntry>,
    layout: LayoutMetrics,
    /// Cached blurred glass base (panel + overscan blur + specular rim + outer shadow), RGBA premul-free [0..255]
    base_rgba: Vec<u8>,
    hovered_idx: Option<usize>,
    win_x: i32,
    win_y: i32,
}

struct ThreadShared {
    pending_show: Option<(i32, i32, PopupSnapshot)>,
    action_tx: Sender<PopupAction>,
}

pub struct LiquidTrayPopup {
    hwnd_raw: Arc<Mutex<isize>>,
    shared: Arc<Mutex<ThreadShared>>,
    action_rx: Receiver<PopupAction>,
}

impl LiquidTrayPopup {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let hwnd_raw = Arc::new(Mutex::new(0isize));
        let shared = Arc::new(Mutex::new(ThreadShared {
            pending_show: None,
            action_tx: tx,
        }));

        let hwnd_clone = hwnd_raw.clone();
        let shared_clone = shared.clone();

        thread::spawn(move || {
            run_popup_thread(hwnd_clone, shared_clone);
        });

        Self {
            hwnd_raw,
            shared,
            action_rx: rx,
        }
    }

    pub fn show_at_cursor(&self, snapshot: PopupSnapshot) {
        let (cx, cy) = unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            (pt.x, pt.y)
        };
        if let Ok(mut g) = self.shared.lock() {
            g.pending_show = Some((cx, cy, snapshot));
        }
        let h = *self.hwnd_raw.lock().unwrap();
        if h != 0 {
            unsafe {
                let _ = PostMessageW(HWND(h as *mut c_void), WM_SHOW_POPUP, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn poll_actions(&self) -> Vec<PopupAction> {
        let mut out = Vec::new();
        while let Ok(a) = self.action_rx.try_recv() {
            out.push(a);
        }
        out
    }
}

// ============================================================================
// Thread-local Win32 Popup Host
// ============================================================================
thread_local! {
    static POPUP_CTX: std::cell::RefCell<Option<PopupRuntime>> = const { std::cell::RefCell::new(None) };
}

struct PopupRuntime {
    shared: Arc<Mutex<ThreadShared>>,
    font_sys: FontSystem,
    swash: SwashCache,
    active: Option<ActivePopupState>,
}

fn run_popup_thread(hwnd_out: Arc<Mutex<isize>>, shared: Arc<Mutex<ThreadShared>>) {
    let mut font_sys = FontSystem::new();
    // Ensure local SF-Pro is loaded if available
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let sf = std::path::PathBuf::from(local)
            .join("Microsoft")
            .join("Windows")
            .join("Fonts")
            .join("SF-Pro.ttf");
        if let Ok(bytes) = std::fs::read(sf) {
            font_sys.db_mut().load_font_data(bytes);
        }
    }

    POPUP_CTX.with(|cell| {
        *cell.borrow_mut() = Some(PopupRuntime {
            shared,
            font_sys,
            swash: SwashCache::new(),
            active: None,
        });
    });

    unsafe {
        let Ok(hinstance) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(popup_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: w!("BiliLiteLiquidTrayPopup"),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("BiliLiteLiquidTrayPopup"),
            w!("BiliLiteTrayMenu"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            hinstance,
            None,
        ) else {
            return;
        };

        *hwnd_out.lock().unwrap() = hwnd.0 as isize;

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SHOW_POPUP => {
            POPUP_CTX.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(rt) = guard.as_mut() {
                        let req = rt.shared.lock().ok().and_then(|mut g| g.pending_show.take());
                        if let Some((cx, cy, snap)) = req {
                            open_popup_window(hwnd, rt, cx, cy, snap);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            POPUP_CTX.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(rt) = guard.as_mut() {
                        if let Some(st) = rt.active.as_mut() {
                            let next_hover = hit_test_row(&st.layout, mx, my);
                            if next_hover != st.hovered_idx {
                                st.hovered_idx = next_hover;
                                present_popup_frame(hwnd, st, &mut rt.font_sys, &mut rt.swash);
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            POPUP_CTX.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(rt) = guard.as_mut() {
                        if let Some(st) = rt.active.as_mut() {
                            if st.hovered_idx.is_some() {
                                st.hovered_idx = None;
                                present_popup_frame(hwnd, st, &mut rt.font_sys, &mut rt.swash);
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            // IMPORTANT: Release RefCell borrow BEFORE calling ShowWindow(SW_HIDE), because
            // Windows synchronously dispatches WM_ACTIVATE(WA_INACTIVE) inside ShowWindow!
            let pending = POPUP_CTX.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(rt) = guard.as_mut() {
                        let clicked_action = rt.active.as_ref().and_then(|st| {
                            hit_test_row(&st.layout, mx, my).map(|i| st.entries[i].action)
                        });
                        rt.active = None;
                        return clicked_action.map(|act| (act, rt.shared.clone()));
                    }
                }
                None
            });
            let _ = ShowWindow(hwnd, SW_HIDE);
            if let Some((act, shared)) = pending {
                if let Ok(g) = shared.lock() {
                    let _ = g.action_tx.send(act);
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                POPUP_CTX.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(rt) = guard.as_mut() {
                            rt.active = None;
                        }
                    }
                });
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE_CODE {
                POPUP_CTX.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(rt) = guard.as_mut() {
                            rt.active = None;
                        }
                    }
                });
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn build_entries(snap: &PopupSnapshot) -> Vec<MenuEntry> {
    vec![
        MenuEntry {
            action: PopupAction::ShowWindow,
            icon: IconKind::WindowPanel,
            label: "打开 mini bilbil 主界面".to_string(),
            hint: "左键".to_string(),
            checked: false,
            danger: false,
            divider_before: false,
        },
        MenuEntry {
            action: PopupAction::TogglePlay,
            icon: if snap.is_playing {
                IconKind::Pause
            } else {
                IconKind::Play
            },
            label: if snap.is_playing {
                "暂停播放".to_string()
            } else {
                "继续播放".to_string()
            },
            hint: if snap.is_playing {
                "播放中".to_string()
            } else {
                "已暂停".to_string()
            },
            checked: snap.is_playing,
            danger: false,
            divider_before: true,
        },
        MenuEntry {
            action: PopupAction::NextTrack,
            icon: IconKind::Next,
            label: "下一首".to_string(),
            hint: "切歌".to_string(),
            checked: false,
            danger: false,
            divider_before: false,
        },
        MenuEntry {
            action: PopupAction::PrevTrack,
            icon: IconKind::Prev,
            label: "上一首".to_string(),
            hint: String::new(),
            checked: false,
            danger: false,
            divider_before: false,
        },
        MenuEntry {
            action: PopupAction::ToggleTheme,
            icon: if snap.light_mode {
                IconKind::Moon
            } else {
                IconKind::Sun
            },
            label: if snap.light_mode {
                "切换为暗色模式".to_string()
            } else {
                "切换为浅色模式".to_string()
            },
            hint: if snap.light_mode {
                "当前浅色".to_string()
            } else {
                "当前暗色".to_string()
            },
            checked: false,
            danger: false,
            divider_before: false,
        },
        MenuEntry {
            action: PopupAction::Quit,
            icon: IconKind::Power,
            label: "退出 mini bilbil".to_string(),
            hint: format!("{:.0} MB", snap.private_ram_mb),
            checked: false,
            danger: true,
            divider_before: true,
        },
    ]
}

fn compute_layout(entries: &[MenuEntry], scale: f32) -> LayoutMetrics {
    let px = |v: f32| (v * scale).round() as i32;
    let pad = px(24.0);
    let panel_w = px(256.0);
    let mut y = pad + px(12.0);
    let header_y = y;
    y += px(26.0);

    let mut row_rects = Vec::with_capacity(entries.len());
    let mut dividers_y = Vec::new();
    let row_h = px(32.0);
    let inset_x = pad + px(8.0);
    let row_w = panel_w - px(16.0);

    for (i, e) in entries.iter().enumerate() {
        if e.divider_before {
            y += px(4.0);
            dividers_y.push(y);
            y += px(6.0);
        } else if i == 0 {
            y += px(4.0);
        }
        row_rects.push((inset_x, y, row_w, row_h));
        y += row_h + px(2.0);
    }

    let panel_h = (y - pad) + px(10.0);
    LayoutMetrics {
        scale,
        pad,
        panel_w,
        panel_h,
        total_w: panel_w + pad * 2,
        total_h: panel_h + pad * 2,
        radius: 17.0 * scale,
        row_rects,
        header_y,
        dividers_y,
    }
}

fn hit_test_row(layout: &LayoutMetrics, mx: i32, my: i32) -> Option<usize> {
    for (i, &(rx, ry, rw, rh)) in layout.row_rects.iter().enumerate() {
        if mx >= rx && mx < rx + rw && my >= ry && my < ry + rh {
            return Some(i);
        }
    }
    None
}

unsafe fn get_system_scale() -> f32 {
    let hdc = GetDC(None);
    let dpi = GetDeviceCaps(hdc, LOGPIXELSX);
    let _ = ReleaseDC(None, hdc);
    (dpi as f32 / 96.0).clamp(1.0, 3.0)
}

unsafe fn open_popup_window(
    hwnd: HWND,
    rt: &mut PopupRuntime,
    cx: i32,
    cy: i32,
    snapshot: PopupSnapshot,
) {
    // Ensure hidden BEFORE desktop BitBlt so we capture pure clean wallpaper!
    let _ = ShowWindow(hwnd, SW_HIDE);

    let scale = get_system_scale();
    let entries = build_entries(&snapshot);
    let layout = compute_layout(&entries, scale);

    // Position smartly inside monitor work area (above taskbar near tray click)
    let hmon = MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        }
    };

    let margin = (8.0 * scale) as i32;
    let mut panel_x = cx - layout.panel_w / 2;
    let mut panel_y = cy - layout.panel_h - margin;
    if panel_y < work.top + margin {
        panel_y = cy + margin;
    }
    if panel_x + layout.panel_w > work.right - margin {
        panel_x = work.right - layout.panel_w - margin;
    }
    if panel_x < work.left + margin {
        panel_x = work.left + margin;
    }
    if panel_y + layout.panel_h > work.bottom - margin {
        panel_y = work.bottom - layout.panel_h - margin;
    }

    let win_x = panel_x - layout.pad;
    let win_y = panel_y - layout.pad;

    // Overscan BitBlt (+36px logical beyond panel edge -> ZERO Gaussian edge black halo!)
    let overscan = (36.0 * scale).round() as i32;
    let cap_w = layout.panel_w + overscan * 2;
    let cap_h = layout.panel_h + overscan * 2;
    let desktop_rgb = capture_desktop_rgb(panel_x - overscan, panel_y - overscan, cap_w, cap_h);

    let base_rgba = render_liquid_glass_base(
        &layout,
        &desktop_rgb,
        cap_w,
        cap_h,
        overscan,
        snapshot.light_mode,
    );

    let state = ActivePopupState {
        snapshot,
        entries,
        layout,
        base_rgba,
        hovered_idx: Some(0), // Highlight primary "打开主界面" cleanly on open (like macOS 27 ref!)
        win_x,
        win_y,
    };

    present_popup_frame(hwnd, &state, &mut rt.font_sys, &mut rt.swash);
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
    rt.active = Some(state);
}

unsafe fn capture_desktop_rgb(x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
    let mut out = vec![30u8; (w * h * 3) as usize];
    let screen_dc = GetDC(None);
    let mem_dc = CreateCompatibleDC(screen_dc);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits_ptr: *mut c_void = ptr::null_mut();
    if let Ok(hbmp) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) {
        let old = SelectObject(mem_dc, hbmp);
        let _ = BitBlt(mem_dc, 0, 0, w, h, screen_dc, x, y, SRCCOPY);
        if !bits_ptr.is_null() {
            let src = std::slice::from_raw_parts(bits_ptr as *const u8, (w * h * 4) as usize);
            for i in 0..(w * h) as usize {
                out[i * 3] = src[i * 4 + 2]; // R
                out[i * 3 + 1] = src[i * 4 + 1]; // G
                out[i * 3 + 2] = src[i * 4]; // B
            }
        }
        SelectObject(mem_dc, old);
        let _ = DeleteObject(hbmp);
    }
    let _ = DeleteDC(mem_dc);
    let _ = ReleaseDC(None, screen_dc);
    out
}

/// Fast O(W*H) 3-pass separable box blur approximating a true Gaussian blur.
fn fast_gaussian_blur_rgb(src: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    if radius == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut a = src.to_vec();
    let mut b = vec![0u8; src.len()];
    let r = radius.min(w.saturating_sub(1) / 2).min(h.saturating_sub(1) / 2).max(1);
    let span = (2 * r + 1) as u32;

    for _ in 0..3 {
        // Horizontal pass a -> b
        for y in 0..h {
            let row = y * w * 3;
            let mut sr = a[row] as u32 * (r as u32 + 1);
            let mut sg = a[row + 1] as u32 * (r as u32 + 1);
            let mut sb = a[row + 2] as u32 * (r as u32 + 1);
            for x in 1..=r {
                let idx = row + x.min(w - 1) * 3;
                sr += a[idx] as u32;
                sg += a[idx + 1] as u32;
                sb += a[idx + 2] as u32;
            }
            for x in 0..w {
                let dst = row + x * 3;
                b[dst] = (sr / span) as u8;
                b[dst + 1] = (sg / span) as u8;
                b[dst + 2] = (sb / span) as u8;
                let left = x.saturating_sub(r);
                let right = (x + r + 1).min(w - 1);
                sr = sr + a[row + right * 3] as u32 - a[row + left * 3] as u32;
                sg = sg + a[row + right * 3 + 1] as u32 - a[row + left * 3 + 1] as u32;
                sb = sb + a[row + right * 3 + 2] as u32 - a[row + left * 3 + 2] as u32;
            }
        }
        // Vertical pass b -> a
        for x in 0..w {
            let col = x * 3;
            let mut sr = b[col] as u32 * (r as u32 + 1);
            let mut sg = b[col + 1] as u32 * (r as u32 + 1);
            let mut sb = b[col + 2] as u32 * (r as u32 + 1);
            for y in 1..=r {
                let idx = y.min(h - 1) * w * 3 + col;
                sr += b[idx] as u32;
                sg += b[idx + 1] as u32;
                sb += b[idx + 2] as u32;
            }
            for y in 0..h {
                let dst = y * w * 3 + col;
                a[dst] = (sr / span) as u8;
                a[dst + 1] = (sg / span) as u8;
                a[dst + 2] = (sb / span) as u8;
                let top = y.saturating_sub(r);
                let bot = (y + r + 1).min(h - 1);
                sr = sr + b[bot * w * 3 + col] as u32 - b[top * w * 3 + col] as u32;
                sg = sg + b[bot * w * 3 + col + 1] as u32 - b[top * w * 3 + col + 1] as u32;
                sb = sb + b[bot * w * 3 + col + 2] as u32 - b[top * w * 3 + col + 2] as u32;
            }
        }
    }
    a
}

fn sd_rounded_rect(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

/// Renders all 4 Liquid Glass optical layers (Playbook 2.4 + 3.2 + 3.3):
/// 1. Overscan Gaussian Blur (0% edge halo)
/// 2. Outer 4.5px Edge Lens Bevel (1.045x slight refraction magnification)
/// 3. Adaptive Light Frost / Dark Obsidian Tint
/// 4. 135-deg Directional Specular Rim + Reverse-Clipped Clean Outer Drop Shadow
fn render_liquid_glass_base(
    layout: &LayoutMetrics,
    desktop_rgb: &[u8],
    cap_w: i32,
    cap_h: i32,
    overscan: i32,
    light_mode: bool,
) -> Vec<u8> {
    let s = layout.scale;
    let cw = cap_w as usize;
    let ch = cap_h as usize;

    let main_blur = fast_gaussian_blur_rgb(desktop_rgb, cw, ch, (15.0 * s) as usize);
    let edge_blur = fast_gaussian_blur_rgb(desktop_rgb, cw, ch, (6.0 * s) as usize);

    let tw = layout.total_w as usize;
    let th = layout.total_h as usize;
    let mut out = vec![0u8; tw * th * 4];

    let cx = layout.pad as f32 + layout.panel_w as f32 * 0.5;
    let cy = layout.pad as f32 + layout.panel_h as f32 * 0.5;
    let hx = layout.panel_w as f32 * 0.5;
    let hy = layout.panel_h as f32 * 0.5;
    let r = layout.radius;

    let (tint_r, tint_g, tint_b, tint_a) = if light_mode {
        (250.0_f32, 249.0_f32, 245.0_f32, 0.72_f32) // Claude Warm Cream #FAF9F5
    } else {
        (24.0_f32, 23.0_f32, 21.0_f32, 0.84_f32) // Claude Warm Dark #181715
    };

    let bevel_w = 5.0 * s;
    let rim_w = 1.35 * s;
    let shadow_off_y = 9.0 * s;
    let shadow_spread = 19.0 * s;
    let shadow_max_a = if light_mode { 0.24_f32 } else { 0.44_f32 };

    for y in 0..th {
        let fy = y as f32 + 0.5;
        for x in 0..tw {
            let fx = x as f32 + 0.5;
            let sd = sd_rounded_rect(fx, fy, cx, cy, hx, hy, r);
            let idx = (y * tw + x) * 4;

            if sd > 0.75 {
                // Reverse-clipped clean outer drop shadow (0% bleed into glass interior!)
                let sd_sh = sd_rounded_rect(fx, fy - shadow_off_y, cx, cy, hx, hy, r);
                if sd_sh < shadow_spread {
                    let t = (1.0 - (sd_sh.max(0.0) / shadow_spread)).clamp(0.0, 1.0);
                    let a = t * t * t * shadow_max_a;
                    out[idx] = 0;
                    out[idx + 1] = 0;
                    out[idx + 2] = 0;
                    out[idx + 3] = (a * 255.0) as u8;
                }
                continue;
            }

            // Inside or anti-aliased boundary of glass panel
            let cov = ((0.75 - sd) / 1.5).clamp(0.0, 1.0);

            // Sample overscanned desktop blur; apply 1.045x edge lens bevel near rim
            let local_x = fx - layout.pad as f32;
            let local_y = fy - layout.pad as f32;
            let use_bevel = sd > -bevel_w;
            let (bg_r, bg_g, bg_b) = if use_bevel {
                let bx = ((local_x - hx) / 1.045 + hx + overscan as f32)
                    .clamp(0.0, (cw - 1) as f32) as usize;
                let by = ((local_y - hy) / 1.045 + hy + overscan as f32)
                    .clamp(0.0, (ch - 1) as f32) as usize;
                let bi = (by * cw + bx) * 3;
                let mix = ((sd + bevel_w) / bevel_w).clamp(0.0, 1.0) * 0.55;
                let mx = (local_x + overscan as f32).clamp(0.0, (cw - 1) as f32) as usize;
                let my = (local_y + overscan as f32).clamp(0.0, (ch - 1) as f32) as usize;
                let mi = (my * cw + mx) * 3;
                (
                    main_blur[mi] as f32 * (1.0 - mix) + edge_blur[bi] as f32 * mix,
                    main_blur[mi + 1] as f32 * (1.0 - mix) + edge_blur[bi + 1] as f32 * mix,
                    main_blur[mi + 2] as f32 * (1.0 - mix) + edge_blur[bi + 2] as f32 * mix,
                )
            } else {
                let mx = (local_x + overscan as f32).clamp(0.0, (cw - 1) as f32) as usize;
                let my = (local_y + overscan as f32).clamp(0.0, (ch - 1) as f32) as usize;
                let mi = (my * cw + mx) * 3;
                (
                    main_blur[mi] as f32,
                    main_blur[mi + 1] as f32,
                    main_blur[mi + 2] as f32,
                )
            };

            // Adaptive frost/obsidian tint + gentle top-to-bottom luminous sheen
            let sheen = (1.0 - (local_y / layout.panel_h as f32).clamp(0.0, 1.0)) * 0.06;
            let mut cr = bg_r * (1.0 - tint_a) + tint_r * tint_a + 255.0 * sheen * if light_mode { 0.45 } else { 0.25 };
            let mut cg = bg_g * (1.0 - tint_a) + tint_g * tint_a + 255.0 * sheen * if light_mode { 0.45 } else { 0.25 };
            let mut cb = bg_b * (1.0 - tint_a) + tint_b * tint_a + 255.0 * sheen * if light_mode { 0.45 } else { 0.25 };

            // 135-deg Directional Specular Rim (top-left bright -> mid fade -> bottom-right bounce)
            if sd > -rim_w {
                let rim_t = ((sd + rim_w) / rim_w).clamp(0.0, 1.0);
                let nx = (local_x / layout.panel_w as f32).clamp(0.0, 1.0);
                let ny = (local_y / layout.panel_h as f32).clamp(0.0, 1.0);
                let diag = (nx + ny) * 0.5; // 0 = top-left, 1 = bottom-right
                let dir_light = (1.0 - diag * 1.45).max(0.0).powf(1.5)
                    + (diag - 0.52).max(0.0).powf(1.4) * 0.65
                    + 0.16;
                let spec_a = (dir_light * if light_mode { 0.78 } else { 0.36 } * rim_t).clamp(0.0, 0.92);
                cr = cr * (1.0 - spec_a) + 255.0 * spec_a;
                cg = cg * (1.0 - spec_a) + 255.0 * spec_a;
                cb = cb * (1.0 - spec_a) + 255.0 * spec_a;
            }

            // Crisp outer 0.6px hairline so popup edge stays clean on pure white wallpaper
            if sd > -0.65 * s {
                let edge_a = if light_mode { 0.14 } else { 0.32 };
                cr *= 1.0 - edge_a;
                cg *= 1.0 - edge_a;
                cb *= 1.0 - edge_a;
            }

            out[idx] = cr.clamp(0.0, 255.0) as u8;
            out[idx + 1] = cg.clamp(0.0, 255.0) as u8;
            out[idx + 2] = cb.clamp(0.0, 255.0) as u8;
            out[idx + 3] = (cov * 255.0) as u8;
        }
    }

    // Draw subtle 0.75px hairline dividers inside panel
    let (dr, dg, db, da) = if light_mode {
        (0u8, 0u8, 0u8, 0.085_f32)
    } else {
        (255u8, 255u8, 255u8, 0.10_f32)
    };
    let div_x0 = (layout.pad + (14.0 * s) as i32) as usize;
    let div_x1 = (layout.pad + layout.panel_w - (14.0 * s) as i32) as usize;
    for &dy in &layout.dividers_y {
        let y0 = (dy.max(0) as usize).min(th - 1);
        for x in div_x0..div_x1.min(tw) {
            blend_pixel(&mut out, tw, x, y0, dr, dg, db, da);
        }
    }

    out
}

fn blend_pixel(buf: &mut [u8], w: usize, x: usize, y: usize, r: u8, g: u8, b: u8, alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.001 {
        return;
    }
    let idx = (y * w + x) * 4;
    if idx + 3 >= buf.len() {
        return;
    }
    let dst_a = buf[idx + 3] as f32 / 255.0;
    let out_a = a + dst_a * (1.0 - a);
    if out_a <= 1e-5 {
        return;
    }
    let mix = |src: u8, dst: u8| -> u8 {
        ((src as f32 * a + dst as f32 * dst_a * (1.0 - a)) / out_a)
            .clamp(0.0, 255.0) as u8
    };
    buf[idx] = mix(r, buf[idx]);
    buf[idx + 1] = mix(g, buf[idx + 1]);
    buf[idx + 2] = mix(b, buf[idx + 2]);
    buf[idx + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
}

fn draw_filled_capsule(
    buf: &mut [u8],
    tw: usize,
    th: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: f32,
    color: (u8, u8, u8, f32),
    rim: Option<(u8, u8, u8, f32)>,
) {
    let cx = x as f32 + w as f32 * 0.5;
    let cy = y as f32 + h as f32 * 0.5;
    let hx = w as f32 * 0.5;
    let hy = h as f32 * 0.5;
    let x0 = (x - 2).max(0) as usize;
    let y0 = (y - 2).max(0) as usize;
    let x1 = ((x + w + 2) as usize).min(tw);
    let y1 = ((y + h + 2) as usize).min(th);

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let sd = sd_rounded_rect(fx, fy, cx, cy, hx, hy, radius);
            if sd < 0.75 {
                let cov = ((0.75 - sd) / 1.5).clamp(0.0, 1.0);
                blend_pixel(buf, tw, px, py, color.0, color.1, color.2, color.3 * cov);
                if let Some((rr, rg, rb, ra)) = rim {
                    if sd > -1.35 {
                        let rim_cov = ((sd + 1.35) / 1.35).clamp(0.0, 1.0) * cov;
                        blend_pixel(buf, tw, px, py, rr, rg, rb, ra * rim_cov);
                    }
                }
            }
        }
    }
}

fn draw_sdf_icon(
    buf: &mut [u8],
    tw: usize,
    th: usize,
    kind: IconKind,
    x: i32,
    y: i32,
    size: i32,
    color: (u8, u8, u8, f32),
) {
    let sz = size.max(1);
    for dy in 0..sz {
        let py = y + dy;
        if py < 0 || py >= th as i32 {
            continue;
        }
        let vy = (dy as f32 + 0.5) * (24.0 / sz as f32);
        for dx in 0..sz {
            let px = x + dx;
            if px < 0 || px >= tw as i32 {
                continue;
            }
            let vx = (dx as f32 + 0.5) * (24.0 / sz as f32);
            let cov = eval_icon_alpha_public(kind, vx, vy);
            if cov > 0.005 {
                blend_pixel(buf, tw, px as usize, py as usize, color.0, color.1, color.2, color.3 * cov);
            }
        }
    }
}

fn draw_text_line(
    buf: &mut [u8],
    tw: usize,
    th: usize,
    font_sys: &mut FontSystem,
    swash: &mut SwashCache,
    text_str: &str,
    x: i32,
    y: i32,
    max_w: f32,
    font_px: f32,
    color: (u8, u8, u8, u8),
    weight: Weight,
    right_align: bool,
) {
    let mut buffer = Buffer::new(font_sys, Metrics::new(font_px, font_px * 1.25));
    buffer.set_size(font_sys, Some(max_w), Some(font_px * 1.6));
    let attrs = Attrs::new()
        .family(Family::Name("Noto Sans SC"))
        .weight(weight);
    buffer.set_text(font_sys, text_str, attrs, Shaping::Advanced);
    buffer.shape_until_scroll(font_sys, false);

    let line_w = buffer
        .layout_runs()
        .next()
        .map(|r| r.line_w)
        .unwrap_or(0.0);
    let offset_x = if right_align {
        x + (max_w - line_w).max(0.0) as i32
    } else {
        x
    };

    let ct_col = CtColor::rgba(color.0, color.1, color.2, color.3);
    buffer.draw(font_sys, swash, ct_col, |gx, gy, _w, _h, col| {
        let px = offset_x + gx;
        let py = y + gy;
        if px >= 0 && py >= 0 && (px as usize) < tw && (py as usize) < th {
            let a = col.a() as f32 / 255.0;
            if a > 0.004 {
                blend_pixel(buf, tw, px as usize, py as usize, col.r(), col.g(), col.b(), a);
            }
        }
    });
}

fn compose_popup_rgba(
    st: &ActivePopupState,
    font_sys: &mut FontSystem,
    swash: &mut SwashCache,
) -> Vec<u8> {
    let mut frame = st.base_rgba.clone();
    let tw = st.layout.total_w as usize;
    let th = st.layout.total_h as usize;
    let s = st.layout.scale;
    let light = st.snapshot.light_mode;

    // 1. Top status dot + header text ("● BiliLite · 正在播放")
    let dot_x = st.layout.pad + (18.0 * s) as i32;
    let dot_y = st.layout.header_y + (9.0 * s) as i32;
    let dot_r = 3.6 * s;
    let dot_col = if st.snapshot.is_playing {
        (93u8, 184u8, 166u8, 1.0_f32) // Claude Accent Teal #5DB8A6
    } else if light {
        (142, 139, 130, 0.90) // Muted Soft #8E8B82
    } else {
        (160, 157, 150, 0.78) // On-Dark Soft #A09D96
    };
    draw_filled_capsule(
        &mut frame,
        tw,
        th,
        dot_x - dot_r as i32,
        dot_y - dot_r as i32,
        (dot_r * 2.0) as i32,
        (dot_r * 2.0) as i32,
        dot_r,
        dot_col,
        None,
    );

    let header_title = if st.snapshot.track_title.is_empty() {
        "mini bilbil · 极简听歌".to_string()
    } else {
        let short: String = st.snapshot.track_title.chars().take(15).collect();
        if st.snapshot.track_title.chars().count() > 15 {
            format!("mini bilbil · {short}…")
        } else {
            format!("mini bilbil · {short}")
        }
    };
    let header_ink = if light {
        (108, 106, 100, 215) // Muted #6C6A64
    } else {
        (160, 157, 150, 215) // On-Dark Soft #A09D96
    };
    draw_text_line(
        &mut frame,
        tw,
        th,
        font_sys,
        swash,
        &header_title,
        st.layout.pad + (30.0 * s) as i32,
        st.layout.header_y + (2.0 * s) as i32,
        (st.layout.panel_w - (44.0 * s) as i32) as f32,
        12.0 * s,
        header_ink,
        Weight::MEDIUM,
        false,
    );

    // 2. Menu rows: [Check] [Icon] [Label] ... [Right Hint] (Claude Warm Palette)
    let primary_ink = if light {
        (20, 20, 19, 242) // #141413
    } else {
        (250, 249, 245, 244) // #FAF9F5
    };
    let hint_ink = if light {
        (142, 139, 130, 200) // #8E8B82
    } else {
        (160, 157, 150, 175) // #A09D96
    };
    let danger_ink = if light {
        (198, 69, 69, 242) // #C64545
    } else {
        (224, 99, 92, 245)
    };

    for (i, entry) in st.entries.iter().enumerate() {
        let (rx, ry, rw, rh) = st.layout.row_rects[i];
        let hovered = st.hovered_idx == Some(i);

        if hovered {
            // Claude Warm Coral Hover (#CC785C) or Semantic Error (#C64545), rounded.md (8px)
            let cap_col = if entry.danger {
                (198u8, 69u8, 69u8, 0.94_f32)
            } else {
                (204u8, 120u8, 92u8, 0.95_f32) // #CC785C
            };
            draw_filled_capsule(
                &mut frame,
                tw,
                th,
                rx,
                ry,
                rw,
                rh,
                8.0 * s, // rounded.md
                cap_col,
                Some((255, 255, 255, 0.24)),
            );
        }

        let (ic_col, txt_col, h_col) = if hovered {
            (
                (255u8, 255u8, 255u8, 0.98_f32),
                (255u8, 255u8, 255u8, 255u8),
                (255u8, 255u8, 255u8, 215u8),
            )
        } else if entry.danger {
            (
                (danger_ink.0, danger_ink.1, danger_ink.2, 0.95),
                danger_ink,
                hint_ink,
            )
        } else {
            (
                (primary_ink.0, primary_ink.1, primary_ink.2, 0.82),
                primary_ink,
                hint_ink,
            )
        };

        let icon_sz = (15.5 * s).round() as i32;
        let icon_y = ry + (rh - icon_sz) / 2;

        // Optional checkmark column on far left
        if entry.checked {
            let ck_sz = (12.0 * s).round() as i32;
            draw_sdf_icon(
                &mut frame,
                tw,
                th,
                IconKind::Check,
                rx + (8.0 * s) as i32,
                ry + (rh - ck_sz) / 2,
                ck_sz,
                ic_col,
            );
        }

        // Prefix SF Symbols icon
        let ic_x = rx + (25.0 * s) as i32;
        draw_sdf_icon(&mut frame, tw, th, entry.icon, ic_x, icon_y, icon_sz, ic_col);

        // Main label
        let text_x = rx + (48.0 * s) as i32;
        let font_px = 13.0 * s;
        let text_y = ry + ((rh as f32 - font_px * 1.25) * 0.5).round() as i32;
        draw_text_line(
            &mut frame,
            tw,
            th,
            font_sys,
            swash,
            &entry.label,
            text_x,
            text_y,
            (rw - (112.0 * s) as i32).max(60) as f32,
            font_px,
            txt_col,
            if hovered { Weight::MEDIUM } else { Weight::NORMAL },
            false,
        );

        // Right-aligned subtle hint ("左键", "播放中", "当前浅色")
        if !entry.hint.is_empty() {
            let hint_px = 11.5 * s;
            let hint_y = ry + ((rh as f32 - hint_px * 1.25) * 0.5).round() as i32;
            draw_text_line(
                &mut frame,
                tw,
                th,
                font_sys,
                swash,
                &entry.hint,
                rx + rw - (78.0 * s) as i32,
                hint_y,
                66.0 * s,
                hint_px,
                h_col,
                Weight::NORMAL,
                true,
            );
        }
    }

    frame
}

unsafe fn present_popup_frame(
    hwnd: HWND,
    st: &ActivePopupState,
    font_sys: &mut FontSystem,
    swash: &mut SwashCache,
) {
    let rgba = compose_popup_rgba(st, font_sys, swash);
    let tw = st.layout.total_w;
    let th = st.layout.total_h;

    let screen_dc = GetDC(None);
    let mem_dc = CreateCompatibleDC(screen_dc);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: tw,
            biHeight: -th, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut c_void = ptr::null_mut();
    if let Ok(hbmp) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) {
        let old = SelectObject(mem_dc, hbmp);
        if !bits_ptr.is_null() {
            let dst = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, (tw * th * 4) as usize);
            // Convert straight RGBA -> premultiplied BGRA required by Win32 UpdateLayeredWindow
            for i in 0..(tw * th) as usize {
                let r = rgba[i * 4] as u32;
                let g = rgba[i * 4 + 1] as u32;
                let b = rgba[i * 4 + 2] as u32;
                let a = rgba[i * 4 + 3] as u32;
                dst[i * 4] = ((b * a + 127) / 255) as u8;
                dst[i * 4 + 1] = ((g * a + 127) / 255) as u8;
                dst[i * 4 + 2] = ((r * a + 127) / 255) as u8;
                dst[i * 4 + 3] = a as u8;
            }
        }

        let pt_dst = POINT {
            x: st.win_x,
            y: st.win_y,
        };
        let sz = SIZE { cx: tw, cy: th };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        let _ = UpdateLayeredWindow(
            hwnd,
            screen_dc,
            Some(&pt_dst),
            Some(&sz),
            mem_dc,
            Some(&pt_src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );

        SelectObject(mem_dc, old);
        let _ = DeleteObject(hbmp);
    }

    let _ = DeleteDC(mem_dc);
    let _ = ReleaseDC(None, screen_dc);
}

/// Offline 2x Retina preview renderer (Playbook Section 4.2) for visual QA on a rich wallpaper!
pub fn render_offline_previews(out_dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(out_dir);
    let mut font_sys = FontSystem::new();
    let mut swash = SwashCache::new();
    let scale = 2.0_f32;

    for &(light_mode, fname) in &[
        (true, "tray_popup_light_2x.png"),
        (false, "tray_popup_dark_2x.png"),
    ] {
        let snap = PopupSnapshot {
            track_title: "【Hi-Res】被你牵着的手是不可能的画面".to_string(),
            is_playing: true,
            light_mode,
            private_ram_mb: 64.0,
        };
        let entries = build_entries(&snap);
        let layout = compute_layout(&entries, scale);
        let overscan = (36.0 * scale) as i32;
        let cw = layout.panel_w + overscan * 2;
        let ch = layout.panel_h + overscan * 2;

        // Synthesize a rich warm-rose & twilight macOS wallpaper behind the glass
        let tw = layout.total_w as usize;
        let th = layout.total_h as usize;
        let mut wall_full = vec![0u8; tw * th * 4];
        for y in 0..th {
            let ny = y as f32 / th as f32;
            for x in 0..tw {
                let nx = x as f32 / tw as f32;
                let wave = ((nx * 4.5 + ny * 2.8).sin() * 0.5 + 0.5) * 45.0;
                let r = (185.0 - ny * 65.0 + wave * 0.8).clamp(0.0, 255.0) as u8;
                let g = (112.0 + nx * 45.0 - ny * 28.0).clamp(0.0, 255.0) as u8;
                let b = (138.0 + ny * 52.0 - nx * 20.0 + wave * 0.5).clamp(0.0, 255.0) as u8;
                let idx = (y * tw + x) * 4;
                wall_full[idx] = r;
                wall_full[idx + 1] = g;
                wall_full[idx + 2] = b;
                wall_full[idx + 3] = 255;
            }
        }
        let mut desktop_rgb = vec![0u8; (cw * ch * 3) as usize];
        for y in 0..ch {
            let wy = (y - overscan + layout.pad).clamp(0, th as i32 - 1) as usize;
            for x in 0..cw {
                let wx = (x - overscan + layout.pad).clamp(0, tw as i32 - 1) as usize;
                let si = (wy * tw + wx) * 4;
                let di = ((y * cw + x) * 3) as usize;
                desktop_rgb[di] = wall_full[si];
                desktop_rgb[di + 1] = wall_full[si + 1];
                desktop_rgb[di + 2] = wall_full[si + 2];
            }
        }

        let base_rgba = render_liquid_glass_base(&layout, &desktop_rgb, cw, ch, overscan, light_mode);
        let st = ActivePopupState {
            snapshot: snap,
            entries,
            layout,
            base_rgba,
            hovered_idx: Some(0),
            win_x: 0,
            win_y: 0,
        };
        let popup_rgba = compose_popup_rgba(&st, &mut font_sys, &mut swash);

        // Alpha-composite popup over wallpaper
        let mut final_rgba = wall_full;
        for i in 0..(tw * th) {
            let a = popup_rgba[i * 4 + 3] as f32 / 255.0;
            final_rgba[i * 4] =
                (popup_rgba[i * 4] as f32 * a + final_rgba[i * 4] as f32 * (1.0 - a)) as u8;
            final_rgba[i * 4 + 1] =
                (popup_rgba[i * 4 + 1] as f32 * a + final_rgba[i * 4 + 1] as f32 * (1.0 - a)) as u8;
            final_rgba[i * 4 + 2] =
                (popup_rgba[i * 4 + 2] as f32 * a + final_rgba[i * 4 + 2] as f32 * (1.0 - a)) as u8;
            final_rgba[i * 4 + 3] = 255;
        }
        let _ = ::image::save_buffer(
            out_dir.join(fname),
            &final_rgba,
            tw as u32,
            th as u32,
            ::image::ColorType::Rgba8,
        );
    }
}
