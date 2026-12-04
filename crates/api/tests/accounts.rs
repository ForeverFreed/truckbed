//! Phase 4 account flows end to end: invites and sign-up, email confirmation, password
//! reset, two-step sign-in (authenticator codes, recovery codes, enforcement), quick
//! connect, passkeys (with a software authenticator), and the test email.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use truckbed_api::accounts::{AccountPolicy, Accounts, MfaRequirement};
use truckbed_api::{AppState, AppStateInner, AuthConfig};
use truckbed_auth::LoginLimiter;
use truckbed_auth::mail::{Mailer, OutgoingEmail, SmtpConfig, SmtpSecurity};
use truckbed_db::Db;
use truckbed_events::EventBus;
use truckbed_library::{LibraryManager, NoMetadata, ScanOptions};

const SETUP_TOKEN: &str = "test-setup-token";
const ORIGIN: &str = "https://media.example.com";
const HOST: &str = "media.example.com";

struct Harness {
    app: Router,
    state: AppState,
    outbox: Arc<Mutex<Vec<OutgoingEmail>>>,
    _cache: tempfile::TempDir,
}

struct Resp {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Value,
}

fn smtp() -> SmtpConfig {
    SmtpConfig {
        host: "smtp.example.com".into(),
        port: 587,
        security: SmtpSecurity::StartTls,
        username: None,
        password: None,
        from: "TruckBed <truckbed@example.com>".into(),
    }
}

/// Email works and the server knows its address; everything else is the default.
fn mail_policy() -> AccountPolicy {
    AccountPolicy {
        smtp: Some(smtp()),
        public_url: Some(ORIGIN.into()),
        ..AccountPolicy::default()
    }
}

async fn harness() -> Harness {
    let db = Db::in_memory().await.unwrap();
    let bus = EventBus::default();
    let manager = LibraryManager::start(
        db.clone(),
        bus.clone(),
        ScanOptions {
            ffprobe_path: "/nonexistent/ffprobe".into(),
            extract_keyframes: false,
            ..Default::default()
        },
        Arc::new(NoMetadata),
    );
    let cache = tempfile::tempdir().unwrap();
    let (mailer, outbox) = Mailer::memory();
    let state = AppState(Arc::new(AppStateInner {
        server_name: "Test".into(),
        db,
        bus,
        library: manager,
        watcher: None,
        auth: AuthConfig {
            session_ttl: Duration::from_secs(3600),
            secure_cookies: false,
        },
        limiter: LoginLimiter::new(20, Duration::from_secs(60)),
        setup_token: Mutex::new(Some(SETUP_TOKEN.into())),
        setup_token_file: None,
        image_cache: cache.path().to_path_buf(),
        subtitle_cache: cache.path().join("subtitles"),
        transcoder: truckbed_transcode::TranscodeManager::start(
            truckbed_transcode::TranscodeConfig {
                work_dir: cache.path().join("transcodes"),
                ..Default::default()
            },
            Arc::new(truckbed_transcode::Software {
                preset: "ultrafast".into(),
            }),
        )
        .unwrap(),
        max_transcode_height: None,
        hardware: Default::default(),
        settings: None,
        lifecycle: Default::default(),
        logs: Default::default(),
        startup_problems: vec![],
        accounts: Accounts::new(mail_policy(), mailer),
        plugins: None,
        stream_tokens: Default::default(),
    }));
    Harness {
        app: truckbed_api::router(state.clone()),
        state,
        outbox,
        _cache: cache,
    }
}

impl Harness {
    async fn send(
        &self,
        method: Method,
        uri: &str,
        auth: Option<&str>,
        body: Option<Value>,
        extra: &[(&str, &str)],
    ) -> Resp {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(token) = auth {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        for (k, v) in extra {
            req = req.header(*k, *v);
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string()))
                .unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        let response = self.app.clone().oneshot(req).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Resp {
            status,
            headers,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn get(&self, uri: &str, auth: Option<&str>) -> Resp {
        self.send(Method::GET, uri, auth, None, &[]).await
    }

    async fn post(&self, uri: &str, auth: Option<&str>, body: Value) -> Resp {
        self.send(Method::POST, uri, auth, Some(body), &[]).await
    }

    async fn admin(&self) -> String {
        let r = self
            .post(
                "/api/v1/setup",
                None,
                json!({"setupToken": SETUP_TOKEN, "username": "admin", "password": "admin-password"}),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
        r.body["token"].as_str().unwrap().to_owned()
    }

    async fn user(&self, admin: &str, name: &str, email: Option<&str>) -> i64 {
        let r = self
            .post(
                "/api/v1/users",
                Some(admin),
                json!({"username": name, "password": "user-password", "email": email}),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
        r.body["id"].as_i64().unwrap()
    }

    async fn login(&self, username: &str, password: &str) -> Resp {
        self.post(
            "/api/v1/auth/login",
            None,
            json!({"username": username, "password": password}),
        )
        .await
    }

    fn set_policy(&self, f: impl FnOnce(&mut AccountPolicy)) {
        let mut policy = self.state.accounts.policy();
        f(&mut policy);
        self.state.accounts.set_policy(policy);
    }

    fn take_mail(&self) -> Vec<OutgoingEmail> {
        std::mem::take(&mut *self.outbox.lock().unwrap())
    }
}

/// The query value (`?token=`, `?invite=`) of the first link in an email.
fn link_token(email: &OutgoingEmail) -> String {
    let query = email.body.find(&format!("{ORIGIN}/")).expect("a link");
    let start = query + email.body[query..].find('=').expect("a query") + 1;
    email.body[start..]
        .split(|c: char| c.is_whitespace())
        .next()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn invites_open_signup_and_email_confirmation() {
    let h = harness().await;
    let admin = h.admin().await;

    let options = h.get("/api/v1/auth/options", None).await;
    assert_eq!(options.status, StatusCode::OK);
    assert_eq!(options.body["openSignup"], false);
    assert_eq!(options.body["quickConnect"], true);
    assert_eq!(options.body["emailLinks"], true);

    let closed = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "sam", "password": "sam-password"}),
        )
        .await;
    assert_eq!(closed.status, StatusCode::FORBIDDEN);
    assert_eq!(closed.body["code"], "signup_closed");

    // An emailed invite: the link in the email carries the same token.
    let lib = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Movies", "kind": "movies", "paths": [h._cache.path()]}),
        )
        .await;
    let lib_id = lib.body["id"].as_i64().expect("library created");
    let created = h
        .post(
            "/api/v1/invites",
            Some(&admin),
            json!({"email": "sam@example.com", "note": "for Sam", "allLibraries": false, "libraryIds": [lib_id]}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    assert_eq!(created.body["emailed"], true);
    let token = created.body["token"].as_str().unwrap().to_owned();
    assert_eq!(
        created.body["link"],
        format!("{ORIGIN}/signup?invite={token}")
    );
    let mail = h.take_mail();
    assert_eq!(mail.len(), 1);
    assert_eq!(mail[0].to, "sam@example.com");
    assert!(mail[0].body.contains("for Sam"), "{}", mail[0].body);
    assert_eq!(link_token(&mail[0]), token);

    let info = h.get(&format!("/api/v1/auth/invites/{token}"), None).await;
    assert_eq!(info.status, StatusCode::OK);
    assert_eq!(info.body["email"], "sam@example.com");
    assert_eq!(
        h.get("/api/v1/auth/invites/bogus", None).await.body["code"],
        "invite_invalid"
    );

    let signup = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "sam", "password": "sam-password", "email": "Sam@Example.com",
                   "inviteToken": token, "displayName": "Sam"}),
        )
        .await;
    assert_eq!(signup.status, StatusCode::CREATED, "{:?}", signup.body);
    assert_eq!(
        signup.body["user"]["emailVerified"], true,
        "the invite proves it"
    );
    assert_eq!(signup.body["user"]["libraryIds"], json!([lib_id]));
    assert_eq!(signup.body["user"]["allLibraries"], false);
    assert!(signup.headers.get(header::SET_COOKIE).is_some());

    let again = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "sam2", "password": "sam-password", "inviteToken": token}),
        )
        .await;
    assert_eq!(again.body["code"], "invite_invalid", "used up");
    let invites = h.get("/api/v1/invites", Some(&admin)).await;
    assert_eq!(invites.body[0]["uses"], 1);
    assert_eq!(invites.body[0]["usable"], false);

    // Open sign-up with confirmation: no sign-in until the link is opened.
    h.set_policy(|p| {
        p.open_signup = true;
        p.verify_email = true;
    });
    let options = h.get("/api/v1/auth/options", None).await;
    assert_eq!(options.body["openSignup"], true);
    assert_eq!(options.body["verifyEmail"], true);
    let no_email = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "riley", "password": "riley-password"}),
        )
        .await;
    assert_eq!(no_email.status, StatusCode::BAD_REQUEST);
    let taken = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "riley", "password": "riley-password", "email": "sam@example.com"}),
        )
        .await;
    assert_eq!(taken.status, StatusCode::CONFLICT, "address in use");
    let pending = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "riley", "password": "riley-password", "email": "riley@example.com"}),
        )
        .await;
    assert_eq!(pending.status, StatusCode::ACCEPTED, "{:?}", pending.body);
    assert_eq!(pending.body["email"], "riley@example.com");
    let blocked = h.login("riley", "riley-password").await;
    assert_eq!(blocked.status, StatusCode::FORBIDDEN);
    assert_eq!(blocked.body["code"], "email_not_verified");
    let wrong = h.login("riley", "nope-nope-nope").await;
    assert_eq!(
        wrong.status,
        StatusCode::UNAUTHORIZED,
        "no hint without the password"
    );
    let mail = h.take_mail();
    assert_eq!(mail.len(), 1, "the re-send waits a few minutes");
    assert!(mail[0].subject.contains("Confirm"));
    let link = link_token(&mail[0]);
    let users = h.get("/api/v1/users", Some(&admin)).await;
    let riley = users
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "riley")
        .unwrap();
    assert_eq!(riley["awaitingEmail"], true);
    assert_eq!(
        riley["allLibraries"], false,
        "sign-ups see no library by default"
    );

    let verified = h
        .post("/api/v1/auth/verify-email", None, json!({"token": link}))
        .await;
    assert_eq!(verified.status, StatusCode::OK, "{:?}", verified.body);
    assert_eq!(verified.body["user"]["emailVerified"], true);
    assert_eq!(verified.body["user"]["awaitingEmail"], false);
    assert_eq!(
        h.login("riley", "riley-password").await.status,
        StatusCode::OK
    );
    assert_eq!(
        h.login("riley@example.com", "riley-password").await.status,
        StatusCode::OK,
        "a confirmed address works as the username"
    );
    let reused = h
        .post("/api/v1/auth/verify-email", None, json!({"token": link}))
        .await;
    assert_eq!(reused.body["code"], "link_invalid");

    // Changing your address sends a new link; the old confirmation doesn't carry over.
    let riley_token = h.login("riley", "riley-password").await.body["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let changed = h
        .send(
            Method::PATCH,
            "/api/v1/me",
            Some(&riley_token),
            Some(json!({"email": "riley@new.example.com"})),
            &[],
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{:?}", changed.body);
    assert_eq!(changed.body["emailVerified"], false);
    assert_eq!(h.take_mail()[0].to, "riley@new.example.com");

    // Revoking an invite kills its link.
    let second = h
        .post("/api/v1/invites", Some(&admin), json!({"maxUses": 5}))
        .await;
    assert_eq!(second.body["emailed"], false);
    let id = second.body["invite"]["id"].as_i64().unwrap();
    let gone = h
        .send(
            Method::DELETE,
            &format!("/api/v1/invites/{id}"),
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    let token = second.body["token"].as_str().unwrap();
    assert_eq!(
        h.get(&format!("/api/v1/auth/invites/{token}"), None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let bad = h
        .post("/api/v1/invites", Some(&admin), json!({"maxUses": 0}))
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let not_admin = h
        .post("/api/v1/invites", Some(&riley_token), json!({}))
        .await;
    assert_eq!(not_admin.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn password_reset_by_email() {
    let h = harness().await;
    let admin = h.admin().await;
    h.user(&admin, "sam", Some("sam@example.com")).await;
    h.user(&admin, "noemail", None).await;
    let old_session = h.login("sam", "user-password").await.body["token"]
        .as_str()
        .unwrap()
        .to_owned();

    let off = h
        .post("/api/v1/auth/password-reset", None, json!({"login": "sam"}))
        .await;
    assert_eq!(off.body["code"], "password_reset_unavailable");

    h.set_policy(|p| p.password_reset = true);
    for login in ["nobody", "noemail", "nobody@example.com"] {
        let r = h
            .post("/api/v1/auth/password-reset", None, json!({"login": login}))
            .await;
        assert_eq!(r.status, StatusCode::ACCEPTED, "same answer for {login}");
    }
    assert!(h.take_mail().is_empty());
    let r = h
        .post(
            "/api/v1/auth/password-reset",
            None,
            json!({"login": "SAM@example.com"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let mail = h.take_mail();
    assert_eq!(mail.len(), 1);
    assert_eq!(mail[0].to, "sam@example.com");
    assert!(
        mail[0]
            .body
            .contains(&format!("{ORIGIN}/reset-password?token="))
    );
    let token = link_token(&mail[0]);
    // Asking again right away doesn't send another (or spam the inbox).
    h.post("/api/v1/auth/password-reset", None, json!({"login": "sam"}))
        .await;
    assert!(h.take_mail().is_empty());

    let short = h
        .post(
            "/api/v1/auth/password-reset/confirm",
            None,
            json!({"token": token, "newPassword": "short"}),
        )
        .await;
    assert_eq!(short.status, StatusCode::BAD_REQUEST);
    let done = h
        .post(
            "/api/v1/auth/password-reset/confirm",
            None,
            json!({"token": token, "newPassword": "a-brand-new-password"}),
        )
        .await;
    assert_eq!(done.status, StatusCode::NO_CONTENT, "{:?}", done.body);
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&old_session)).await.status,
        StatusCode::UNAUTHORIZED,
        "signed out everywhere"
    );
    assert_eq!(
        h.login("sam", "user-password").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.login("sam", "a-brand-new-password").await.status,
        StatusCode::OK
    );
    let reused = h
        .post(
            "/api/v1/auth/password-reset/confirm",
            None,
            json!({"token": token, "newPassword": "another-password"}),
        )
        .await;
    assert_eq!(reused.body["code"], "link_invalid");

    // Without the server's public address, reset links can't be sent: the admin is told.
    h.set_policy(|p| p.public_url = None);
    assert_eq!(
        h.get("/api/v1/auth/options", None).await.body["passwordReset"],
        false
    );
    let problems = h.get("/api/v1/system/problems", Some(&admin)).await;
    let problem = problems
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "email_links_unavailable")
        .expect("problem reported");
    assert_eq!(problem["params"]["missing"], "publicUrl");
}

async fn secret_of(h: &Harness, user_id: i64) -> Vec<u8> {
    truckbed_db::accounts::totp(&h.state.db, user_id)
        .await
        .unwrap()
        .unwrap()
        .secret
}

#[tokio::test]
async fn authenticator_codes_recovery_codes_and_enforcement() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam_id = h.user(&admin, "sam", None).await;
    let sam = h.login("sam", "user-password").await.body["token"]
        .as_str()
        .unwrap()
        .to_owned();

    let wrong = h
        .post("/api/v1/me/totp", Some(&sam), json!({"password": "nope"}))
        .await;
    assert_eq!(wrong.body["code"], "wrong_password");
    let setup = h
        .post(
            "/api/v1/me/totp",
            Some(&sam),
            json!({"password": "user-password"}),
        )
        .await;
    assert_eq!(setup.status, StatusCode::OK, "{:?}", setup.body);
    assert!(
        setup.body["uri"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/Test:sam?")
    );
    assert!(setup.body["qrSvg"].as_str().unwrap().starts_with("<svg"));
    let secret = secret_of(&h, sam_id).await;
    assert_eq!(
        truckbed_auth::mfa::base32(&secret),
        setup.body["secret"].as_str().unwrap()
    );
    let now = truckbed_auth::mfa::unix_secs();
    let bad = h
        .post(
            "/api/v1/me/totp/confirm",
            Some(&sam),
            json!({"code": "000000"}),
        )
        .await;
    // (A one-in-a-million chance that 000000 is the real code; the next line would then fail.)
    assert_eq!(bad.body["code"], "invalid_code");
    let code = truckbed_auth::mfa::totp_code(&secret, now);
    let confirmed = h
        .post("/api/v1/me/totp/confirm", Some(&sam), json!({"code": code}))
        .await;
    assert_eq!(confirmed.status, StatusCode::OK, "{:?}", confirmed.body);
    let recovery: Vec<String> = serde_json::from_value(confirmed.body["codes"].clone()).unwrap();
    assert_eq!(recovery.len(), 10);
    let status = h.get("/api/v1/me/totp", Some(&sam)).await;
    assert_eq!(
        status.body,
        json!({"enabled": true, "recoveryCodesLeft": 10})
    );

    // Password now leads to a challenge.
    let challenge = h.login("sam", "user-password").await;
    assert_eq!(
        challenge.status,
        StatusCode::ACCEPTED,
        "{:?}",
        challenge.body
    );
    assert_eq!(challenge.body["methods"], json!(["totp", "recoveryCode"]));
    assert!(challenge.headers.get(header::SET_COOKIE).is_none());
    let mfa = challenge.body["mfaToken"].as_str().unwrap().to_owned();
    let replay = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": code}),
        )
        .await;
    assert_eq!(replay.body["code"], "invalid_code", "a code works once");
    let next = truckbed_auth::mfa::totp_code(&secret, now + 30);
    let signed_in = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": next}),
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::OK, "{:?}", signed_in.body);
    assert!(signed_in.headers.get(header::SET_COOKIE).is_some());
    assert_eq!(signed_in.body["user"]["totpEnabled"], true);
    let used = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": next}),
        )
        .await;
    assert_eq!(used.body["code"], "mfa_expired", "the challenge is used up");

    // A recovery code, once.
    let mfa = h.login("sam", "user-password").await.body["mfaToken"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": recovery[0].to_uppercase()}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let mfa = h.login("sam", "user-password").await.body["mfaToken"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": recovery[0]}),
        )
        .await;
    assert_eq!(r.body["code"], "invalid_code");
    // Five wrong codes end the challenge (the first already counted).
    for _ in 0..4 {
        h.post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": "zzzzz-zzzzz"}),
        )
        .await;
    }
    let r = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": recovery[1]}),
        )
        .await;
    assert_eq!(r.body["code"], "mfa_expired");

    // Required for everyone: someone without it is held at the setup.
    let riley_id = h.user(&admin, "riley", None).await;
    h.set_policy(|p| p.require_mfa = MfaRequirement::Everyone);
    let riley = h.login("riley", "user-password").await;
    assert_eq!(riley.status, StatusCode::OK);
    assert_eq!(riley.body["user"]["mfaSetupRequired"], true);
    let riley = riley.body["token"].as_str().unwrap().to_owned();
    let held = h.get("/api/v1/libraries", Some(&riley)).await;
    assert_eq!(held.status, StatusCode::FORBIDDEN);
    assert_eq!(held.body["code"], "mfa_setup_required");
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&riley)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        h.get("/api/v1/me/totp", Some(&riley)).await.status,
        StatusCode::OK
    );
    h.post(
        "/api/v1/me/totp",
        Some(&riley),
        json!({"password": "user-password"}),
    )
    .await;
    let code = truckbed_auth::mfa::totp_code(&secret_of(&h, riley_id).await, now);
    h.post(
        "/api/v1/me/totp/confirm",
        Some(&riley),
        json!({"code": code}),
    )
    .await;
    assert_eq!(
        h.get("/api/v1/libraries", Some(&riley)).await.status,
        StatusCode::OK,
        "set up: let through"
    );
    // The admin has no second step either, and is held too.
    assert_eq!(
        h.get("/api/v1/users", Some(&admin)).await.body["code"],
        "mfa_setup_required"
    );
    h.set_policy(|p| p.require_mfa = MfaRequirement::Off);

    // Lost phone: an admin resets it, and the password alone works again.
    let reset = h
        .send(
            Method::DELETE,
            &format!("/api/v1/users/{sam_id}/mfa"),
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(reset.status, StatusCode::NO_CONTENT);
    assert_eq!(h.login("sam", "user-password").await.status, StatusCode::OK);
    let off = h
        .post(
            "/api/v1/me/totp/disable",
            Some(&riley),
            json!({"password": "user-password"}),
        )
        .await;
    assert_eq!(off.status, StatusCode::NO_CONTENT);
    assert_eq!(
        h.login("riley", "user-password").await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn quick_connect_signs_a_tv_in() {
    let h = harness().await;
    let admin = h.admin().await;
    h.user(&admin, "sam", None).await;
    let sam = h.login("sam", "user-password").await.body["token"]
        .as_str()
        .unwrap()
        .to_owned();

    let start = h
        .post(
            "/api/v1/auth/quick-connect",
            None,
            json!({"deviceName": "Living room TV", "client": "truckbed-tv"}),
        )
        .await;
    assert_eq!(start.status, StatusCode::OK, "{:?}", start.body);
    let code = start.body["code"].as_str().unwrap().to_owned();
    let secret = start.body["secret"].as_str().unwrap().to_owned();
    assert_eq!(code.len(), 6);
    let poll = h
        .post(
            "/api/v1/auth/quick-connect/poll",
            None,
            json!({"secret": secret}),
        )
        .await;
    assert_eq!(poll.status, StatusCode::ACCEPTED);

    let wrong = h
        .post(
            "/api/v1/me/quick-connect",
            Some(&sam),
            json!({"code": "AAAAAA"}),
        )
        .await;
    assert_eq!(wrong.body["code"], "code_not_found");
    let typed = format!("{}-{}", &code[..3], &code[3..]).to_lowercase();
    let approved = h
        .post(
            "/api/v1/me/quick-connect",
            Some(&sam),
            json!({"code": typed}),
        )
        .await;
    assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
    assert_eq!(approved.body["deviceName"], "Living room TV");
    let again = h
        .post(
            "/api/v1/me/quick-connect",
            Some(&sam),
            json!({"code": code}),
        )
        .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "approved once");

    let signed_in = h
        .post(
            "/api/v1/auth/quick-connect/poll",
            None,
            json!({"secret": secret}),
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::OK, "{:?}", signed_in.body);
    assert_eq!(signed_in.body["user"]["username"], "sam");
    let tv = signed_in.body["token"].as_str().unwrap();
    let devices = h.get("/api/v1/me/sessions", Some(tv)).await;
    assert!(
        devices
            .body
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["deviceName"] == "Living room TV" && d["client"] == "truckbed-tv"),
        "{:?}",
        devices.body
    );
    let gone = h
        .post(
            "/api/v1/auth/quick-connect/poll",
            None,
            json!({"secret": secret}),
        )
        .await;
    assert_eq!(gone.body["code"], "quick_connect_expired");

    h.set_policy(|p| p.quick_connect = false);
    let off = h.post("/api/v1/auth/quick-connect", None, json!({})).await;
    assert_eq!(off.body["code"], "quick_connect_disabled");
}

#[tokio::test]
async fn test_email_uses_the_saved_settings() {
    let h = harness().await;
    let admin = h.admin().await;
    let no_address = h
        .post("/api/v1/system/email/test", Some(&admin), json!({}))
        .await;
    assert_eq!(no_address.status, StatusCode::BAD_REQUEST);
    let sent = h
        .post(
            "/api/v1/system/email/test",
            Some(&admin),
            json!({"to": "owner@example.com"}),
        )
        .await;
    assert_eq!(sent.status, StatusCode::NO_CONTENT, "{:?}", sent.body);
    assert_eq!(h.take_mail()[0].to, "owner@example.com");
    h.set_policy(|p| p.smtp = None);
    let off = h
        .post(
            "/api/v1/system/email/test",
            Some(&admin),
            json!({"to": "owner@example.com"}),
        )
        .await;
    assert_eq!(off.body["code"], "email_not_configured");
}

// ---------------------------------------------------------------------------------------
// Passkeys, with a software authenticator (ES256, "none" attestation).

struct SoftAuthenticator {
    key: p256::ecdsa::SigningKey,
    credential_id: Vec<u8>,
    user_handle: Vec<u8>,
    counter: u32,
}

fn cbor_bytes(b: &[u8]) -> serde_cbor_2::Value {
    serde_cbor_2::Value::Bytes(b.to_vec())
}

fn b64(data: &[u8]) -> String {
    B64.encode(data)
}

fn unb64(s: &str) -> Vec<u8> {
    B64.decode(s.trim_end_matches('=')).unwrap()
}

impl SoftAuthenticator {
    fn new() -> Self {
        Self {
            key: p256::ecdsa::SigningKey::from_slice(&[7u8; 32]).unwrap(),
            credential_id: b"soft-credential-1".to_vec(),
            user_handle: vec![],
            counter: 0,
        }
    }

    fn client_data(kind: &str, challenge: &str) -> Vec<u8> {
        json!({"type": kind, "challenge": challenge, "origin": ORIGIN, "crossOrigin": false})
            .to_string()
            .into_bytes()
    }

    fn auth_data(&self, flags: u8, attested: Option<Vec<u8>>) -> Vec<u8> {
        let mut data = Sha256::digest(HOST.as_bytes()).to_vec();
        data.push(flags);
        data.extend_from_slice(&self.counter.to_be_bytes());
        if let Some(attested) = attested {
            data.extend(attested);
        }
        data
    }

    /// `navigator.credentials.create()`.
    fn create(&mut self, options: &Value) -> Value {
        let public_key = &options["publicKey"];
        assert_eq!(public_key["rp"]["id"], HOST);
        self.user_handle = unb64(public_key["user"]["id"].as_str().unwrap());
        let point = self.key.verifying_key().to_sec1_point(false);
        let (x, y) = (point.x().unwrap(), point.y().unwrap());
        use serde_cbor_2::Value as C;
        let cose = C::Map(
            [
                (C::Integer(1), C::Integer(2)),
                (C::Integer(3), C::Integer(-7)),
                (C::Integer(-1), C::Integer(1)),
                (C::Integer(-2), cbor_bytes(x)),
                (C::Integer(-3), cbor_bytes(y)),
            ]
            .into_iter()
            .collect(),
        );
        let mut attested = vec![0u8; 16];
        attested.extend_from_slice(&(self.credential_id.len() as u16).to_be_bytes());
        attested.extend_from_slice(&self.credential_id);
        attested.extend(serde_cbor_2::to_vec(&cose).unwrap());
        // User present + verified + attested data.
        let auth_data = self.auth_data(0x45, Some(attested));
        let attestation = C::Map(
            [
                (C::Text("fmt".into()), C::Text("none".into())),
                (C::Text("attStmt".into()), C::Map(Default::default())),
                (C::Text("authData".into()), cbor_bytes(&auth_data)),
            ]
            .into_iter()
            .collect(),
        );
        let client_data =
            Self::client_data("webauthn.create", public_key["challenge"].as_str().unwrap());
        json!({
            "id": b64(&self.credential_id),
            "rawId": b64(&self.credential_id),
            "type": "public-key",
            "response": {
                "attestationObject": b64(&serde_cbor_2::to_vec(&attestation).unwrap()),
                "clientDataJSON": b64(&client_data),
            },
            "extensions": {}
        })
    }

    /// `navigator.credentials.get()`.
    fn get(&mut self, options: &Value) -> Value {
        use p256::ecdsa::signature::Signer;
        let public_key = &options["publicKey"];
        self.counter += 1;
        let auth_data = self.auth_data(0x05, None);
        let client_data =
            Self::client_data("webauthn.get", public_key["challenge"].as_str().unwrap());
        let mut signed = auth_data.clone();
        signed.extend(Sha256::digest(&client_data));
        let signature: p256::ecdsa::Signature = self.key.sign(&signed);
        json!({
            "id": b64(&self.credential_id),
            "rawId": b64(&self.credential_id),
            "type": "public-key",
            "response": {
                "authenticatorData": b64(&auth_data),
                "clientDataJSON": b64(&client_data),
                "signature": b64(signature.to_der().as_bytes()),
                "userHandle": b64(&self.user_handle),
            },
            "extensions": {}
        })
    }
}

#[tokio::test]
async fn passkeys_register_and_sign_in() {
    let h = harness().await;
    let admin = h.admin().await;
    h.user(&admin, "sam", None).await;
    let sam = h.login("sam", "user-password").await.body["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let browser = [("origin", ORIGIN), ("host", HOST)];

    let elsewhere = h
        .send(
            Method::POST,
            "/api/v1/me/passkeys/start",
            Some(&sam),
            Some(json!({"password": "user-password"})),
            &[("origin", "https://evil.example"), ("host", HOST)],
        )
        .await;
    assert_eq!(elsewhere.status, StatusCode::FORBIDDEN, "another site");

    let start = h
        .send(
            Method::POST,
            "/api/v1/me/passkeys/start",
            Some(&sam),
            Some(json!({"password": "user-password"})),
            &browser,
        )
        .await;
    assert_eq!(start.status, StatusCode::OK, "{:?}", start.body);
    assert_eq!(
        start.body["options"]["publicKey"]["authenticatorSelection"]["residentKey"], "preferred",
        "discoverable where possible, for passwordless sign-in"
    );
    let mut authenticator = SoftAuthenticator::new();
    let credential = authenticator.create(&start.body["options"]);
    let finish = h
        .send(
            Method::POST,
            "/api/v1/me/passkeys/finish",
            Some(&sam),
            Some(json!({"ceremony": start.body["ceremony"], "name": "Phone", "credential": credential})),
            &browser,
        )
        .await;
    assert_eq!(finish.status, StatusCode::CREATED, "{:?}", finish.body);
    assert_eq!(finish.body["name"], "Phone");
    assert_eq!(finish.body["host"], HOST);
    let key_id = finish.body["id"].as_i64().unwrap();

    // Passwordless: the browser picks the passkey; the user handle finds the account.
    let start = h
        .send(
            Method::POST,
            "/api/v1/auth/passkey/start",
            None,
            Some(json!({})),
            &browser,
        )
        .await;
    assert_eq!(start.status, StatusCode::OK, "{:?}", start.body);
    assert!(
        start.body["options"]
            .get("mediation")
            .is_none_or(Value::is_null)
    );
    let assertion = authenticator.get(&start.body["options"]);
    let signed_in = h
        .send(
            Method::POST,
            "/api/v1/auth/passkey/finish",
            None,
            Some(json!({"ceremony": start.body["ceremony"], "credential": assertion.clone()})),
            &browser,
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::OK, "{:?}", signed_in.body);
    assert_eq!(signed_in.body["user"]["username"], "sam");
    assert_eq!(signed_in.body["user"]["passkeys"], 1);
    let replayed = h
        .send(
            Method::POST,
            "/api/v1/auth/passkey/finish",
            None,
            Some(json!({"ceremony": start.body["ceremony"], "credential": assertion})),
            &browser,
        )
        .await;
    assert_eq!(
        replayed.body["code"], "passkey_failed",
        "a ceremony works once"
    );

    // After the password, a passkey is the second step.
    let challenge = h.login("sam", "user-password").await;
    assert_eq!(challenge.status, StatusCode::ACCEPTED);
    assert_eq!(challenge.body["methods"], json!(["passkey"]));
    let start = h
        .send(
            Method::POST,
            "/api/v1/auth/passkey/start",
            None,
            Some(json!({"mfaToken": challenge.body["mfaToken"]})),
            &browser,
        )
        .await;
    assert_eq!(start.status, StatusCode::OK, "{:?}", start.body);
    let assertion = authenticator.get(&start.body["options"]);
    let second = h
        .send(
            Method::POST,
            "/api/v1/auth/passkey/finish",
            None,
            Some(json!({"ceremony": start.body["ceremony"], "credential": assertion})),
            &browser,
        )
        .await;
    assert_eq!(second.status, StatusCode::OK, "{:?}", second.body);

    let list = h.get("/api/v1/me/passkeys", Some(&sam)).await;
    assert!(list.body[0]["lastUsedAt"].is_i64());
    let renamed = h
        .send(
            Method::PATCH,
            &format!("/api/v1/me/passkeys/{key_id}"),
            Some(&sam),
            Some(json!({"name": "Pixel"})),
            &[],
        )
        .await;
    assert_eq!(renamed.status, StatusCode::NO_CONTENT);
    let removed = h
        .send(
            Method::DELETE,
            &format!("/api/v1/me/passkeys/{key_id}"),
            Some(&sam),
            None,
            &[],
        )
        .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    assert_eq!(h.login("sam", "user-password").await.status, StatusCode::OK);
}
