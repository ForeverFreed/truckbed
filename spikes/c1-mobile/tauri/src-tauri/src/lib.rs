//! C1 spike: a thin Tauri 2 shell. A bundled server picker opens the server's own UI; the
//! `nitrate` plugin injects `window.nitrateShell` (shared/shell.js) at document start and
//! forwards its calls to the Kotlin side (shared/android/NitrateMedia.kt, Media3).
use tauri::plugin::{Builder as PluginBuilder, TauriPlugin};
use tauri::Runtime;

const SHELL_JS: &str = include_str!("../../../shared/shell.js");

fn nitrate<R: Runtime>() -> TauriPlugin<R> {
    PluginBuilder::new("nitrate")
        .js_init_script(format!("window.__nitrateShellName='tauri-android';\n{SHELL_JS}"))
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            _api.register_android_plugin("dev.nitrate.shell", "NitrateTauriPlugin")?;
            Ok(())
        })
        .build()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(nitrate())
        .run(tauri::generate_context!())
        .expect("error while running the Tauri shell");
}
