use libloading::Library;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicI32, AtomicIsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, SetWindowLongPtrW, GWLP_WNDPROC, GWL_STYLE,
};

const WM_STYLECHANGING: u32 = 0x007C;
const WM_NCCALCSIZE: u32 = 0x0083;
const WM_IME_SETCONTEXT: u32 = 0x0281;
const WM_IME_STARTCOMPOSITION: u32 = 0x010D;
const WM_IME_ENDCOMPOSITION: u32 = 0x010E;
const WM_IME_COMPOSITION: u32 = 0x010F;
const GCS_RESULTSTR: isize = 0x0800;
const IACE_DEFAULT: u32 = 0x0010;
const CFS_POINT: u32 = 0x0002;

#[repr(C)]
struct StyleStruct {
    style_old: u32,
    style_new: u32,
}

#[repr(C)]
struct CompositionForm {
    dw_style: u32,
    pt_current_pos: POINT,
    rc_area: [i32; 4],
}

type FnImmAssociateContextEx = unsafe extern "system" fn(HWND, isize, u32) -> i32;
type FnImmGetContext = unsafe extern "system" fn(HWND) -> isize;
type FnImmReleaseContext = unsafe extern "system" fn(HWND, isize) -> i32;
type FnImmGetCompositionStringW =
    unsafe extern "system" fn(isize, u32, *mut c_void, u32) -> i32;
type FnImmSetCompositionWindow =
    unsafe extern "system" fn(isize, *const CompositionForm) -> i32;

struct Imm32 {
    _lib: Library,
    associate_ex: FnImmAssociateContextEx,
    get_context: FnImmGetContext,
    release_context: FnImmReleaseContext,
    get_comp_str_w: FnImmGetCompositionStringW,
    set_comp_window: FnImmSetCompositionWindow,
}

unsafe impl Send for Imm32 {}
unsafe impl Sync for Imm32 {}

static IMM32: OnceLock<Option<Imm32>> = OnceLock::new();
static ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static IME_CARET_X: AtomicI32 = AtomicI32::new(260);
static IME_CARET_Y: AtomicI32 = AtomicI32::new(72);
static IME_TX: OnceLock<Mutex<Option<Sender<String>>>> = OnceLock::new();

fn imm32() -> Option<&'static Imm32> {
    IMM32
        .get_or_init(|| unsafe {
            let lib = Library::new("imm32.dll").ok()?;
            let associate_ex = *lib
                .get::<FnImmAssociateContextEx>(b"ImmAssociateContextEx\0")
                .ok()?;
            let get_context = *lib.get::<FnImmGetContext>(b"ImmGetContext\0").ok()?;
            let release_context = *lib
                .get::<FnImmReleaseContext>(b"ImmReleaseContext\0")
                .ok()?;
            let get_comp_str_w = *lib
                .get::<FnImmGetCompositionStringW>(b"ImmGetCompositionStringW\0")
                .ok()?;
            let set_comp_window = *lib
                .get::<FnImmSetCompositionWindow>(b"ImmSetCompositionWindow\0")
                .ok()?;
            Some(Imm32 {
                _lib: lib,
                associate_ex,
                get_context,
                release_context,
                get_comp_str_w,
                set_comp_window,
            })
        })
        .as_ref()
}

pub struct ImeBridge {
    rx: Receiver<String>,
}

impl ImeBridge {
    /// Subclass the winit HWND to re-enable native Windows Chinese IME (Microsoft Pinyin, Sogou, WeType, etc.)
    /// and deliver committed UTF-8 CJK text cleanly into iced inputs.
    pub fn attach(hwnd_raw: isize) -> Option<Self> {
        if hwnd_raw == 0 {
            return None;
        }
        let imm = imm32()?;
        let (tx, rx) = mpsc::channel();
        let slot = IME_TX.get_or_init(|| Mutex::new(None));
        if let Ok(mut g) = slot.lock() {
            *g = Some(tx);
        }

        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            // Re-enable Windows default IME context (winit disables it by default when iced doesn't call set_ime_allowed)
            (imm.associate_ex)(hwnd, 0, IACE_DEFAULT);

            if ORIG_WNDPROC.load(Ordering::SeqCst) == 0 {
                let prev = SetWindowLongPtrW(
                    hwnd,
                    GWLP_WNDPROC,
                    ime_subclass_wndproc as *const () as isize,
                );
                ORIG_WNDPROC.store(prev, Ordering::SeqCst);
            }
        }
        Some(Self { rx })
    }

    pub fn set_candidate_pos(&self, phys_x: i32, phys_y: i32) {
        IME_CARET_X.store(phys_x.max(20), Ordering::Relaxed);
        IME_CARET_Y.store(phys_y.max(20), Ordering::Relaxed);
    }

    pub fn poll_commits(&self) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(s) = self.rx.try_recv() {
            if !s.is_empty() {
                out.push(s);
            }
        }
        out
    }
}

unsafe extern "system" fn ime_subclass_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_STYLECHANGING => {
            // Permanently block winit from re-applying WS_CAPTION/WS_SYSMENU/WS_MINIMIZEBOX/WS_MAXIMIZEBOX
            // on hide/show/restore/resize so Windows 11 DWM never paints ghost min/max/close buttons!
            if (wparam.0 as i32) == GWL_STYLE.0 && lparam.0 != 0 {
                let ss = lparam.0 as *mut StyleStruct;
                (*ss).style_new &= !crate::sys::window_fx::STRIP_CAPTION_MASK;
            }
        }
        WM_NCCALCSIZE => {
            // Make client area cover 100% of window bounds with zero DWM non-client caption/frame pixels
            if wparam.0 != 0 {
                return LRESULT(0);
            }
        }
        WM_IME_SETCONTEXT => {
            // Forward unmodified lparam to DefWindowProcW so Windows draws native Pinyin composition & candidate UI
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_IME_STARTCOMPOSITION => {
            if let Some(imm) = imm32() {
                let himc = (imm.get_context)(hwnd);
                if himc != 0 {
                    let cf = CompositionForm {
                        dw_style: CFS_POINT,
                        pt_current_pos: POINT {
                            x: IME_CARET_X.load(Ordering::Relaxed),
                            y: IME_CARET_Y.load(Ordering::Relaxed),
                        },
                        rc_area: [0; 4],
                    };
                    (imm.set_comp_window)(himc, &cf);
                    (imm.release_context)(hwnd, himc);
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_IME_COMPOSITION => {
            if (lparam.0 & GCS_RESULTSTR) != 0 {
                if let Some(imm) = imm32() {
                    let himc = (imm.get_context)(hwnd);
                    if himc != 0 {
                        let byte_len =
                            (imm.get_comp_str_w)(himc, GCS_RESULTSTR as u32, ptr::null_mut(), 0);
                        if byte_len > 0 {
                            let u16_len = (byte_len as usize) / 2;
                            let mut buf = vec![0u16; u16_len];
                            let got = (imm.get_comp_str_w)(
                                himc,
                                GCS_RESULTSTR as u32,
                                buf.as_mut_ptr() as *mut c_void,
                                byte_len as u32,
                            );
                            if got > 0 {
                                let actual_u16 = (got as usize) / 2;
                                let text = String::from_utf16_lossy(&buf[..actual_u16]);
                                if let Some(slot) = IME_TX.get() {
                                    if let Ok(g) = slot.lock() {
                                        if let Some(tx) = g.as_ref() {
                                            let _ = tx.send(text);
                                        }
                                    }
                                }
                            }
                        }
                        (imm.release_context)(hwnd, himc);
                    }
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_IME_ENDCOMPOSITION => {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        _ => {}
    }

    let orig = ORIG_WNDPROC.load(Ordering::Relaxed);
    if orig != 0 {
        let f: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
            std::mem::transmute(orig);
        CallWindowProcW(Some(f), hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
