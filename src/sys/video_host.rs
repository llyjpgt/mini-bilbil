use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, MoveWindow,
    RegisterClassW, SetWindowLongPtrW, ShowWindow, GWL_STYLE, SW_HIDE, SW_SHOW, WNDCLASSW,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_VISIBLE,
};

static CLASS_REGISTERED: std::sync::Once = std::sync::Once::new();

unsafe extern "system" fn video_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Manages a native Win32 child HWND embedded inside the main window ONLY while Video Mode is ON.
/// When Video Mode is OFF or minimized, the HWND is destroyed completely.
pub struct VideoHostWindow {
    hwnd: isize,
}

impl VideoHostWindow {
    pub fn create(parent_hwnd: isize, x: i32, y: i32, w: i32, h: i32) -> Option<Self> {
        if parent_hwnd == 0 {
            return None;
        }
        unsafe {
            let hinstance = GetModuleHandleW(None).ok()?;
            CLASS_REGISTERED.call_once(|| {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(video_wnd_proc),
                    hInstance: hinstance.into(),
                    lpszClassName: w!("BiliLiteVideoHost"),
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);
            });

            let parent = HWND(parent_hwnd as *mut _);
            // Ensure parent clips child windows so software-rendered UI does not flicker over video
            let style = GetWindowLongPtrW(parent, GWL_STYLE);
            if (style & (WS_CLIPCHILDREN.0 as isize)) == 0 {
                let _ = SetWindowLongPtrW(parent, GWL_STYLE, style | (WS_CLIPCHILDREN.0 as isize));
            }

            let child = CreateWindowExW(
                Default::default(),
                w!("BiliLiteVideoHost"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                x,
                y,
                w.max(160),
                h.max(90),
                parent,
                None,
                hinstance,
                None,
            )
            .ok()?;

            let _ = ShowWindow(child, SW_SHOW);
            Some(Self {
                hwnd: child.0 as isize,
            })
        }
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    pub fn set_bounds(&self, x: i32, y: i32, w: i32, h: i32) {
        if self.hwnd == 0 {
            return;
        }
        unsafe {
            let _ = MoveWindow(
                HWND(self.hwnd as *mut _),
                x,
                y,
                w.max(160),
                h.max(90),
                true,
            );
        }
    }

    pub fn set_visible(&self, visible: bool) {
        if self.hwnd == 0 {
            return;
        }
        unsafe {
            let _ = ShowWindow(
                HWND(self.hwnd as *mut _),
                if visible { SW_SHOW } else { SW_HIDE },
            );
        }
    }
}

impl Drop for VideoHostWindow {
    fn drop(&mut self) {
        if self.hwnd != 0 {
            unsafe {
                let _ = DestroyWindow(HWND(self.hwnd as *mut _));
            }
            self.hwnd = 0;
        }
    }
}
