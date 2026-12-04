//! Minimal hand-written libmpv bindings (client API + OpenGL render API) and the two ways the
//! spike shows video: `window` (mpv's own Wayland window, vo=gpu-next) and `embed` (vo=libmpv
//! rendered into a GtkGLArea under the transparent webview). Throwaway.

use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::{Mutex, OnceLock};

#[repr(C)]
pub struct MpvHandle {
    _p: [u8; 0],
}
#[repr(C)]
pub struct MpvRenderContext {
    _p: [u8; 0],
}
#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}
#[repr(C)]
struct MpvEventLogMessage {
    prefix: *const c_char,
    level: *const c_char,
    text: *const c_char,
    log_level: c_int,
}
#[repr(C)]
struct MpvEventEndFile {
    reason: c_int,
    error: c_int,
}
#[repr(C)]
pub struct MpvRenderParam {
    pub kind: c_int,
    pub data: *mut c_void,
}
#[repr(C)]
pub struct MpvOpenGlInitParams {
    pub get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    pub get_proc_address_ctx: *mut c_void,
}
#[repr(C)]
pub struct MpvOpenGlFbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

#[link(name = "mpv")]
extern "C" {
    fn mpv_create() -> *mut MpvHandle;
    fn mpv_initialize(h: *mut MpvHandle) -> c_int;
    fn mpv_set_option_string(h: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
    fn mpv_set_property_string(h: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
    fn mpv_command(h: *mut MpvHandle, args: *mut *const c_char) -> c_int;
    fn mpv_get_property_string(h: *mut MpvHandle, name: *const c_char) -> *mut c_char;
    fn mpv_free(p: *mut c_void);
    fn mpv_wait_event(h: *mut MpvHandle, timeout: f64) -> *mut MpvEvent;
    fn mpv_error_string(e: c_int) -> *const c_char;
    fn mpv_request_log_messages(h: *mut MpvHandle, level: *const c_char) -> c_int;
    pub fn mpv_render_context_create(res: *mut *mut MpvRenderContext, h: *mut MpvHandle, params: *mut MpvRenderParam) -> c_int;
    pub fn mpv_render_context_set_update_callback(ctx: *mut MpvRenderContext, cb: unsafe extern "C" fn(*mut c_void), d: *mut c_void);
    pub fn mpv_render_context_update(ctx: *mut MpvRenderContext) -> u64;
    pub fn mpv_render_context_render(ctx: *mut MpvRenderContext, params: *mut MpvRenderParam) -> c_int;
}

pub const RENDER_API_TYPE: c_int = 1;
pub const RENDER_OPENGL_INIT_PARAMS: c_int = 2;
pub const RENDER_OPENGL_FBO: c_int = 3;
pub const RENDER_FLIP_Y: c_int = 4;
pub const RENDER_WL_DISPLAY: c_int = 9;

pub struct Mpv {
    pub h: *mut MpvHandle,
    pub events: Mutex<VecDeque<serde_json::Value>>,
}
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

pub static MPV: OnceLock<Mpv> = OnceLock::new();

fn cs(s: &str) -> CString {
    CString::new(s).unwrap()
}
fn err(e: c_int) -> String {
    unsafe { CStr::from_ptr(mpv_error_string(e)).to_string_lossy().into_owned() }
}

impl Mpv {
    /// `embed`: vo=libmpv (the shell renders); otherwise mpv opens its own window.
    pub fn create(embed: bool, hwdec: &str) -> &'static Mpv {
        let h = unsafe { mpv_create() };
        assert!(!h.is_null(), "mpv_create");
        let opt = |k: &str, v: &str| unsafe {
            let r = mpv_set_option_string(h, cs(k).as_ptr(), cs(v).as_ptr());
            if r < 0 {
                eprintln!("[mpv] option {k}={v}: {}", err(r));
            }
        };
        opt("vo", if embed { "libmpv" } else { "gpu-next" });
        opt("hwdec", hwdec);
        opt("idle", "yes");
        opt("keep-open", "yes");
        opt("terminal", "no");
        opt("input-default-bindings", "no");
        opt("osc", "no");
        opt("ao", "pipewire,pulse");
        opt("audio-channels", "auto");
        opt("title", "TruckBed (mpv)");
        opt("wayland-app-id", "dev.truckbed.c2spike.mpv");
        opt("cache", "yes");
        opt("sub-auto", "no");
        if let Ok(extra) = std::env::var("C2_MPV_OPTS") {
            for kv in extra.split_whitespace() {
                if let Some((k, v)) = kv.split_once('=') {
                    opt(k, v);
                }
            }
        }
        let r = unsafe { mpv_initialize(h) };
        assert!(r >= 0, "mpv_initialize: {}", err(r));
        unsafe { mpv_request_log_messages(h, cs("v").as_ptr()) };
        let mpv = MPV.get_or_init(|| Mpv { h, events: Mutex::new(VecDeque::new()) });
        std::thread::spawn(|| MPV.get().unwrap().event_loop());
        mpv
    }

    pub fn command(&self, args: &[String]) -> Result<(), String> {
        let c: Vec<CString> = args.iter().map(|a| cs(a)).collect();
        let mut p: Vec<*const c_char> = c.iter().map(|a| a.as_ptr()).collect();
        p.push(std::ptr::null());
        let r = unsafe { mpv_command(self.h, p.as_mut_ptr()) };
        if r < 0 { Err(format!("{args:?}: {}", err(r))) } else { Ok(()) }
    }
    pub fn set(&self, k: &str, v: &str) -> Result<(), String> {
        let r = unsafe { mpv_set_property_string(self.h, cs(k).as_ptr(), cs(v).as_ptr()) };
        if r < 0 { Err(format!("{k}={v}: {}", err(r))) } else { Ok(()) }
    }
    pub fn get(&self, k: &str) -> Option<String> {
        let p = unsafe { mpv_get_property_string(self.h, cs(k).as_ptr()) };
        if p.is_null() {
            return None;
        }
        let s = unsafe { CStr::from_ptr(p).to_string_lossy().into_owned() };
        unsafe { mpv_free(p as *mut c_void) };
        Some(s)
    }

    fn event_loop(&self) {
        loop {
            let e = unsafe { &*mpv_wait_event(self.h, -1.0) };
            let name = match e.event_id {
                1 => return, // shutdown
                2 => {
                    let m = unsafe { &*(e.data as *const MpvEventLogMessage) };
                    let s = |p: *const c_char| unsafe { CStr::from_ptr(p).to_string_lossy().into_owned() };
                    let (prefix, text) = (s(m.prefix), s(m.text));
                    // Keep stdout readable: decoder/hwdec/vo/audio lines and anything worse than info.
                    if m.log_level <= 30
                        || ["vd", "ad", "vo/", "ao/", "hwdec", "vaapi", "cplayer", "demux", "ffmpeg"].iter().any(|k| prefix.starts_with(k))
                    {
                        print!("[mpv/{prefix}:{}] {text}", s(m.level));
                    }
                    continue;
                }
                6 => "start-file",
                7 => {
                    let d = unsafe { &*(e.data as *const MpvEventEndFile) };
                    let ev = serde_json::json!({"event":"end-file","reason":d.reason,"error": if d.error < 0 { err(d.error) } else { String::new() }});
                    println!("[mpv] {ev}");
                    self.events.lock().unwrap().push_back(ev);
                    continue;
                }
                8 => "file-loaded",
                17 => "video-reconfig",
                18 => "audio-reconfig",
                20 => "seek",
                21 => "playback-restart",
                _ => continue,
            };
            self.events.lock().unwrap().push_back(serde_json::json!({ "event": name }));
        }
    }
}
