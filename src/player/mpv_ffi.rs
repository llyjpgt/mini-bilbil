use crate::bili::{BILI_REFERER, BILI_UA};
use libloading::Library;
use std::ffi::{c_char, c_double, c_int, c_void, CString};
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, OnceLock};

const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;

pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;

pub const MPV_END_FILE_REASON_EOF: c_int = 0;

#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvEventEndFile {
    pub reason: c_int,
    pub error: c_int,
}

type FnCreate = unsafe extern "C" fn() -> *mut c_void;
type FnInitialize = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnSetOptionString = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnSetOption = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type FnSetProperty = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type FnGetProperty = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type FnCommand = unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int;
type FnWaitEvent = unsafe extern "C" fn(*mut c_void, c_double) -> *mut MpvEvent;
type FnTerminateDestroy = unsafe extern "C" fn(*mut c_void);

struct MpvSymbols {
    _lib: Library,
    create: FnCreate,
    initialize: FnInitialize,
    set_option_string: FnSetOptionString,
    set_option: FnSetOption,
    set_property: FnSetProperty,
    get_property: FnGetProperty,
    command: FnCommand,
    wait_event: FnWaitEvent,
    terminate_destroy: FnTerminateDestroy,
}

unsafe impl Send for MpvSymbols {}
unsafe impl Sync for MpvSymbols {}

static MPV_LIB: OnceLock<Result<Arc<MpvSymbols>, String>> = OnceLock::new();

fn candidate_dll_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("libmpv-2.dll"));
            paths.push(dir.join("runtime").join("libmpv-2.dll"));
            if let Some(p1) = dir.parent() {
                paths.push(p1.join("runtime").join("libmpv-2.dll"));
                if let Some(p2) = p1.parent() {
                    paths.push(p2.join("runtime").join("libmpv-2.dll"));
                }
            }
        }
    }
    paths.push(PathBuf::from("runtime").join("libmpv-2.dll"));
    paths.push(PathBuf::from("libmpv-2.dll"));
    paths
}

fn load_mpv_symbols() -> Result<Arc<MpvSymbols>, String> {
    MPV_LIB
        .get_or_init(|| unsafe {
            let mut last_err = String::from("未找到 libmpv-2.dll");
            let mut loaded: Option<Library> = None;
            for p in candidate_dll_paths() {
                if p.exists() || p == PathBuf::from("libmpv-2.dll") {
                    match Library::new(&p) {
                        Ok(lib) => {
                            loaded = Some(lib);
                            break;
                        }
                        Err(e) => {
                            last_err = format!("加载 {} 失败: {e}", p.display());
                        }
                    }
                }
            }
            let lib = loaded.ok_or(last_err)?;

            let create = *lib
                .get::<FnCreate>(b"mpv_create\0")
                .map_err(|e| format!("符号 mpv_create 缺失: {e}"))?;
            let initialize = *lib
                .get::<FnInitialize>(b"mpv_initialize\0")
                .map_err(|e| format!("符号 mpv_initialize 缺失: {e}"))?;
            let set_option_string = *lib
                .get::<FnSetOptionString>(b"mpv_set_option_string\0")
                .map_err(|e| format!("符号 mpv_set_option_string 缺失: {e}"))?;
            let set_option = *lib
                .get::<FnSetOption>(b"mpv_set_option\0")
                .map_err(|e| format!("符号 mpv_set_option 缺失: {e}"))?;
            let set_property = *lib
                .get::<FnSetProperty>(b"mpv_set_property\0")
                .map_err(|e| format!("符号 mpv_set_property 缺失: {e}"))?;
            let get_property = *lib
                .get::<FnGetProperty>(b"mpv_get_property\0")
                .map_err(|e| format!("符号 mpv_get_property 缺失: {e}"))?;
            let command = *lib
                .get::<FnCommand>(b"mpv_command\0")
                .map_err(|e| format!("符号 mpv_command 缺失: {e}"))?;
            let wait_event = *lib
                .get::<FnWaitEvent>(b"mpv_wait_event\0")
                .map_err(|e| format!("符号 mpv_wait_event 缺失: {e}"))?;
            let terminate_destroy = *lib
                .get::<FnTerminateDestroy>(b"mpv_terminate_destroy\0")
                .map_err(|e| format!("符号 mpv_terminate_destroy 缺失: {e}"))?;

            Ok(Arc::new(MpvSymbols {
                _lib: lib,
                create,
                initialize,
                set_option_string,
                set_option,
                set_property,
                get_property,
                command,
                wait_event,
                terminate_destroy,
            }))
        })
        .clone()
}

pub struct MpvHandle {
    sym: Arc<MpvSymbols>,
    ctx: *mut c_void,
}

unsafe impl Send for MpvHandle {}

impl MpvHandle {
    /// Ultra-low-memory pure audio mpv handle (vo=null, vid=no, 4MiB max demuxer buffer, no Lua/OSC).
    pub fn new_audio_only(volume: f64, start_secs: f64) -> Result<Self, String> {
        let sym = load_mpv_symbols()?;
        let ctx = unsafe { (sym.create)() };
        if ctx.is_null() {
            return Err("mpv_create 返回空指针".to_string());
        }
        let handle = Self { sym, ctx };
        handle.set_opt("config", "no");
        handle.set_opt("terminal", "no");
        handle.set_opt("load-scripts", "no");
        handle.set_opt("osc", "no");
        handle.set_opt("osd-level", "0");
        handle.set_opt("ytdl", "no");
        handle.set_opt("vid", "no");
        handle.set_opt("vo", "null");
        handle.set_opt("audio-display", "no");
        handle.set_opt("cache", "yes");
        handle.set_opt("cache-secs", "12");
        handle.set_opt("demuxer-max-bytes", "4MiB");
        handle.set_opt("demuxer-max-back-bytes", "1MiB");
        handle.set_opt("referrer", BILI_REFERER);
        handle.set_opt("user-agent", BILI_UA);
        handle.set_opt("volume", &format!("{volume:.1}"));
        if start_secs > 0.5 {
            handle.set_opt("start", &format!("{start_secs:.2}"));
        }

        let err = unsafe { (handle.sym.initialize)(handle.ctx) };
        if err < 0 {
            return Err(format!("mpv_initialize 失败 (code {err})"));
        }
        Ok(handle)
    }

    /// On-demand video mpv handle bound to a native Win32 child HWND.
    /// Destroyed immediately when returning to audio-only or minimizing to tray so GPU RAM returns to OS.
    pub fn new_with_video(
        wid: isize,
        volume: f64,
        start_secs: f64,
    ) -> Result<Self, String> {
        let sym = load_mpv_symbols()?;
        let ctx = unsafe { (sym.create)() };
        if ctx.is_null() {
            return Err("mpv_create 返回空指针".to_string());
        }
        let handle = Self { sym, ctx };
        handle.set_opt("config", "no");
        handle.set_opt("terminal", "no");
        handle.set_opt("load-scripts", "no");
        handle.set_opt("osc", "no");
        handle.set_opt("osd-level", "0");
        handle.set_opt("ytdl", "no");
        handle.set_opt("vo", "gpu");
        handle.set_opt("hwdec", "auto-safe");
        handle.set_opt("keepaspect", "yes");
        handle.set_opt("video-sync", "audio");
        handle.set_opt("cache", "yes");
        handle.set_opt("cache-secs", "8");
        handle.set_opt("demuxer-max-bytes", "16MiB");
        handle.set_opt("demuxer-max-back-bytes", "2MiB");
        handle.set_opt("referrer", BILI_REFERER);
        handle.set_opt("user-agent", BILI_UA);
        handle.set_opt("volume", &format!("{volume:.1}"));
        handle.set_opt("mute", "no");
        handle.set_opt("audio-file-auto", "no");
        if start_secs > 0.5 {
            handle.set_opt("start", &format!("{start_secs:.2}"));
        }

        let mut wid_val: i64 = wid as i64;
        let wid_name = CString::new("wid").unwrap();
        unsafe {
            (handle.sym.set_option)(
                handle.ctx,
                wid_name.as_ptr(),
                MPV_FORMAT_INT64,
                &mut wid_val as *mut i64 as *mut c_void,
            );
        }

        let err = unsafe { (handle.sym.initialize)(handle.ctx) };
        if err < 0 {
            return Err(format!("mpv_initialize (video) 失败 (code {err})"));
        }
        Ok(handle)
    }

    fn set_opt(&self, name: &str, value: &str) {
        if let (Ok(k), Ok(v)) = (CString::new(name), CString::new(value)) {
            unsafe {
                (self.sym.set_option_string)(self.ctx, k.as_ptr(), v.as_ptr());
            }
        }
    }

    pub fn load_url(&self, url: &str) -> Result<(), String> {
        self.command(&["loadfile", url, "replace"])
    }

    /// Explicitly attach and select an external DASH audio stream after video FILE_LOADED.
    pub fn add_audio_track(&self, audio_url: &str) -> Result<(), String> {
        self.command(&["audio-add", audio_url, "select"])
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let cstrings: Vec<CString> = args
            .iter()
            .map(|s| CString::new(*s).unwrap_or_else(|_| CString::new("").unwrap()))
            .collect();
        let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(ptr::null());
        let err = unsafe { (self.sym.command)(self.ctx, ptrs.as_ptr()) };
        if err < 0 {
            return Err(format!("mpv 命令失败 (code {err})"));
        }
        Ok(())
    }

    pub fn set_paused(&self, paused: bool) {
        let mut flag: c_int = if paused { 1 } else { 0 };
        if let Ok(name) = CString::new("pause") {
            unsafe {
                (self.sym.set_property)(
                    self.ctx,
                    name.as_ptr(),
                    MPV_FORMAT_FLAG,
                    &mut flag as *mut c_int as *mut c_void,
                );
            }
        }
    }

    pub fn set_volume(&self, volume: f64) {
        let mut v = volume.clamp(0.0, 100.0);
        if let Ok(name) = CString::new("volume") {
            unsafe {
                (self.sym.set_property)(
                    self.ctx,
                    name.as_ptr(),
                    MPV_FORMAT_DOUBLE,
                    &mut v as *mut f64 as *mut c_void,
                );
            }
        }
    }

    pub fn seek_absolute(&self, secs: f64) {
        let _ = self.command(&["seek", &format!("{secs:.2}"), "absolute"]);
    }

    pub fn get_double(&self, prop: &str) -> Option<f64> {
        let name = CString::new(prop).ok()?;
        let mut out: f64 = 0.0;
        let err = unsafe {
            (self.sym.get_property)(
                self.ctx,
                name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                &mut out as *mut f64 as *mut c_void,
            )
        };
        if err >= 0 {
            Some(out)
        } else {
            None
        }
    }

    pub fn get_flag(&self, prop: &str) -> Option<bool> {
        let name = CString::new(prop).ok()?;
        let mut out: c_int = 0;
        let err = unsafe {
            (self.sym.get_property)(
                self.ctx,
                name.as_ptr(),
                MPV_FORMAT_FLAG,
                &mut out as *mut c_int as *mut c_void,
            )
        };
        if err >= 0 {
            Some(out != 0)
        } else {
            None
        }
    }

    /// Non-blocking poll for EOF or FileLoaded events.
    pub fn poll_eof(&self) -> (bool, bool) {
        let mut eof = false;
        let mut loaded = false;
        loop {
            let ev_ptr = unsafe { (self.sym.wait_event)(self.ctx, 0.0) };
            if ev_ptr.is_null() {
                break;
            }
            let ev = unsafe { &*ev_ptr };
            match ev.event_id {
                MPV_EVENT_NONE => break,
                MPV_EVENT_FILE_LOADED => loaded = true,
                MPV_EVENT_END_FILE => {
                    if !ev.data.is_null() {
                        let ef = unsafe { &*(ev.data as *const MpvEventEndFile) };
                        if ef.reason == MPV_END_FILE_REASON_EOF {
                            eof = true;
                        }
                    }
                }
                _ => {}
            }
        }
        (eof, loaded)
    }
}

impl Drop for MpvHandle {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            unsafe {
                (self.sym.terminate_destroy)(self.ctx);
            }
            self.ctx = ptr::null_mut();
        }
    }
}
