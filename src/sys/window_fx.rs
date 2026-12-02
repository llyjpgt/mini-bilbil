use libloading::Library;
use std::ffi::c_void;
use std::mem::size_of;
use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMSBT_TRANSIENTWINDOW, DWMWCP_ROUND,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_CAPTION, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_SYSMENU,
};

/// Bits that cause Windows 11 DWM to paint ghost system min/max/close caption buttons behind
/// a translucent Acrylic frameless window. Stripped both upfront and inside WM_STYLECHANGING.
pub const STRIP_CAPTION_MASK: u32 =
    WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0;

/// Detect Windows 10/11 system app theme (returns true if Light mode, false if Dark mode).
/// Uses advapi32.dll!RegGetValueW dynamically with zero extra crate dependencies.
pub fn detect_windows_light_mode() -> bool {
    type FnRegGetValueW = unsafe extern "system" fn(
        isize,
        *const u16,
        *const u16,
        u32,
        *mut u32,
        *mut c_void,
        *mut u32,
    ) -> i32;

    const HKEY_CURRENT_USER: isize = 0x80000001u32 as i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x00000010;

    unsafe {
        let Ok(lib) = Library::new("advapi32.dll") else {
            return false;
        };
        let Ok(reg_get) = lib.get::<FnRegGetValueW>(b"RegGetValueW\0") else {
            return false;
        };
        let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let value = w!("AppsUseLightTheme");
        let mut data: u32 = 0;
        let mut data_size: u32 = size_of::<u32>() as u32;
        let status = reg_get(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut c_void,
            &mut data_size,
        );
        if status == 0 {
            data != 0
        } else {
            false
        }
    }
}

/// Enable genuine live Windows 11 DWM Acrylic Gaussian blur behind the frameless window,
/// stripping WS_CAPTION/WS_SYSMENU so DWM never draws ghost system min/max/close glyphs.
pub fn apply_window_glass_frame(hwnd_raw: isize, light_mode: bool) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let strip_mask = STRIP_CAPTION_MASK as isize;
        if (style & strip_mask) != 0 {
            let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, style & !strip_mask);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }

        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        let dark: i32 = if light_mode { 0 } else { 1 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const c_void,
            size_of::<i32>() as u32,
        );

        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            size_of::<u32>() as u32,
        );

        let backdrop = DWMSBT_TRANSIENTWINDOW;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const c_void,
            size_of::<u32>() as u32,
        );

        // Claude Warm Editorial Hairline Border (COLORREF 0x00BBGGRR: #E6DFD8 light, #312E2A dark)
        let border_color: u32 = if light_mode { 0x00D8DFE6 } else { 0x002A2E31 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_color as *const u32 as *const c_void,
            size_of::<u32>() as u32,
        );
    }
}
