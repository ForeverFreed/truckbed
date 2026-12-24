//! The server binary, run as a separate process: its commands, and starting with settings
//! it can't use.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The server binary with every folder in `dir` and `env` set.
fn server(dir: &Path, env: &[(&str, &str)]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_truckbed-server"));
    command
        .arg("--config-dir")
        .arg(dir)
        .arg("--data-dir")
        .arg(dir.join("data"))
        .arg("--cache-dir")
        .arg(dir.join("cache"))
        .env_remove("RUST_LOG")
        .env_remove("TRUCKBED__LOGGING__LEVEL")
        .env_remove("TRUCKBED__TRANSCODING__TRANSCODE_DIR");
    for (key, value) in env {
        command.env(key, value);
    }
    command
}

/// `truckbed-server settings` with `dir` as the config folder and `env` set, parsed.
fn effective_settings(dir: &Path, env: &[(&str, &str)]) -> serde_json::Value {
    let out = server(dir, env)
        .arg("settings")
        .output()
        .expect("the server binary runs");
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

#[test]
fn a_password_of_digits_works_from_the_environment_and_is_never_printed() {
    let dir = tempfile::tempdir().unwrap();
    let env = [
        ("TRUCKBED__EMAIL__SMTP_PASSWORD", "12345678"),
        ("TRUCKBED__SERVER__NAME", "1984"),
        ("TRUCKBED__SERVER__SHUTDOWN_GRACE_SECS", "7"),
    ];
    let settings = effective_settings(dir.path(), &env);
    assert_eq!(settings["email"]["smtp_password"], "********");
    assert_eq!(settings["server"]["name"], "1984");
    assert_eq!(settings["server"]["shutdown_grace_secs"], 7);

    // In the file it has to be a string; the error says so without printing it.
    let file = dir.path().join("truckbed.toml");
    std::fs::write(&file, "email.smtp_password = 12345678\n").unwrap();
    let out = server(dir.path(), &[]).output().unwrap();
    assert!(!out.status.success());
    let printed = [out.stdout, out.stderr].concat();
    let printed = String::from_utf8_lossy(&printed);
    assert!(printed.contains("email.smtp_password"), "{printed}");
    assert!(!printed.contains("12345678"), "{printed}");
}

/// A running server, stopped when dropped.
struct Running {
    child: Child,
    addr: SocketAddr,
    /// The log lines up to "listening".
    log: Vec<Value>,
    /// The first admin's token.
    token: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Running {
    /// Starts the server on a free port with `settings` added to its config file, waits until
    /// it listens and creates the admin. Fails when the server ends instead.
    fn start(dir: &Path, settings: &str, env: &[(&str, &str)]) -> Self {
        std::fs::write(
            dir.join("truckbed.toml"),
            format!("server.bind = \"127.0.0.1:0\"\nlogging.format = \"json\"\n{settings}"),
        )
        .unwrap();
        let mut child = server(dir, env)
            .env("TRUCKBED__TRANSCODING__HARDWARE_ACCELERATION", "none")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the server binary runs");
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (lines, rx) = mpsc::channel();
        // Reads until the server ends, so its log never fills the pipe.
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                let _ = lines.send(line);
            }
        });
        let mut running = Self {
            child,
            addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            log: Vec::new(),
            token: String::new(),
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while running.addr.port() == 0 {
            let Ok(line) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            else {
                let _ = running.child.kill();
                let mut stderr = String::new();
                let pipe = running.child.stderr.as_mut().unwrap();
                pipe.read_to_string(&mut stderr).unwrap();
                panic!(
                    "the server didn't start listening: {stderr}\n{:#?}",
                    running.log
                );
            };
            let line: Value = serde_json::from_str(&line).expect("the log is JSON");
            if line["message"] == "listening" {
                running.addr = line["addr"].as_str().unwrap().parse().unwrap();
            }
            running.log.push(line);
        }
        let setup_token = std::fs::read_to_string(dir.join("setup-token")).unwrap();
        let (status, admin) = running.request(
            "POST",
            "/setup",
            Some(json!({
                "setupToken": setup_token.trim(),
                "username": "admin",
                "password": "correct horse battery",
            })),
        );
        assert_eq!(status, 201, "{admin}");
        running.token = admin["token"].as_str().unwrap().to_owned();
        running
    }

    /// Sends a request to the API as the admin; the status and the JSON answer.
    fn request(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        let auth = if self.token.is_empty() {
            String::new()
        } else {
            format!("Authorization: Bearer {}\r\n", self.token)
        };
        let mut stream = TcpStream::connect(self.addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        write!(
            stream,
            "{method} /api/v1{path} HTTP/1.1\r\nHost: localhost\r\n{auth}\
             Content-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").expect("a response head");
        let status = head
            .split(' ')
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| panic!("no status in {head}"));
        let body = serde_json::from_str(body)
            .unwrap_or_else(|e| panic!("the answer isn't JSON ({e}): {response}"));
        (status, body)
    }

    /// The `setting_fallback` problems the dashboard lists.
    fn fallbacks(&self) -> Vec<Value> {
        let (status, problems) = self.request("GET", "/system/problems", None);
        assert_eq!(status, 200, "{problems}");
        let problems = problems.as_array().unwrap().iter();
        problems
            .filter(|p| p["code"] == "setting_fallback")
            .cloned()
            .collect()
    }

    /// Whether a warning before "listening" contains `text`.
    fn warned(&self, text: &str) -> bool {
        self.log.iter().any(|line| {
            line["level"] == "WARN" && line["message"].as_str().is_some_and(|m| m.contains(text))
        })
    }
}

/// A path no platform can create a folder at: below a regular file.
fn uncreatable(dir: &Path) -> String {
    let file = dir.join("a-file");
    std::fs::write(&file, "").unwrap();
    file.join("transcodes").to_str().unwrap().to_owned()
}

#[test]
fn an_unusable_conversion_folder_falls_back_to_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let folder = uncreatable(dir.path());
    let settings = format!("transcoding.transcode_dir = {}\n", json!(folder));
    let server = Running::start(dir.path(), &settings, &[]);
    let problems = server.fallbacks();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0]["severity"], "warning");
    assert_eq!(
        problems[0]["params"],
        json!({"setting": "transcoding.transcode_dir"})
    );
    let detail = problems[0]["detail"].as_str().unwrap();
    assert!(detail.starts_with(&folder), "{detail}");
    assert!(server.warned("transcoding.transcode_dir can't be used"));
    assert!(dir.path().join("cache/transcodes").is_dir());

    // Another setting of the section can still be saved, and the folder can be cleared.
    for fields in [json!({"max_height": 1080}), json!({"transcode_dir": null})] {
        let (status, view) = server.request("PUT", "/settings/transcoding", Some(fields));
        assert_eq!(status, 200, "{view}");
    }
}

#[test]
fn an_unusable_conversion_folder_from_the_environment_falls_back_too() {
    let dir = tempfile::tempdir().unwrap();
    let folder = uncreatable(dir.path());
    let env = [("TRUCKBED__TRANSCODING__TRANSCODE_DIR", folder.as_str())];
    let server = Running::start(dir.path(), "", &env);
    assert_eq!(server.fallbacks().len(), 1);
}

#[test]
fn a_bad_log_filter_falls_back_to_info() {
    let dir = tempfile::tempdir().unwrap();
    let bad = "logging.level = \"info,truckbed_api=loud\"\n";
    let server = Running::start(dir.path(), bad, &[]);
    let problems = server.fallbacks();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0]["params"], json!({"setting": "logging.level"}));
    let detail = problems[0]["detail"].as_str().unwrap();
    assert!(detail.contains("info,truckbed_api=loud"), "{detail}");
    assert!(server.warned("logging.level can't be used"));
}

/// Read as the name of a part of the server, a misspelled level would silence the log.
#[test]
fn a_misspelled_log_level_in_the_file_falls_back_to_info() {
    let dir = tempfile::tempdir().unwrap();
    let server = Running::start(dir.path(), "logging.level = \"inof\"\n", &[]);
    let problems = server.fallbacks();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0]["params"], json!({"setting": "logging.level"}));
    assert!(server.warned("logging.level can't be used"));
}

/// `RUST_LOG` wins over the setting, and one that doesn't parse only leaves a warning: it
/// isn't a setting the dashboard could change.
#[test]
fn rust_log_wins_and_a_bad_one_falls_back() {
    let dir = tempfile::tempdir().unwrap();
    let bad = "logging.level = \"info,truckbed_api=loud\"\n";
    let server = Running::start(dir.path(), bad, &[("RUST_LOG", "debug")]);
    assert_eq!(server.fallbacks(), [] as [Value; 0]);
    assert!(server.log.iter().any(|line| line["level"] == "DEBUG"));

    let dir = tempfile::tempdir().unwrap();
    let server = Running::start(dir.path(), "", &[("RUST_LOG", "info,truckbed_api=loud")]);
    assert_eq!(server.fallbacks(), [] as [Value; 0]);
    assert!(server.warned("RUST_LOG can't be used"));
}

/// Saving and importing refuse a value the server couldn't start with, name the field, and
/// leave the config file as it was.
#[test]
fn unusable_values_are_refused_when_saved_or_imported() {
    let dir = tempfile::tempdir().unwrap();
    let folder = uncreatable(dir.path());
    let server = Running::start(dir.path(), "# keep me\n", &[]);
    let file = dir.path().join("truckbed.toml");
    let before = std::fs::read_to_string(&file).unwrap();
    let toml =
        |setting: &str, value: &str| json!({"toml": format!("{setting} = {}\n", json!(value))});
    let level = "info,truckbed_api=loud";
    let misspelled = json!({"level": "inof"});
    for (method, path, body, field) in [
        (
            "PUT",
            "/settings/transcoding",
            json!({"transcode_dir": folder}),
            "transcode_dir",
        ),
        ("PUT", "/settings/logging", json!({"level": level}), "level"),
        ("PUT", "/settings/logging", misspelled, "level"),
        (
            "POST",
            "/settings/import",
            toml("transcoding.transcode_dir", &folder),
            "transcode_dir",
        ),
        (
            "POST",
            "/settings/import",
            toml("logging.level", level),
            "level",
        ),
    ] {
        let (status, error) = server.request(method, path, Some(body));
        assert_eq!(status, 400, "{path} {field}: {error}");
        assert_eq!(error["code"], "invalid_settings");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains(&format!("{field}: ")), "{message}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before, "{field}");
    }

    // Ones that work are saved; the folder is created and left empty.
    let good = dir.path().join("new/transcodes");
    for (path, body) in [
        (
            "/settings/transcoding",
            json!({"transcode_dir": good.to_str().unwrap()}),
        ),
        (
            "/settings/logging",
            json!({"level": "info,truckbed_api=debug"}),
        ),
    ] {
        let (status, view) = server.request("PUT", path, Some(body));
        assert_eq!(status, 200, "{path}: {view}");
    }
    assert_eq!(std::fs::read_dir(&good).unwrap().count(), 0);
}

/// The folders the server creates are its owner's alone; one that exists keeps its mode.
#[cfg(unix)]
#[test]
fn new_folders_and_the_database_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir(&config).unwrap();
    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _server = Running::start(&config, "", &[]);
    assert_eq!(mode(&config), 0o755);
    assert_eq!(mode(&config.join("data")), 0o700);
    assert_eq!(mode(&config.join("data/truckbed.db")), 0o600);
}

/// A folder that exists but can't be written, e.g. one owned by another user in a container.
#[cfg(unix)]
#[test]
fn a_read_only_conversion_folder_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("read-only");
    std::fs::create_dir(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    let tried = truckbed_server::config::try_folder(&folder);
    // Root writes anywhere, so there the folder is usable.
    let root = std::fs::write(folder.join("probe"), "").is_ok();
    assert_eq!(tried.is_ok(), root, "{tried:?}");
}
