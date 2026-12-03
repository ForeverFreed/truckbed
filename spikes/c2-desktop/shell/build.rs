fn main() {
    // App commands get permissions (allow-<name>) so a capability can grant them to the
    // server's remote origin, which is added at runtime once the server is picked.
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "log",
            "quit",
            "proc_stats",
            "audio_streams",
            "save_png",
            "snapshot",
            "set_fullscreen",
            "is_fullscreen",
            "mpv_load",
            "mpv_command",
            "mpv_set",
            "mpv_poll",
            "mpv_stop",
        ]),
    ))
    .expect("tauri build");
}
