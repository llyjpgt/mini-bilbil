use std::ffi::c_void;
use std::sync::OnceLock;
use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
};

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *const c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut c_void;

    fn CreateEventW(
        lp_event_attributes: *const c_void,
        b_manual_reset: i32,
        b_initial_state: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
}

static WAKE_EVENT_RAW: OnceLock<isize> = OnceLock::new();

/// Ensures only one `mini bilbil` process runs at a time.
/// Launching a second copy wakes the existing instance and exits immediately.
pub struct SingleInstanceGuard {
    mutex: HANDLE,
    wake_event: HANDLE,
}

impl SingleInstanceGuard {
    pub fn acquire() -> Option<Self> {
        unsafe {
            let mutex_ptr = CreateMutexW(
                std::ptr::null(),
                0,
                w!("Local\\MiniBilbilSingleInstanceMutex").as_ptr(),
            );
            let mutex = HANDLE(mutex_ptr);
            if mutex.is_invalid() {
                return Some(Self {
                    mutex: HANDLE::default(),
                    wake_event: HANDLE::default(),
                });
            }

            if GetLastError() == ERROR_ALREADY_EXISTS {
                // Signal the running instance to show & focus its window, then exit duplicate.
                if let Ok(ev) = OpenEventW(
                    EVENT_MODIFY_STATE,
                    false,
                    w!("Local\\MiniBilbilWakeEvent"),
                ) {
                    let _ = SetEvent(ev);
                    let _ = CloseHandle(ev);
                }
                let _ = CloseHandle(mutex);
                return None;
            }

            let wake_ptr = CreateEventW(
                std::ptr::null(),
                0,
                0,
                w!("Local\\MiniBilbilWakeEvent").as_ptr(),
            );
            let wake_event = HANDLE(wake_ptr);
            if !wake_event.is_invalid() {
                let _ = WAKE_EVENT_RAW.set(wake_event.0 as isize);
            }

            Some(Self { mutex, wake_event })
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.wake_event.is_invalid() {
                let _ = CloseHandle(self.wake_event);
            }
            if !self.mutex.is_invalid() {
                let _ = CloseHandle(self.mutex);
            }
        }
    }
}

/// Non-blocking check polled by the primary instance's UI tick.
/// Returns `true` when a second launch asked us to restore & focus the main window.
pub fn poll_wake_signal() -> bool {
    let Some(&raw) = WAKE_EVENT_RAW.get() else {
        return false;
    };
    if raw == 0 {
        return false;
    }
    unsafe { WaitForSingleObject(HANDLE(raw as _), 0) == WAIT_OBJECT_0 }
}
