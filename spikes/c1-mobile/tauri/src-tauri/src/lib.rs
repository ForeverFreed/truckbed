//! C1 spike: a thin Tauri 2 shell. A bundled server picker opens the server's own UI; the
//! `truckbed` plugin injects `window.truckbedShell` (shared/shell.js) at document start and
//! forwards its calls to the Kotlin side (shared/android/TruckBedMedia.kt, Media3).
use tauri::plugin::{Builder as PluginBuilder, TauriPlugin};
use tauri::Runtime;

const SHELL_JS: &str = include_str!("../../../shared/shell.js");

fn truckbed<R: Runtime>() -> TauriPlugin<R> {
    PluginBuilder::new("truckbed")
        .js_init_script(format!("window.__truckbedShellName='tauri-android';\n{SHELL_JS}"))
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            _api.register_android_plugin("dev.truckbed.shell", "TruckBedTauriPlugin")?;
            Ok(())
        })
        .build()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(truckbed())
        .run(tauri::generate_context!())
        .expect("error while running the Tauri shell");
}
