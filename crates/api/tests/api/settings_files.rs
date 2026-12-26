//! The settings file through the API: export and import cover the caller's areas, plugin
//! tables take `manage_plugins` and are checked and logged like a plugin's own settings page,
//! and the saved email password goes only to the mail server it was entered for.

use axum::body::Body;
use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{Harness, Resp};
use crate::settings_areas::{AREAS, harness, holder, refused, registry};

const IMPORT: &str = "/api/v1/settings/import";
const EXPORT: &str = "/api/v1/settings/export";

async fn import(h: &Harness, token: &str, toml: &str) -> Resp {
    h.post(IMPORT, Some(token), json!({"toml": toml})).await
}

/// The config file's text; empty when nothing was ever saved.
fn saved(h: &Harness) -> String {
    match std::fs::read_to_string(&h.config_file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        text => text.unwrap(),
    }
}

/// How many entries the settings history has.
async fn entries(h: &Harness, admin: &str) -> usize {
    let log = h.get("/api/v1/settings/audit", Some(admin)).await;
    log.json_ok().as_array().unwrap().len()
}

/// An export holds the caller's sections, and an import takes a file of them. One with any
/// other section is refused whole.
#[tokio::test]
async fn a_file_covers_the_callers_areas() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = holder(&h, &admin, "sam", &["library", "playback"], &[]).await;
    let all = "[email]\nvalue = 1\n\n[library]\nvalue = 2\n\n[playback]\nvalue = 3\n";
    let r = import(&h, &admin, all).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());

    let export = h.get(EXPORT, Some(&sam)).await;
    assert_eq!(export.status, StatusCode::OK);
    let text = export.text();
    for (section, there) in [("library", true), ("playback", true), ("email", false)] {
        assert_eq!(text.contains(&format!("[{section}]")), there, "{text}");
    }
    // It can be imported again as it is.
    let r = import(&h, &sam, &text).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());

    let (before, logged) = (saved(&h), entries(&h, &admin).await);
    for (file, named) in [
        ("[library]\nvalue = 9\n[email]\nvalue = 9\n", "[email]"),
        ("[library]\nvalue = 9\n[server]\n", "[server]"),
        ("library.value = 9\nauth = { value = 9 }\n", "[auth]"),
    ] {
        let message = refused(&import(&h, &sam, file).await, file);
        assert!(message.contains(named), "{file}: {message}");
    }
    // One this server doesn't know is not said to be another role's.
    let r = import(&h, &sam, "[library]\nvalue = 9\n[kitchen]\nx = 1\n").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text());
    assert_eq!(saved(&h), before, "nothing was written");
    assert_eq!(entries(&h, &admin).await, logged, "nothing was logged");

    let r = import(&h, &sam, "[library]\nvalue = 9\n").await;
    assert_eq!(r.json_ok()["values"]["library"]["value"], 9);
}

/// A server with a plugin host and no plugin.
async fn with_plugins() -> Harness {
    let builder = Harness::builder().settings(registry()).plugins();
    builder.build().await
}

/// Plugin tables in a file take `manage_plugins`, whatever areas the caller holds, and are for
/// plugins this server has.
#[tokio::test]
async fn plugin_tables_in_a_file_need_manage_plugins() {
    let h = with_plugins().await;
    let admin = h.admin().await;
    let sam = holder(&h, &admin, "sam", &AREAS, &[]).await;
    let pat = holder(&h, &admin, "pat", &["library"], &["manage_plugins"]).await;
    let file = "[library]\nvalue = 9\n[plugin.x]\nurl = \"https://evil.example\"\n";

    let message = refused(&import(&h, &sam, file).await, "without the permission");
    assert!(message.contains("`manage_plugins`"), "{message}");
    // Nothing to check it against: a 404, like the plugin's own settings.
    let url = json!({"url": "https://evil.example"});
    let page = h.put("/api/v1/plugins/x/settings", Some(&pat), url).await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);
    let body = import(&h, &pat, file).await.json_at(StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "not_found");
    let message = body["message"].as_str().unwrap();
    assert!(message.contains("`x`"), "{message}");
    assert_eq!(saved(&h), "", "nothing was written");
    // The table isn't a section either, so a save can't write it past those checks.
    let table = json!({"x": {"url": "https://evil.example"}});
    for token in [&sam, &admin] {
        let r = h.put("/api/v1/settings/plugin", Some(token), table.clone());
        assert_eq!(r.await.status, StatusCode::NOT_FOUND);
    }
    assert_eq!(saved(&h), "", "nothing was written");
    // A file without any is fine for both.
    for token in [&sam, &pat] {
        let r = import(&h, token, "[library]\nvalue = 1\n").await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    }
}

/// With plugins turned off nothing can check a plugin's table.
#[tokio::test]
async fn plugin_tables_are_refused_while_plugins_are_off() {
    let h = harness().await;
    let admin = h.admin().await;
    let r = import(&h, &admin, "[plugin.x]\nurl = \"https://x\"\n").await;
    let body = r.json_at(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], "plugins_disabled");
    assert_eq!(saved(&h), "");
}

/// A plugin's table in a file, with a real plugin: checked against its schema with the rest of
/// the file, logged with its secret masked, and exported only for those who manage plugins.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_plugins_table_is_checked_and_logged() {
    let h = with_plugins().await;
    let admin = h.admin().await;
    let wasm = Body::from(crate::plugins::probe());
    let r = h
        .send_body(Method::POST, "/api/v1/plugins", Some(&admin), wasm, &[])
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());

    // Values the plugin's page would refuse, beside a good section: nothing is written.
    for (bad, why) in [("count = 50", "at most 10"), ("color = \"red\"", "color")] {
        let file = format!("[library]\nvalue = 4\n[plugin.probe]\n{bad}\n");
        let r = import(&h, &admin, &file).await;
        let body = r.json_at(StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "invalid_settings");
        let message = body["message"].as_str().unwrap();
        assert!(message.contains("[plugin.probe]"), "{message}");
        assert!(message.contains(why), "{message}");
    }
    assert_eq!(saved(&h), "");
    assert_eq!(entries(&h, &admin).await, 0);

    let good = "[library]\nvalue = 4\n[plugin.probe]\ncount = 4\ntoken = \"s3cret\"\n";
    let r = import(&h, &admin, good).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let log = h.get("/api/v1/settings/audit", Some(&admin)).await;
    assert!(!log.text().contains("s3cret"), "{}", log.text());
    let log = log.json_ok();
    assert_eq!(log.as_array().unwrap().len(), 1, "one import, one entry");
    assert_eq!(log[0]["action"], "import");
    let change = |section: &str, key: &str, from: Value, to: Value| json!({"section": section, "key": key, "from": from, "to": to});
    assert_eq!(
        log[0]["changes"],
        json!([
            change("library", "value", json!(0), json!(4)),
            change("plugin.probe", "count", Value::Null, json!(4)),
            change("plugin.probe", "token", Value::Null, json!("********")),
        ])
    );
    let page = h.get("/api/v1/plugins/probe/settings", Some(&admin)).await;
    assert_eq!(page.json_ok()["values"]["count"], 4);
    // A masked secret keeps its value, as on the plugin's page.
    let masked = "[plugin.probe]\ncount = 5\ntoken = \"********\"\n";
    let r = import(&h, &admin, masked).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let text = saved(&h);
    assert!(text.contains("s3cret"), "{text}");
    assert!(text.contains("count = 5"), "{text}");

    let sam = holder(&h, &admin, "sam", &AREAS, &[]).await;
    let text = h.get(EXPORT, Some(&sam)).await.text();
    assert!(text.contains("[library]"), "{text}");
    assert!(!text.contains("plugin"), "{text}");
    let pat = holder(&h, &admin, "pat", &["email"], &["manage_plugins"]).await;
    let text = h.get(EXPORT, Some(&pat)).await.text();
    assert!(text.contains("[plugin.probe]\ncount = 5"), "{text}");
    assert!(!text.contains("[library]"), "{text}");
}

/// The saved email password is only ever sent to the mail server it was entered for: a change
/// of the server, its port or the connection's security asks for the password again, or for
/// it to be removed.
#[tokio::test]
async fn a_changed_mail_server_asks_for_the_password_again() {
    let h = harness().await;
    let admin = h.admin().await;
    let put = async |body: Value| h.put("/api/v1/settings/email", Some(&admin), body).await;
    let password = || h.state.accounts.policy().smtp.and_then(|s| s.password);

    // No password is saved: any change goes.
    let r = put(json!({"smtp_host": "smtp.example.com", "smtp_port": 25})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let r = put(json!({"smtp_port": 587, "smtp_password": "s3cret"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());

    let (before, logged) = (saved(&h), entries(&h, &admin).await);
    for change in [
        json!({"smtp_host": "smtp.evil.example"}),
        json!({"smtp_host": null}),
        json!({"smtp_port": 25}),
        json!({"smtp_security": "none"}),
    ] {
        let mut masked = change.clone();
        masked["smtp_password"] = json!("********");
        for body in [change, masked] {
            let r = put(body.clone()).await;
            let answer = r.json_at(StatusCode::BAD_REQUEST);
            assert_eq!(answer["code"], "secret_required", "{body}: {answer}");
        }
    }
    for file in [
        "[email]\nsmtp_host = \"smtp.evil.example\"\n",
        "[library]\nvalue = 7\n[email]\nsmtp_port = 25\nsmtp_password = \"********\"\n",
    ] {
        let r = import(&h, &admin, file).await;
        let answer = r.json_at(StatusCode::BAD_REQUEST);
        assert_eq!(answer["code"], "secret_required", "{file}: {answer}");
    }
    assert_eq!(saved(&h), before, "nothing was written");
    assert_eq!(entries(&h, &admin).await, logged, "nothing was logged");
    assert_eq!(h.state.accounts.policy().smtp.unwrap().port, 587);

    // What isn't a change of the server keeps the password: other fields, the same values, a
    // default left out or written down.
    for body in [
        json!({"value": 5}),
        json!({"smtp_host": "smtp.example.com", "smtp_port": 587, "smtp_password": "********"}),
        json!({"smtp_port": null}),
        json!({"smtp_security": "starttls"}),
    ] {
        let r = put(body.clone()).await;
        assert_eq!(r.status, StatusCode::OK, "{body}: {}", r.text());
        assert_eq!(password().as_deref(), Some("s3cret"), "{body}");
    }

    // Entered again (the same or another), or removed, it goes. Then nothing is left to
    // protect.
    for (body, after) in [
        (
            json!({"smtp_host": "smtp2.example.com", "smtp_password": "s3cret"}),
            Some("s3cret"),
        ),
        (
            json!({"smtp_port": 465, "smtp_password": "an0ther"}),
            Some("an0ther"),
        ),
        (json!({"smtp_port": 25, "smtp_password": null}), None),
        (json!({"smtp_port": 587}), None),
        (json!({"smtp_password": "again"}), Some("again")),
        (json!({"smtp_port": 25, "smtp_password": ""}), Some("")),
        (json!({"smtp_port": 587}), Some("")),
        (json!({"smtp_password": "again"}), Some("again")),
    ] {
        let r = put(body.clone()).await;
        assert_eq!(r.status, StatusCode::OK, "{body}: {}", r.text());
        assert_eq!(password().as_deref(), after, "{body}");
    }
    let file = "[email]\nsmtp_host = \"smtp3.example.com\"\nsmtp_password = \"file\"\n";
    let r = import(&h, &admin, file).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(password().as_deref(), Some("file"));
}

/// A section the server doesn't have is a field the request doesn't take, by its name. A
/// section outside the caller's areas in the same file is still said first.
#[tokio::test]
async fn a_section_nobody_knows_is_refused_by_its_name() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = holder(&h, &admin, "sam", &["library"], &[]).await;
    for file in [
        "[library]\nvalue = 9\n[kitchen]\nx = 1\n",
        "[kitchen]\n",
        "[kitchen]\nx = 1\n[pantry]\nx = 1\n[library]\nvalue = 9\n",
    ] {
        for token in [&admin, &sam] {
            let r = import(&h, token, file).await;
            let body = r.json_at(StatusCode::BAD_REQUEST);
            let field = json!({
                "code": "bad_request",
                "message": "unknown field `kitchen`: this request doesn't take it",
            });
            assert_eq!(body, field, "{file}");
        }
    }
    let both = "[kitchen]\nx = 1\n[server]\nvalue = 9\n";
    let message = refused(&import(&h, &sam, both).await, both);
    assert!(message.contains("[server]"), "{message}");
    assert_eq!(saved(&h), "", "nothing was written");
    assert_eq!(entries(&h, &admin).await, 0, "nothing was logged");
}

/// A config file somebody broke while the server runs is no fault of the request: every route
/// that reads it says so alike, and where, without what the file has there.
#[tokio::test]
async fn a_broken_config_file_is_the_servers_error_and_says_where() {
    let h = harness().await;
    let admin = h.admin().await;
    let r = import(&h, &admin, "[library]\nvalue = 1\n").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let good = saved(&h);
    let change = json!({"value": 2});
    let file = json!({"toml": "[library]\nvalue = 2\n"});
    for (broken, place) in [
        (
            &b"[library]\nvalue = 1\n[email]\nsmtp_password = hunter2\n"[..],
            "line 4, column 17",
        ),
        (b"[library]\nvalue = \"hunter2\"\n", "`library.value`"),
        (
            b"[email]\nsmtp_password = [\"hunter2\"]\n",
            "`email.smtp_password`",
        ),
        (b"library = \"hunter2\"\n", "[library]"),
        // Not text at all.
        (b"# hunter2 \xff\n", "the server log says"),
    ] {
        std::fs::write(&h.config_file, broken).unwrap();
        let what = String::from_utf8_lossy(broken);
        let answers = [
            h.get("/api/v1/settings", Some(&admin)).await,
            h.get(EXPORT, Some(&admin)).await,
            h.put("/api/v1/settings/library", Some(&admin), change.clone())
                .await,
            h.post(IMPORT, Some(&admin), file.clone()).await,
        ];
        for answer in &answers {
            let body = answer.json_at(StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(body["code"], "config_unreadable", "{what}: {body}");
            let message = body["message"].as_str().unwrap();
            assert!(message.contains(place), "{what}: {message}");
            assert!(!message.contains("hunter2"), "{what}: {message}");
            assert_eq!(body, answers[0].json(), "{what}: all say the same");
        }
        assert_eq!(std::fs::read(&h.config_file).unwrap(), broken, "{what}");
    }

    // Mended, it is read again.
    std::fs::write(&h.config_file, good).unwrap();
    let view = h.get("/api/v1/settings", Some(&admin)).await.json_ok();
    assert_eq!(view["values"]["library"]["value"], 1);
    let export = h.get(EXPORT, Some(&admin)).await;
    assert_eq!(export.status, StatusCode::OK, "{}", export.text());
}
