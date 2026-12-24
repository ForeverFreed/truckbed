//! The notifier end to end: bus events in, requests out, against local fake services
//! (wiremock) and the in-memory mailer. Nothing here reaches the internet.

use std::time::Duration;

use serde_json::json;
use truckbed_auth::mail::{Mailer, SmtpConfig, SmtpSecurity};
use truckbed_core::model::{DestinationKind, LibraryKind, NotificationEvent as N};
use truckbed_db::notifications::DestinationFields;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::*;

fn fields(name: &str, kind: DestinationKind, events: &[N]) -> DestinationFields {
    DestinationFields {
        name: name.into(),
        kind,
        enabled: true,
        events: events.to_vec(),
        server_url: None,
        topic: None,
        chat_id: None,
        email: None,
        secret: None,
    }
}

fn smtp() -> SmtpConfig {
    SmtpConfig {
        host: "mail.example.com".into(),
        port: 587,
        security: SmtpSecurity::StartTls,
        username: None,
        password: None,
        from: "TruckBed <tb@example.com>".into(),
    }
}

/// Waits until `server` got `n` requests, then returns them.
async fn requests(server: &MockServer, n: usize) -> Vec<Request> {
    for _ in 0..400 {
        let got = server.received_requests().await.unwrap_or_default();
        if got.len() >= n {
            return got;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the fake service didn't get {n} requests");
}

struct Setup {
    db: Db,
    bus: EventBus,
    notifier: Notifier,
    outbox: std::sync::Arc<std::sync::Mutex<Vec<truckbed_auth::mail::OutgoingEmail>>>,
}

async fn setup(telegram: &str) -> Setup {
    let db = Db::in_memory().await.unwrap();
    let bus = EventBus::default();
    let (mailer, outbox) = Mailer::memory();
    let notifier = Notifier::new(
        db.clone(),
        Arc::new(HttpTransport::new(mailer)),
        Options {
            endpoints: Endpoints {
                telegram: telegram.into(),
            },
            server_name: "Home".into(),
            backoff: vec![Duration::from_millis(1)],
            ..Options::default()
        },
    );
    notifier.start(&bus, Arc::new(|| Some(smtp())));
    Setup {
        db,
        bus,
        notifier,
        outbox,
    }
}

#[tokio::test]
async fn every_kind_gets_its_request_from_a_bus_event() {
    let service = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&service)
        .await;
    let s = setup(&format!("{}/telegram", service.uri())).await;
    let lockout = [N::SignInLockout];
    let mut discord = fields("Discord", DestinationKind::Discord, &lockout);
    discord.secret = Some(format!("{}/api/webhooks/1/discord-token", service.uri()));
    let mut ntfy = fields("ntfy", DestinationKind::Ntfy, &lockout);
    ntfy.server_url = Some(format!("{}/ntfy", service.uri()));
    ntfy.topic = Some("alerts".into());
    ntfy.secret = Some("tk_ntfy".into());
    let mut telegram = fields("Telegram", DestinationKind::Telegram, &lockout);
    telegram.secret = Some("42:bot-token".into());
    telegram.chat_id = Some("1001".into());
    let mut webhook = fields("Webhook", DestinationKind::Webhook, &lockout);
    webhook.secret = Some(format!("{}/hook", service.uri()));
    let mut email = fields("Email", DestinationKind::Email, &lockout);
    email.email = Some("owner@example.com".into());
    // Not this event, or turned off: nothing.
    let mut other = fields("Other", DestinationKind::Webhook, &[N::SignUp]);
    other.secret = Some(format!("{}/other", service.uri()));
    let mut off = fields("Off", DestinationKind::Webhook, &lockout);
    off.secret = Some(format!("{}/off", service.uri()));
    off.enabled = false;
    for d in [discord, ntfy, telegram, webhook, email, other, off] {
        db::create(&s.db, &d).await.unwrap();
    }

    s.bus.publish(Event::SignInLockedOut {
        name: "bob".into(),
        address: Some("10.0.0.9".into()),
        user_id: None,
    });
    let got = requests(&service, 4).await;
    let by_path = |p: &str| {
        got.iter()
            .find(|r| r.url.path() == p)
            .unwrap_or_else(|| panic!("nothing posted to {p}"))
    };
    let text =
        "Too many failed sign-ins for “bob” from 10.0.0.9. Signing in is paused for a while.";
    let discord = by_path("/api/webhooks/1/discord-token");
    assert_eq!(
        discord.body_json::<serde_json::Value>().unwrap(),
        json!({ "content": format!("**Sign-in locked**\n{text}"), "allowed_mentions": { "parse": [] } })
    );
    assert!(
        discord.headers["user-agent"]
            .to_str()
            .unwrap()
            .starts_with("TruckBed/")
    );
    let ntfy = by_path("/ntfy");
    assert_eq!(ntfy.headers["authorization"], "Bearer tk_ntfy");
    assert_eq!(
        ntfy.body_json::<serde_json::Value>().unwrap(),
        json!({ "topic": "alerts", "title": "Sign-in locked", "message": text })
    );
    assert_eq!(
        by_path("/telegram/bot42:bot-token/sendMessage")
            .body_json::<serde_json::Value>()
            .unwrap(),
        json!({ "chat_id": "1001", "text": format!("Sign-in locked\n{text}"), "disable_web_page_preview": true })
    );
    let hook: serde_json::Value = by_path("/hook").body_json().unwrap();
    assert_eq!(hook["type"], "sign_in_lockout");
    assert_eq!(hook["title"], "Sign-in locked");
    assert_eq!(hook["text"], text);
    assert_eq!(
        hook["fields"],
        json!({ "name": "bob", "address": "10.0.0.9", "userId": null })
    );
    assert!(hook["time"].as_i64().unwrap() > 0);

    // The email went out too; the turned-off and unsubscribed ones never do.
    for _ in 0..400 {
        if !s.outbox.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let sent = s.outbox.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, "owner@example.com");
    assert_eq!(sent[0].subject, "Sign-in locked");
    // A later event: only what wanted it, so the ones above stay at one request each.
    s.bus.publish(Event::UserSignedUp {
        user_id: 1,
        invite_id: None,
    });
    let got = requests(&service, 5).await;
    assert_eq!(got.len(), 5);
    assert_eq!(got[4].url.path(), "/other");
    assert!(!got.iter().any(|r| r.url.path() == "/off"));
    s.notifier.stop().await;
}

#[tokio::test]
async fn a_failing_destination_is_reported_without_its_secret_until_it_works() {
    let service = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/webhooks/1/very-secret-token"))
        .respond_with(
            ResponseTemplate::new(404).set_body_json(json!({ "message": "Unknown Webhook" })),
        )
        .up_to_n_times(1)
        .mount(&service)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&service)
        .await;
    let s = setup("http://127.0.0.1:9").await;
    let mut d = fields("Den", DestinationKind::Discord, &[N::PluginStopped]);
    d.secret = Some(format!(
        "{}/api/webhooks/1/very-secret-token",
        service.uri()
    ));
    let id = db::create(&s.db, &d).await.unwrap();
    let stopped = |n: &str| Event::PluginStopped {
        plugin_id: n.into(),
        error: "trap".into(),
    };
    s.bus.publish(stopped("first"));
    for _ in 0..400 {
        if s.notifier.failure(id).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let failing = s.notifier.failure(id).expect("the destination is failing");
    assert_eq!(failing.error, "HTTP 404: Unknown Webhook");
    assert_eq!(failing.name, "Den");

    s.bus.publish(stopped("second"));
    for _ in 0..400 {
        if s.notifier.failure(id).is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(s.notifier.failing().is_empty(), "a delivery cleared it");
    s.notifier.stop().await;
}

#[tokio::test]
async fn send_test_reports_the_services_error_without_the_token() {
    let service = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot42:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw/sendMessage"))
        .and(body_json(json!({
            "chat_id": "nope",
            "text": "Test notification\nHome can send notifications to “Chat”.",
            "disable_web_page_preview": true,
        })))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "ok": false,
            "error_code": 400,
            "description": "Bad Request: chat not found for bot42:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw"
        })))
        .mount(&service)
        .await;
    let s = setup(&service.uri()).await;
    let mut d = fields("Chat", DestinationKind::Telegram, &[]);
    d.secret = Some("42:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw".into());
    d.chat_id = Some("nope".into());
    let id = db::create(&s.db, &d).await.unwrap();
    let stored = db::get(&s.db, id).await.unwrap().unwrap();
    assert_eq!(
        s.notifier.test(&stored).await,
        Err("HTTP 400: Bad Request: chat not found for bot[redacted]".into())
    );
    s.notifier.stop().await;
}

#[tokio::test]
async fn no_answer_is_said_in_words_without_the_url() {
    // A port nothing listens on.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let s = setup("http://127.0.0.1:9").await;
    let mut d = fields("Gone", DestinationKind::Webhook, &[]);
    d.secret = Some(format!("http://127.0.0.1:{port}/hook/secret-path-123"));
    let id = db::create(&s.db, &d).await.unwrap();
    let stored = db::get(&s.db, id).await.unwrap().unwrap();
    let err = s.notifier.test(&stored).await.unwrap_err();
    assert!(!err.contains("secret-path-123"), "{err}");
    assert!(!err.is_empty());
    s.notifier.stop().await;
}

#[tokio::test]
async fn redirects_only_go_to_http() {
    let service = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/to-file"))
        .respond_with(ResponseTemplate::new(307).insert_header("location", "file:///etc/passwd"))
        .mount(&service)
        .await;
    Mock::given(method("POST"))
        .and(path("/moved"))
        .respond_with(
            ResponseTemplate::new(307).insert_header("location", format!("{}/here", service.uri())),
        )
        .mount(&service)
        .await;
    Mock::given(method("POST"))
        .and(path("/here"))
        .and(header("content-type", "application/json"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&service)
        .await;
    let s = setup("http://127.0.0.1:9").await;
    let mut d = fields("Moved", DestinationKind::Webhook, &[]);
    d.secret = Some(format!("{}/moved", service.uri()));
    let id = db::create(&s.db, &d).await.unwrap();
    let moved = db::get(&s.db, id).await.unwrap().unwrap();
    assert_eq!(s.notifier.test(&moved).await, Ok(()));
    let mut d = fields("To a file", DestinationKind::Webhook, &[]);
    d.secret = Some(format!("{}/to-file", service.uri()));
    let id = db::create(&s.db, &d).await.unwrap();
    let to_file = db::get(&s.db, id).await.unwrap().unwrap();
    assert_eq!(
        s.notifier.test(&to_file).await,
        Err("HTTP 307".into()),
        "the redirect isn't followed"
    );
    s.notifier.stop().await;
}

#[tokio::test]
async fn titles_added_by_a_scan_make_one_notification() {
    let service = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&service)
        .await;
    let s = setup("http://127.0.0.1:9").await;
    let library = truckbed_db::libraries::create(&s.db, "Films", LibraryKind::Movies, &[])
        .await
        .unwrap();
    let mut d = fields("Hook", DestinationKind::Webhook, &[N::TitlesAdded]);
    d.secret = Some(format!("{}/hook", service.uri()));
    db::create(&s.db, &d).await.unwrap();
    let mut ids = Vec::new();
    for title in ["Alien", "Heat"] {
        let (id, _) = truckbed_db::items::upsert_scanned(
            &s.db,
            &truckbed_db::items::ScannedItem {
                library_id: library,
                parent_id: None,
                kind: truckbed_core::model::ItemKind::Movie,
                identity: title,
                title,
                year: None,
                index_number: None,
                index_number_end: None,
                path: None,
            },
        )
        .await
        .unwrap();
        ids.push(id);
    }
    s.bus.publish(Event::LibraryScanStarted {
        library_id: library,
    });
    for id in &ids {
        s.bus.publish(Event::ItemAdded {
            item_id: *id,
            library_id: library,
            kind: truckbed_core::model::ItemKind::Movie,
        });
    }
    s.bus.publish(Event::LibraryScanFinished {
        library_id: library,
        added: 2,
        updated: 0,
        removed: 0,
        failed: 0,
    });
    // A scan that adds nothing: no notification, which the next one shows by being second.
    s.bus.publish(Event::LibraryScanFinished {
        library_id: library,
        added: 0,
        updated: 3,
        removed: 0,
        failed: 0,
    });
    s.bus.publish(Event::LibraryScanFinished {
        library_id: library,
        added: 1,
        updated: 0,
        removed: 0,
        failed: 0,
    });
    let got = requests(&service, 2).await;
    assert_eq!(got.len(), 2);
    let first: serde_json::Value = got[0].body_json().unwrap();
    assert_eq!(first["type"], "titles_added");
    assert_eq!(first["title"], "New in Films");
    assert_eq!(first["text"], "Added: Alien and Heat.");
    assert_eq!(first["fields"]["itemIds"], json!(ids));
    let second: serde_json::Value = got[1].body_json().unwrap();
    assert_eq!(second["text"], "1 new item.");
    s.notifier.stop().await;
}

#[tokio::test]
async fn stop_ends_both_tasks() {
    let s = setup("http://127.0.0.1:9").await;
    tokio::time::timeout(Duration::from_secs(10), s.notifier.stop())
        .await
        .expect("stopping is bounded");
    assert!(s.notifier.tasks().is_empty());
}

/// A 301, 302 or 303 turns the `POST` into a `GET` without the notification: it isn't
/// followed, and the answer says where the service went.
#[tokio::test]
async fn a_redirect_that_drops_the_notification_is_a_failure() {
    let service = MockServer::start().await;
    Mock::given(path("/here"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&service)
        .await;
    for status in [301, 302, 303] {
        for (from, to) in [
            ("away", "https://hooks.example.com/hook/new-secret-token"),
            ("here", "/here"),
        ] {
            Mock::given(method("POST"))
                .and(path(format!("/{from}-{status}")))
                .respond_with(ResponseTemplate::new(status).insert_header("location", to))
                .mount(&service)
                .await;
        }
    }
    let s = setup("http://127.0.0.1:9").await;
    let test = async |path: String| {
        let mut d = fields(&path, DestinationKind::Webhook, &[]);
        d.secret = Some(format!("{}/{path}", service.uri()));
        let id = db::create(&s.db, &d).await.unwrap();
        let stored = db::get(&s.db, id).await.unwrap().unwrap();
        s.notifier.test(&stored).await
    };
    for status in [301, 302, 303] {
        assert_eq!(
            test(format!("here-{status}")).await,
            Err(format!(
                "HTTP {status}: the service moved to another address on {}: use that one",
                service.uri()
            ))
        );
        assert_eq!(
            test(format!("away-{status}")).await,
            Err(format!(
                "HTTP {status}: the service moved to https://hooks.example.com: use the address there"
            ))
        );
    }
    let got = service.received_requests().await.unwrap();
    assert!(
        got.iter().all(|r| r.url.path() != "/here"),
        "nothing was followed"
    );
    s.notifier.stop().await;
}

/// A mail server that answers every sign-in with `answer`, and how often one was tried.
async fn smtp_that_refuses(
    answer: &'static str,
) -> (u16, Arc<std::sync::atomic::AtomicUsize>, JoinHandle<()>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let tried = Arc::new(AtomicUsize::new(0));
    let count = tried.clone();
    let task = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let (read, mut write) = socket.into_split();
            let mut lines = BufReader::new(read).lines();
            write.write_all(b"220 fake ESMTP\r\n").await.unwrap();
            while let Ok(Some(line)) = lines.next_line().await {
                let reply = match line.split(' ').next().unwrap_or("") {
                    "EHLO" => "250-fake\r\n250 AUTH PLAIN",
                    "AUTH" => {
                        count.fetch_add(1, Ordering::SeqCst);
                        answer
                    }
                    "QUIT" => "221 bye",
                    _ => "250 ok",
                };
                // The client may hang up first.
                if write
                    .write_all(format!("{reply}\r\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    });
    (port, tried, task)
}

/// A mail server that refuses for good (a wrong password) is tried once; one that refuses
/// for now is tried again.
#[tokio::test]
async fn a_permanent_email_refusal_isnt_retried() {
    for (answer, tries) in [
        ("535 5.7.8 wrong password", 1),
        ("454 4.7.0 try again later", 4),
    ] {
        let (port, tried, server) = smtp_that_refuses(answer).await;
        let engine = Engine::new(
            Arc::new(HttpTransport::new(Mailer::Smtp)),
            Arc::new(SystemClock::default()),
            Options {
                backoff: vec![Duration::from_millis(1); 3],
                ..Options::default()
            },
        );
        let engine = Arc::new(engine);
        engine.set_smtp(Arc::new(move || {
            Some(SmtpConfig {
                host: "127.0.0.1".into(),
                port,
                security: SmtpSecurity::None,
                username: Some("truckbed".into()),
                password: Some("wrong".into()),
                ..smtp()
            })
        }));
        let stop = watch::channel(false).0;
        let worker = tokio::spawn(engine.clone().run(stop.subscribe()));
        let db = Db::in_memory().await.unwrap();
        let mut d = fields("Owner", DestinationKind::Email, &[]);
        d.email = Some("owner@example.com".into());
        let id = db::create(&db, &d).await.unwrap();
        let stored = db::get(&db, id).await.unwrap().unwrap();
        engine.enqueue(stored, Message::test("Home", "Owner", 0));
        for _ in 0..400 {
            if engine.failure(id).is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let failure = engine.failure(id).expect("the destination is failing");
        assert!(
            failure.error.contains(&answer[..3]),
            "the server's words: {}",
            failure.error
        );
        assert_eq!(
            tried.load(std::sync::atomic::Ordering::SeqCst),
            tries,
            "{answer}"
        );
        stop.send_replace(true);
        worker.await.unwrap();
        server.abort();
    }
}
