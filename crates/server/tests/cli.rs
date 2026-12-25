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
    server_with(dir, &dir.join("data"), &dir.join("cache"), env)
}

fn server_with(config: &Path, data: &Path, cache: &Path, env: &[(&str, &str)]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_truckbed-server"));
    command
        .arg("--config-dir")
        .arg(config)
        .arg("--data-dir")
        .arg(data)
        .arg("--cache-dir")
        .arg(cache)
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
    /// The lines after it.
    lines: mpsc::Receiver<String>,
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
        let mut running = Self::launch(dir, settings, env);
        running.set_up(dir);
        running
    }

    /// [`start`](Self::start) without creating the admin.
    fn launch(dir: &Path, settings: &str, env: &[(&str, &str)]) -> Self {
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
        let (sender, lines) = mpsc::channel();
        // Reads until the server ends, so its log never fills the pipe.
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
        let mut running = Self {
            child,
            addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            log: Vec::new(),
            lines,
            token: String::new(),
        };
        running.wait_until_listening();
        running
    }

    /// Reads the log until the server says it listens, and notes the address.
    fn wait_until_listening(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(line) = self.lines.recv_timeout(left) else {
                let _ = self.child.kill();
                let mut stderr = String::new();
                let pipe = self.child.stderr.as_mut().unwrap();
                pipe.read_to_string(&mut stderr).unwrap();
                panic!(
                    "the server didn't start listening: {stderr}\n{:#?}",
                    self.log
                );
            };
            let line: Value = serde_json::from_str(&line).expect("the log is JSON");
            let addr = (line["message"] == "listening")
                .then(|| line["addr"].as_str().unwrap().parse().unwrap());
            self.log.push(line);
            if let Some(addr) = addr {
                self.addr = addr;
                return;
            }
        }
    }

    /// Creates the first admin with the setup token in the config folder.
    fn set_up(&mut self, dir: &Path) {
        let setup_token = std::fs::read_to_string(dir.join("setup-token")).unwrap();
        let (status, admin) = self.request(
            "POST",
            "/setup",
            Some(json!({
                "setupToken": setup_token.trim(),
                "username": "admin",
                "password": "correct horse battery",
            })),
        );
        assert_eq!(status, 201, "{admin}");
        self.token = admin["token"].as_str().unwrap().to_owned();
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
        if body.is_empty() {
            return (status, Value::Null);
        }
        let body = serde_json::from_str(body)
            .unwrap_or_else(|e| panic!("the answer isn't JSON ({e}): {response}"));
        (status, body)
    }

    /// The `setting_fallback` problems the dashboard lists.
    fn fallbacks(&self) -> Vec<Value> {
        self.problems("setting_fallback")
    }

    /// The problems with this code the dashboard lists.
    fn problems(&self, code: &str) -> Vec<Value> {
        let (status, problems) = self.request("GET", "/system/problems", None);
        assert_eq!(status, 200, "{problems}");
        let problems = problems.as_array().unwrap().iter();
        problems.filter(|p| p["code"] == code).cloned().collect()
    }

    /// Checks that the server started without exactly these keys, each with the place that
    /// sets it: one warning in the log and one entry in the dashboard's list for each.
    #[track_caller]
    fn left_out(&self, keys: &[(&str, &str)]) {
        let listed = self.problems("setting_unknown");
        assert!(listed.iter().all(|p| p["severity"] == "warning"));
        let listed: Vec<&Value> = listed.iter().map(|p| &p["params"]).collect();
        let wanted: Vec<Value> = keys
            .iter()
            .map(|(key, place)| json!({"setting": key, "place": place}))
            .collect();
        assert_eq!(listed, wanted.iter().collect::<Vec<_>>());
        let warnings: Vec<&str> = self
            .log
            .iter()
            .filter(|line| line["level"] == "WARN")
            .filter_map(|line| line["message"].as_str())
            .filter(|message| message.contains("names no setting"))
            .collect();
        assert_eq!(warnings.len(), keys.len(), "{warnings:?}");
        for ((key, place), warning) in keys.iter().zip(warnings) {
            assert!(
                warning.contains(key) && warning.contains(place),
                "{key}, {place}: {warning}"
            );
        }
    }

    /// Whether a warning before "listening" contains `text`.
    fn warned(&self, text: &str) -> bool {
        self.log.iter().any(|line| {
            line["level"] == "WARN" && line["message"].as_str().is_some_and(|m| m.contains(text))
        })
    }
}

/// Runs a server that has to end by itself with an error; what it printed.
fn refused(mut server: Command) -> String {
    let mut child = server
        .env("TRUCKBED__TRANSCODING__HARDWARE_ACCELERATION", "none")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the server binary runs");
    let (ended, rx) = mpsc::channel();
    let (mut stdout, mut stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    // Both pipes close when the server ends.
    std::thread::spawn(move || {
        let mut printed = String::new();
        let read = stdout
            .read_to_string(&mut printed)
            .and_then(|_| stderr.read_to_string(&mut printed));
        let _ = ended.send(read.map(|_| printed));
    });
    let Ok(printed) = rx.recv_timeout(Duration::from_secs(20)) else {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the server went on running");
    };
    let printed = printed.unwrap();
    assert!(!child.wait().unwrap().success(), "{printed}");
    printed
}

/// Whether a server answers `/health` at `addr`, asked the way the container does.
fn healthy(dir: &Path, addr: SocketAddr) -> bool {
    server(dir, &[("TRUCKBED__SERVER__BIND", &addr.to_string())])
        .arg("healthcheck")
        .output()
        .expect("the server binary runs")
        .status
        .success()
}

#[test]
fn a_second_server_on_the_same_folders_is_refused_and_touches_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = Running::launch(dir.path(), "", &[]);
    let token = std::fs::read_to_string(dir.path().join("setup-token")).unwrap();
    let segment = dir.path().join("cache/transcodes/session-1/0.m4s");
    std::fs::create_dir_all(segment.parent().unwrap()).unwrap();
    std::fs::write(&segment, "video").unwrap();

    let same = first.addr.to_string();
    let other = tempfile::tempdir().unwrap();
    let other_address = [("TRUCKBED__SERVER__BIND", "127.0.0.1:0")];
    for (what, second) in [
        (
            "the same address",
            server(dir.path(), &[("TRUCKBED__SERVER__BIND", &same)]),
        ),
        ("another address", server(dir.path(), &other_address)),
        (
            "only the same cache",
            server_with(
                other.path(),
                other.path(),
                &dir.path().join("cache"),
                &other_address,
            ),
        ),
    ] {
        let printed = refused(second);
        assert!(
            printed.contains("is in use by another"),
            "{what}: {printed}"
        );
        assert!(segment.exists(), "{what}: the playback's folder is gone");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("setup-token")).unwrap(),
            token,
            "{what}"
        );
        assert!(healthy(dir.path(), first.addr), "{what}");
    }

    // The token still works, and what a killed server leaves behind blocks nothing.
    first.set_up(dir.path());
    drop(first);
    let again = Running::launch(dir.path(), "", &[]);
    assert!(healthy(dir.path(), again.addr));
}

/// Windows gives a program's first thread a stack of 1 MiB, an eighth of what Linux gives. The
/// same limit is set here, so the server is known to start and to print its contract with it.
#[cfg(unix)]
#[test]
fn the_server_runs_on_a_first_thread_as_small_as_windows_gives() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("truckbed.toml"),
        "server.bind = \"127.0.0.1:0\"\nlogging.format = \"json\"\n",
    )
    .unwrap();
    let small = |args: &[&str]| {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg("ulimit -s 1024 && exec \"$0\" \"$@\"")
            .arg(env!("CARGO_BIN_EXE_truckbed-server"))
            .arg("--config-dir")
            .arg(dir.path())
            .arg("--data-dir")
            .arg(dir.path().join("data"))
            .arg("--cache-dir")
            .arg(dir.path().join("cache"))
            .args(args)
            .env_remove("RUST_LOG")
            .env_remove("TRUCKBED__LOGGING__LEVEL")
            .env("TRUCKBED__TRANSCODING__HARDWARE_ACCELERATION", "none");
        command
    };

    let contract = small(&["openapi"]).output().unwrap();
    assert!(
        contract.status.success(),
        "{}",
        String::from_utf8_lossy(&contract.stderr)
    );

    let mut child = small(&[])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let (sender, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in stdout.lines().map_while(Result::ok) {
            let _ = sender.send(line);
        }
    });
    let mut server = Running {
        child,
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        log: Vec::new(),
        lines,
        token: String::new(),
    };
    server.wait_until_listening();
    server.set_up(dir.path());
    assert!(server.fallbacks().is_empty());
}

/// On Unix the restarted server is the same process, so the test can follow it.
#[cfg(unix)]
#[test]
fn a_restart_takes_the_folders_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Running::start(dir.path(), "", &[]);
    let (status, _) = server.request("POST", "/system/restart", None);
    assert_eq!(status, 202);
    server.wait_until_listening();
    assert!(healthy(dir.path(), server.addr));
    assert!(refused(self::server(dir.path(), &[])).contains("is in use by another"));
}

/// Docker kills a container 10 seconds after asking it to stop. A connection that never
/// finishes, like a paused video's, uses up the whole grace period, and the server still has
/// watch history, conversions and the database to close after it.
#[cfg(unix)]
#[test]
fn a_stop_with_a_connection_open_ends_before_docker_kills_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Running::start(dir.path(), "", &[]);
    // A request whose body never comes. The server asks for it, so it is being handled.
    let mut open = TcpStream::connect(server.addr).unwrap();
    open.set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    write!(
        open,
        "POST /api/v1/auth/login HTTP/1.1\r\nHost: localhost\r\nExpect: 100-continue\r\n\
         Content-Type: application/json\r\nContent-Length: 10\r\n\r\n"
    )
    .unwrap();
    let mut answer = [0; 12];
    open.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"HTTP/1.1 100");

    let asked = Instant::now();
    let pid = server.child.id().to_string();
    assert!(
        Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .unwrap()
            .success()
    );
    let status = server.child.wait().unwrap();
    let took = asked.elapsed();
    assert!(status.success(), "{status}");
    assert!(took < Duration::from_secs(10), "{took:?}");
    let wal = dir.path().join("data/truckbed.db-wal");
    assert!(!wal.exists(), "the database was closed");
}

#[test]
fn a_taken_port_ends_startup_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = taken.local_addr().unwrap().to_string();
    let printed = refused(server(dir.path(), &[("TRUCKBED__SERVER__BIND", &addr)]));
    assert!(
        printed.contains(&format!("cannot listen on {addr}")),
        "{printed}"
    );
    assert!(!dir.path().join("data/truckbed.db").exists());
    assert!(!dir.path().join("setup-token").exists());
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

/// A key an earlier version had, or a mistyped one: the server starts without it and says so.
/// The next save of its section takes it out of the file, and nothing else.
#[test]
fn a_key_in_the_file_that_names_no_setting_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let settings = "# Mine\n[transcoding]\n# Small screens\nmax_height = 720\n\
                    # Why this one\nno_such_key = 5 # five\nsoftware_preset = \"fast\"\n\n\
                    [metrics]\nno_such_key = \"s3cret\"\nretention_days = 3\n";
    let server = Running::start(dir.path(), settings, &[]);
    let file = dir.path().join("truckbed.toml");
    let place = file.to_str().unwrap();
    server.left_out(&[
        ("metrics.no_such_key", place),
        ("transcoding.no_such_key", place),
    ]);
    assert!(!server.log.iter().any(|l| l.to_string().contains("s3cret")));

    // What the sections do have applies.
    let (status, view) = server.request("GET", "/settings", None);
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["values"]["transcoding"]["max_height"], 720);
    assert_eq!(view["values"]["metrics"]["retention_days"], 3);
    assert!(!view.to_string().contains("no_such_key"), "{view}");

    let before = std::fs::read_to_string(&file).unwrap();
    let change = json!({"max_height": 1080});
    let (status, view) = server.request("PUT", "/settings/transcoding", Some(change));
    assert_eq!(status, 200, "{view}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        before
            .replace("no_such_key = 5 # five\n", "")
            .replace("max_height = 720", "max_height = 1080")
    );
}

#[test]
fn a_variable_that_names_no_setting_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let unknown = "TRUCKBED__TRANSCODING__NO_SUCH_KEY";
    let split = "TRUCKBED__TRANSCODING__MAX__HEIGHT";
    let env = [
        (unknown, "5"),
        (split, "1080"),
        ("TRUCKBED__TRANSCODING__MAX_HEIGHT", "720"),
    ];
    let server = Running::start(dir.path(), "", &env);
    server.left_out(&[
        ("transcoding.max.height", split),
        ("transcoding.no_such_key", unknown),
    ]);
    let (status, view) = server.request("GET", "/settings", None);
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["values"]["transcoding"]["max_height"], 720);
    assert_eq!(
        view["envOverrides"],
        json!([
            "transcoding.hardware_acceleration",
            "transcoding.max_height"
        ])
    );

    // The section can still be saved. A key a request brings is refused as ever, also when
    // the environment has the same one.
    let change = json!({"software_preset": "fast"});
    let (status, view) = server.request("PUT", "/settings/transcoding", Some(change));
    assert_eq!(status, 200, "{view}");
    unknown_keys_are_refused(&server, dir.path());
}

/// Settings that earlier versions had, as `section.key` with a value they took, sorted.
const REMOVED: [(&str, &str); 6] = [
    ("metrics.sample_seconds", "30"),
    ("transcoding.hardware_encode_off", "[\"h264\"]"),
    ("transcoding.idle_timeout_seconds", "60"),
    ("transcoding.max_transcodes", "2"),
    ("transcoding.segment_seconds", "4"),
    ("transcoding.throttle_seconds", "120"),
];

/// A server whose file, or environment, still sets removed settings starts without them.
#[test]
fn removed_settings_are_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("truckbed.toml");
    let lines: String = REMOVED
        .iter()
        .map(|(key, value)| format!("{key} = {value}\n"))
        .collect();
    let server = Running::start(dir.path(), &lines, &[]);
    server.left_out(&REMOVED.map(|(key, _)| (key, file.to_str().unwrap())));
    drop(server);

    let variables =
        REMOVED.map(|(key, _)| format!("TRUCKBED__{}", key.to_uppercase().replace('.', "__")));
    let env: Vec<(&str, &str)> = variables
        .iter()
        .zip(REMOVED)
        .map(|(variable, (_, value))| (variable.as_str(), value))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let server = Running::start(dir.path(), "", &env);
    let left_out: Vec<(&str, &str)> = REMOVED
        .iter()
        .zip(&variables)
        .map(|((key, _), variable)| (*key, variable.as_str()))
        .collect();
    server.left_out(&left_out);
}

/// Checks that a save and an import that bring a key no setting has are refused, name it, and
/// leave the config file as it was.
#[track_caller]
fn unknown_keys_are_refused(server: &Running, dir: &Path) {
    let file = dir.join("truckbed.toml");
    let before = std::fs::read_to_string(&file).unwrap();
    for (method, path, body) in [
        (
            "PUT",
            "/settings/transcoding",
            json!({"software_preset": "slow", "no_such_key": 5}),
        ),
        (
            "POST",
            "/settings/import",
            json!({"toml": "[transcoding]\nsoftware_preset = \"slow\"\nno_such_key = 5\n"}),
        ),
    ] {
        let (status, error) = server.request(method, path, Some(body));
        assert_eq!(status, 400, "{path}: {error}");
        assert_eq!(error["code"], "invalid_settings");
        let message = error["message"].as_str().unwrap();
        let (start, end) = (
            "invalid settings: unknown field: found `no_such_key`, expected `one of `ffmpeg_path`, ",
            " for key \"default.transcoding.no_such_key\" in TOML source string",
        );
        assert!(
            message.starts_with(start) && message.ends_with(end),
            "{message}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before, "{path}");
    }
}

#[test]
fn a_request_with_a_key_that_names_no_setting_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let server = Running::start(dir.path(), "[transcoding]\nmax_height = 720\n", &[]);
    unknown_keys_are_refused(&server, dir.path());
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
