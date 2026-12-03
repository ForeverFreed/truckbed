fn main() {
    // The inline `nitrate` plugin needs an ACL manifest: remote origins always go through the ACL.
    tauri_build::try_build(tauri_build::Attributes::new().plugin(
        "nitrate",
        tauri_build::InlinedPlugin::new()
            .commands(&["call"])
            .default_permission(tauri_build::DefaultPermissionRule::AllowAllCommands),
    ))
    .expect("tauri-build");
}
