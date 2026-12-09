//! The server binary's commands, run as a separate process.

use std::path::Path;
use std::process::Command;

/// `truckbed-server settings` with `dir` as the config folder and `env` set, parsed.
fn effective_settings(dir: &Path, env: &[(&str, &str)]) -> serde_json::Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_truckbed-server"));
    command
        .arg("--config-dir")
        .arg(dir)
        .arg("--data-dir")
        .arg(dir.join("data"))
        .arg("--cache-dir")
        .arg(dir.join("cache"))
        .arg("settings")
        .env_remove("TRUCKBED__TRANSCODING__TRANSCODE_DIR");
    for (key, value) in env {
        command.env(key, value);
    }
    let out = command.output().expect("the server binary runs");
    assert!(
        out.status.success(),
        "settings failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("the settings command prints JSON")
}

#[test]
fn the_transcode_folder_comes_from_the_file_or_the_environment() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("truckbed.toml"),
        "[transcoding]\ntranscode_dir = \"/from/file\"\n",
    )
    .unwrap();
    let from_file = effective_settings(dir.path(), &[]);
    assert_eq!(from_file["transcoding"]["transcode_dir"], "/from/file");
    let from_env = effective_settings(
        dir.path(),
        &[("TRUCKBED__TRANSCODING__TRANSCODE_DIR", "/from/env")],
    );
    assert_eq!(from_env["transcoding"]["transcode_dir"], "/from/env");
}
