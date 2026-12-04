//! C2 spike: a minimal Linux desktop shell. It opens a TruckBed server's own web UI and injects
//! `window.truckbedShell` (name "linux-desktop") before the UI loads. With C2_PLAYER=mpv-window or
//! mpv-embed the bridge's `createPlayer` drives libmpv through the commands below.
//! Throwaway code: see spikes/c2-desktop/README.md.

mod mpv;

use std::cell::RefCell;
use std::ffi::{c_char, c_void, CString};
use std::io::Write;
use std::sync::OnceLock;
use std::time::Instant;

use base64::Engine;
use gtk::prelude::*;
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};

static T0: OnceLock<Instant> = OnceLock::new();

fn ms() -> u128 {
    T0.get().unwrap().elapsed().as_millis()
}
fn shots_dir() -> String {
    std::env::var("C2_SHOTS").unwrap_or_else(|_| "/state/c2/shots".into())
}

#[tauri::command]
fn log(line: String) {
    println!("[c2 +{}ms] {line}", ms());
    let _ = std::io::stdout().flush();
}

#[tauri::command]
fn quit(app: tauri::AppHandle) {
    println!("[c2 +{}ms] quit", ms());
    if let Some(m) = mpv::MPV.get() {
        let _ = m.command(&["quit".into()]);
    }
    app.exit(0);
}

/// CPU ticks, memory and GPU engine time for every process in the container (the shell, its
/// WebKit web/network processes and their GStreamer threads), for the harness to diff.
#[tauri::command]
fn proc_stats() -> serde_json::Value {
    let mut procs = Vec::new();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid = e.file_name().to_string_lossy().into_owned();
        if !pid.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { continue };
        let (Some(l), Some(r)) = (stat.find('('), stat.rfind(')')) else { continue };
        let comm = stat[l + 1..r].to_string();
        let f: Vec<&str> = stat[r + 2..].split_whitespace().collect();
        let ticks: u64 = f.get(11).and_then(|x| x.parse().ok()).unwrap_or(0) + f.get(12).and_then(|x| x.parse().ok()).unwrap_or(0);
        let rollup = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).unwrap_or_default();
        let kb = |k: &str| {
            rollup
                .lines()
                .find(|l| l.starts_with(k))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|x| x.parse::<u64>().ok())
                .unwrap_or(0)
        };
        // amdgpu reports per-client engine time in fdinfo (drm-engine-gfx/dec/enc..., ns).
        let mut engines = serde_json::Map::new();
        let mut seen = std::collections::HashSet::new();
        for fd in std::fs::read_dir(format!("/proc/{pid}/fdinfo")).into_iter().flatten().flatten() {
            let info = std::fs::read_to_string(fd.path()).unwrap_or_default();
            let client = info.lines().find(|l| l.starts_with("drm-client-id")).map(str::to_owned);
            if let Some(c) = client {
                if !seen.insert(c) {
                    continue;
                }
            } else {
                continue;
            }
            for line in info.lines().filter(|l| l.starts_with("drm-engine-")) {
                let mut it = line.split_whitespace();
                let k = it.next().unwrap_or("").trim_end_matches(':').to_string();
                let v: u64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                let cur = engines.get(&k).and_then(|x| x.as_u64()).unwrap_or(0);
                engines.insert(k, (cur + v).into());
            }
        }
        procs.push(serde_json::json!({"pid": pid, "comm": comm, "ticks": ticks, "rssKb": kb("Rss:"), "pssKb": kb("Pss:"), "gpuNs": engines}));
    }
    let gpu_busy = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("device/gpu_busy_percent")).ok())
        .next()
        .and_then(|s| s.trim().parse::<u64>().ok());
    serde_json::json!({"t": ms(), "clkTck": unsafe { libc::sysconf(libc::_SC_CLK_TCK) }, "gpuBusy": gpu_busy, "procs": procs})
}

/// The app's PipeWire output streams and their negotiated format (channels, rate), to check
/// whether 5.1/7.1 reaches the sound server as multichannel or gets downmixed first.
#[tauri::command]
fn audio_streams() -> serde_json::Value {
    let out = std::process::Command::new("pw-dump").env("PIPEWIRE_REMOTE", "pipewire-0").output();
    let Ok(out) = out else { return serde_json::json!("pw-dump failed") };
    let all: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let mut res = Vec::new();
    for o in all.as_array().into_iter().flatten() {
        let props = &o["info"]["props"];
        if props["media.class"] != "Stream/Output/Audio" {
            continue;
        }
        res.push(serde_json::json!({
            "app": props["application.name"], "node": props["node.name"], "pid": props["application.process.id"],
            "format": o["info"]["params"]["Format"], "state": o["info"]["state"],
        }));
    }
    serde_json::Value::Array(res)
}

#[tauri::command]
fn save_png(name: String, data_url: String) -> Result<String, String> {
    let b64 = data_url.split_once(',').map(|x| x.1).unwrap_or(&data_url);
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| e.to_string())?;
    let path = format!("{}/{name}.png", shots_dir());
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    println!("[c2 +{}ms] saved {path}", ms());
    Ok(path)
}

/// Two screenshots: WebKit's own snapshot of the page, and the whole GTK window drawn into an
/// image (includes the mpv GLArea under the page in embed mode).
#[tauri::command]
fn snapshot(window: WebviewWindow, name: String) -> Result<(), String> {
    let dir = shots_dir();
    window
        .with_webview(move |pw| {
            let wv = pw.inner();
            let page = format!("{dir}/{name}-page.png");
            wv.snapshot(SnapshotRegion::Visible, SnapshotOptions::NONE, None::<&gio::Cancellable>, move |r| match r {
                Ok(s) => match cairo::ImageSurface::try_from(s) {
                    Ok(img) => {
                        let mut f = std::fs::File::create(&page).unwrap();
                        let _ = img.write_to_png(&mut f);
                        println!("[c2 +{}ms] saved {page}", ms());
                    }
                    Err(_) => println!("[c2] snapshot: not an image surface"),
                },
                Err(e) => println!("[c2] snapshot failed: {e}"),
            });
            if let Some(top) = wv.toplevel() {
                let (w, h) = (top.allocated_width(), top.allocated_height());
                if let Ok(img) = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h) {
                    let cr = cairo::Context::new(&img).unwrap();
                    top.draw(&cr);
                    drop(cr);
                    let path = format!("{dir}/{name}-window.png");
                    let mut f = std::fs::File::create(&path).unwrap();
                    let _ = img.write_to_png(&mut f);
                    println!("[c2 +{}ms] saved {path}", ms());
                }
            }
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_fullscreen(window: WebviewWindow, on: bool) -> Result<(), String> {
    window.set_fullscreen(on).map_err(|e| e.to_string())
}
#[tauri::command]
fn is_fullscreen(window: WebviewWindow) -> bool {
    window.is_fullscreen().unwrap_or(false)
}

fn mpv() -> Result<&'static mpv::Mpv, String> {
    mpv::MPV.get().ok_or_else(|| "mpv is not enabled (C2_PLAYER)".to_string())
}

/// Load a URL from the page. The server's session cookie is HttpOnly, so the shell reads it
/// from WebKit's cookie store and hands it to mpv as a header.
#[tauri::command]
async fn mpv_load(window: WebviewWindow, url: String, start: f64) -> Result<(), String> {
    let m = mpv()?;
    let parsed: tauri::Url = url.parse().map_err(|e: url::ParseError| e.to_string())?;
    let cookies = window.cookies_for_url(parsed).map_err(|e| e.to_string())?;
    let header: Vec<String> = cookies.iter().map(|c| format!("{}={}", c.name(), c.value())).collect();
    m.set("http-header-fields", &if header.is_empty() { String::new() } else { format!("Cookie: {}", header.join("; ")) })?;
    m.set("start", &format!("{start}"))?;
    println!("[c2 +{}ms] mpv load {url} start={start} cookies={}", ms(), header.len());
    m.command(&["loadfile".into(), url, "replace".into()])
}
#[tauri::command]
fn mpv_command(args: Vec<String>) -> Result<(), String> {
    mpv()?.command(&args)
}
#[tauri::command]
fn mpv_set(name: String, value: String) -> Result<(), String> {
    mpv()?.set(&name, &value)
}
const POLLED: &[&str] = &[
    "time-pos", "duration", "pause", "eof-reached", "paused-for-cache", "seeking", "idle-active", "demuxer-cache-time",
    "mute", "volume", "vid", "sid", "width", "height", "hwdec-current", "video-codec", "audio-codec-name",
    "audio-params/channel-count", "audio-params/hr-channels", "frame-drop-count", "decoder-frame-drop-count", "estimated-frame-number",
    "avsync", "estimated-vf-fps", "video-params/gamma", "video-params/primaries", "video-params/pixelformat", "video-out-params/pixelformat",
    "current-vo", "current-ao", "file-format",
];
#[tauri::command]
fn mpv_poll(tracks: bool) -> Result<serde_json::Value, String> {
    let m = mpv()?;
    let mut props = serde_json::Map::new();
    for p in POLLED {
        if let Some(v) = m.get(p) {
            props.insert((*p).into(), v.into());
        }
    }
    if tracks {
        if let Some(t) = m.get("track-list") {
            props.insert("track-list".into(), serde_json::from_str(&t).unwrap_or(serde_json::Value::Null));
        }
    }
    let events: Vec<_> = m.events.lock().unwrap().drain(..).collect();
    Ok(serde_json::json!({"props": props, "events": events}))
}
#[tauri::command]
fn mpv_stop() -> Result<(), String> {
    mpv()?.command(&["stop".into()])
}

// ---- mpv inside the window: a GtkGLArea under the (transparent) webview -------------------

#[link(name = "EGL")]
extern "C" {
    fn eglGetProcAddress(name: *const c_char) -> *mut c_void;
}
extern "C" {
    fn gdk_wayland_display_get_wl_display(d: *mut c_void) -> *mut c_void;
    fn gdk_wayland_display_get_type() -> usize;
    fn g_type_check_instance_is_a(i: *mut c_void, t: usize) -> i32;
}
unsafe extern "C" fn get_proc(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    eglGetProcAddress(name)
}

struct Render(*mut mpv::MpvRenderContext);
thread_local! {
    static AREA: RefCell<Option<gtk::GLArea>> = const { RefCell::new(None) };
    static RENDER: RefCell<Option<Render>> = const { RefCell::new(None) };
}
unsafe extern "C" fn on_mpv_update(_: *mut c_void) {
    glib::idle_add(|| {
        AREA.with(|a| {
            if let Some(a) = a.borrow().as_ref() {
                a.queue_render();
            }
        });
        glib::ControlFlow::Break
    });
}
type GlGetIntegerv = unsafe extern "C" fn(u32, *mut i32);

fn embed_mpv(window: &WebviewWindow) -> Result<(), String> {
    let vbox = window.default_vbox().map_err(|e| e.to_string())?;
    let children = vbox.children();
    println!("[c2] vbox children: {:?}", children.iter().map(|c| c.type_().name()).collect::<Vec<_>>());
    let webview = children.last().cloned().ok_or("no webview widget")?;
    vbox.remove(&webview);
    let overlay = gtk::Overlay::new();
    let area = gtk::GLArea::new();
    area.set_auto_render(false);
    overlay.add(&area);
    overlay.add_overlay(&webview);
    vbox.pack_start(&overlay, true, true, 0);

    area.connect_realize(|area| {
        area.make_current();
        if let Some(e) = area.error() {
            println!("[c2] GLArea error: {e}");
            return;
        }
        let m = mpv::MPV.get().unwrap();
        let api = CString::new("opengl").unwrap();
        let mut init = mpv::MpvOpenGlInitParams { get_proc_address: get_proc, get_proc_address_ctx: std::ptr::null_mut() };
        // VAAPI interop (zero-copy EGL dmabuf import) needs the native display.
        let mut wl: *mut c_void = std::ptr::null_mut();
        if let Some(d) = gdk::Display::default() {
            use glib::translate::ToGlibPtr;
            let p: *mut gdk::ffi::GdkDisplay = d.to_glib_none().0;
            if unsafe { g_type_check_instance_is_a(p as *mut c_void, gdk_wayland_display_get_type()) } != 0 {
                wl = unsafe { gdk_wayland_display_get_wl_display(p as *mut c_void) };
            }
        }
        let mut params = vec![
            mpv::MpvRenderParam { kind: mpv::RENDER_API_TYPE, data: api.as_ptr() as *mut c_void },
            mpv::MpvRenderParam { kind: mpv::RENDER_OPENGL_INIT_PARAMS, data: &mut init as *mut _ as *mut c_void },
        ];
        if !wl.is_null() {
            params.push(mpv::MpvRenderParam { kind: mpv::RENDER_WL_DISPLAY, data: wl });
        }
        params.push(mpv::MpvRenderParam { kind: 0, data: std::ptr::null_mut() });
        let mut ctx: *mut mpv::MpvRenderContext = std::ptr::null_mut();
        let r = unsafe { mpv::mpv_render_context_create(&mut ctx, m.h, params.as_mut_ptr()) };
        println!("[c2 +{}ms] mpv render context: {r} (wl_display {})", ms(), !wl.is_null());
        if r >= 0 {
            unsafe { mpv::mpv_render_context_set_update_callback(ctx, on_mpv_update, std::ptr::null_mut()) };
            RENDER.with(|x| *x.borrow_mut() = Some(Render(ctx)));
        }
    });
    area.connect_render(|area, _| {
        RENDER.with(|r| {
            let Some(Render(ctx)) = r.borrow().as_ref().map(|r| Render(r.0)) else { return };
            unsafe { mpv::mpv_render_context_update(ctx) };
            let get: GlGetIntegerv = unsafe { std::mem::transmute(eglGetProcAddress(c"glGetIntegerv".as_ptr())) };
            let mut fbo = 0i32;
            unsafe { get(0x8CA6, &mut fbo) }; // GL_DRAW_FRAMEBUFFER_BINDING
            let s = area.scale_factor();
            let mut target = mpv::MpvOpenGlFbo { fbo, w: area.allocated_width() * s, h: area.allocated_height() * s, internal_format: 0 };
            let mut flip: i32 = 1;
            let mut params = [
                mpv::MpvRenderParam { kind: mpv::RENDER_OPENGL_FBO, data: &mut target as *mut _ as *mut c_void },
                mpv::MpvRenderParam { kind: mpv::RENDER_FLIP_Y, data: &mut flip as *mut _ as *mut c_void },
                mpv::MpvRenderParam { kind: 0, data: std::ptr::null_mut() },
            ];
            unsafe { mpv::mpv_render_context_render(ctx, params.as_mut_ptr()) };
        });
        glib::Propagation::Stop
    });
    AREA.with(|a| *a.borrow_mut() = Some(area.clone()));
    overlay.show_all();
    // The page has to let the video through.
    window
        .with_webview(|pw| pw.inner().set_background_color(&gdk::RGBA::new(0.0, 0.0, 0.0, 0.0)))
        .map_err(|e| e.to_string())
}

fn main() {
    T0.set(Instant::now()).unwrap();
    let server = std::env::var("C2_SERVER").ok();
    let player = std::env::var("C2_PLAYER").unwrap_or_else(|_| "web".into());
    let hwdec = std::env::var("C2_HWDEC").unwrap_or_else(|_| "vaapi".into());
    let harness = std::env::var("C2_HARNESS").ok();
    let cfg = serde_json::json!({
        "player": player,
        "shim": std::env::var("C2_SHIM").map(|v| v == "1").unwrap_or(false),
        "harness": harness.as_ref().map(|p| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(p).expect("harness plan")).expect("plan json")),
        "user": std::env::var("C2_USER").ok(),
        "password": std::env::var("C2_PASSWORD").ok(),
    });
    let script = format!(
        "window.__C2__ = {cfg};\n{}\n{}",
        include_str!("../inject/shell.js"),
        if harness.is_some() { include_str!("../inject/harness.js") } else { "" }
    );

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            log, quit, proc_stats, audio_streams, save_png, snapshot, set_fullscreen, is_fullscreen, mpv_load, mpv_command, mpv_set, mpv_poll, mpv_stop
        ])
        .setup(move |app| {
            println!("[c2 +{}ms] setup (player={player}, hwdec={hwdec})", ms());
            if player.starts_with("mpv") {
                mpv::Mpv::create(player == "mpv-embed", &hwdec);
                println!("[c2 +{}ms] mpv initialized", ms());
            }
            let url = match &server {
                Some(s) => {
                    // IPC for the picked server's origin only, granted at runtime (no blanket remote access).
                    let origin = s.trim_end_matches('/');
                    app.add_capability(format!(
                        r#"{{"identifier":"server","windows":["main"],"remote":{{"urls":["{origin}/*"]}},
                        "permissions":["core:default","allow-log","allow-quit","allow-proc-stats","allow-audio-streams","allow-save-png","allow-snapshot",
                        "allow-set-fullscreen","allow-is-fullscreen","allow-mpv-load","allow-mpv-command","allow-mpv-set","allow-mpv-poll","allow-mpv-stop"]}}"#
                    ))?;
                    WebviewUrl::External(format!("{origin}/").parse().unwrap())
                }
                None => WebviewUrl::App("index.html".into()),
            };
            let mut b = WebviewWindowBuilder::new(app, "main", url)
                .title("TruckBed")
                .inner_size(1600.0, 900.0)
                .initialization_script(&script)
                .on_page_load(|_, p| println!("[c2 +{}ms] page {:?} {}", ms(), p.event(), p.url()));
            if player == "mpv-embed" {
                b = b.transparent(true);
            }
            let window = b.build()?;
            println!("[c2 +{}ms] window built", ms());
            // The page's console (hls.js/UI errors) on stdout.
            let _ = window.with_webview(|pw| {
                if let Some(s) = WebViewExt::settings(&pw.inner()) {
                    use webkit2gtk::SettingsExt;
                    s.set_enable_write_console_messages_to_stdout(true);
                    println!("[c2] webkit settings: hw-accel {:?}, mediasource {}, webgl {}", s.hardware_acceleration_policy(), s.enables_mediasource(), s.enables_webgl());
                }
            });
            if player == "mpv-embed" {
                embed_mpv(&window).map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("tauri run");
}
