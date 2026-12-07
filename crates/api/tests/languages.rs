//! Default audio and subtitle languages: a role's, an account's own, and the ones that apply
//! to the signed-in account (`languageDefaults` on `GET /auth/me`).

mod common;

use axum::http::StatusCode;
use common::Harness;
use serde_json::{Value, json};

const PASSWORD: &str = "a good password 1";

async fn role(h: &Harness, admin: &str, body: Value) -> i64 {
    let r = h.post("/api/v1/roles", Some(admin), body).await;
    r.json_at(StatusCode::CREATED)["id"].as_i64().unwrap()
}

/// Creates an account in a role, signs it in, and returns its token.
async fn user(h: &Harness, admin: &str, name: &str, role_id: i64) -> String {
    let created = h
        .post(
            "/api/v1/users",
            Some(admin),
            json!({"username": name, "password": PASSWORD, "roleId": role_id}),
        )
        .await;
    created.json_at(StatusCode::CREATED);
    h.login(name, PASSWORD).await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn role_languages(h: &Harness, admin: &str, id: i64) -> Value {
    let roles = h.get("/api/v1/roles", Some(admin)).await.json_ok();
    roles
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap_or_else(|| panic!("no role {id}: {roles}"))["languages"]
        .clone()
}

async fn effective(h: &Harness, token: &str) -> Value {
    h.get("/api/v1/auth/me", Some(token)).await.json_ok()["languageDefaults"].clone()
}

fn languages(audio: Value, subtitle: Value, mode: Value) -> Value {
    json!({"audioLanguage": audio, "subtitleLanguage": subtitle, "subtitleMode": mode})
}

#[tokio::test]
async fn a_role_keeps_its_default_languages_in_one_form() {
    let h = Harness::new().await;
    let admin = h.admin().await;

    // A role made without them has none.
    let plain = role(&h, &admin, json!({"name": "Plain"})).await;
    assert_eq!(
        role_languages(&h, &admin, plain).await,
        languages(Value::Null, Value::Null, Value::Null)
    );

    // Any form of a code is stored as ISO 639-2/B.
    let id = role(
        &h,
        &admin,
        json!({"name": "Films", "languages": {"audioLanguage": "de", "subtitleLanguage": "pt-BR", "subtitleMode": "always"}}),
    )
    .await;
    assert_eq!(
        role_languages(&h, &admin, id).await,
        languages(json!("ger"), json!("por"), json!("always"))
    );

    // A change to something else leaves them.
    let r = h
        .patch(
            &format!("/api/v1/roles/{id}"),
            Some(&admin),
            json!({"name": "Movies"}),
        )
        .await;
    assert_eq!(r.json_ok()["languages"]["audioLanguage"], "ger");

    // `languages` replaces all three: what it leaves out is cleared.
    let r = h
        .patch(
            &format!("/api/v1/roles/{id}"),
            Some(&admin),
            json!({"languages": {"subtitleLanguage": "FRA", "subtitleMode": "audio_differs"}}),
        )
        .await;
    assert_eq!(
        r.json_ok()["languages"],
        languages(Value::Null, json!("fre"), json!("audio_differs"))
    );

    // Not a language code, or not a mode.
    for (body, what) in [
        (json!({"languages": {"audioLanguage": "klingon"}}), "a name"),
        (
            json!({"languages": {"subtitleLanguage": "xx"}}),
            "no language",
        ),
        (
            json!({"languages": {"audioLanguage": "und"}}),
            "undetermined",
        ),
    ] {
        let r = h
            .patch(&format!("/api/v1/roles/{id}"), Some(&admin), body)
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{what}: {}", r.text());
    }
    let r = h
        .patch(
            &format!("/api/v1/roles/{id}"),
            Some(&admin),
            json!({"languages": {"subtitleMode": "sometimes"}}),
        )
        .await;
    assert!(r.status.is_client_error(), "{}", r.text());
    let r = h
        .post(
            "/api/v1/roles",
            Some(&admin),
            json!({"name": "Bad", "languages": {"audioLanguage": "e"}}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text());
    assert_eq!(
        role_languages(&h, &admin, id).await,
        languages(Value::Null, json!("fre"), json!("audio_differs")),
        "a refused change changes nothing"
    );

    // The built-in Admin role takes only a new name: sent back unchanged is fine.
    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    let admin_role = roles
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["builtin"] == "admin")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let r = h
        .patch(
            &format!("/api/v1/roles/{admin_role}"),
            Some(&admin),
            json!({"languages": {"audioLanguage": null}}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let r = h
        .patch(
            &format!("/api/v1/roles/{admin_role}"),
            Some(&admin),
            json!({"languages": {"audioLanguage": "eng"}}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());
}

#[tokio::test]
async fn an_account_keeps_its_own_default_languages() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let d = h
        .get("/api/v1/me/preferences", Some(&admin))
        .await
        .json_ok();
    assert_eq!(
        (
            &d["audioLanguage"],
            &d["subtitleLanguage"],
            &d["subtitleMode"]
        ),
        (&Value::Null, &Value::Null, &Value::Null),
        "unset until saved: the role's apply"
    );

    let saved = h
        .put(
            "/api/v1/me/preferences",
            Some(&admin),
            json!({"audioLanguage": "jpn", "subtitleLanguage": "en-GB", "subtitleMode": "audio_differs"}),
        )
        .await;
    let saved = saved.json_ok();
    assert_eq!(
        (
            &saved["audioLanguage"],
            &saved["subtitleLanguage"],
            &saved["subtitleMode"]
        ),
        (&json!("jpn"), &json!("eng"), &json!("audio_differs"))
    );
    let got = h
        .get("/api/v1/me/preferences", Some(&admin))
        .await
        .json_ok();
    assert_eq!(got["subtitleLanguage"], "eng");

    for body in [
        json!({"audioLanguage": "japanese"}),
        json!({"subtitleLanguage": "zz"}),
        json!({"audioLanguage": ""}),
    ] {
        let r = h
            .put("/api/v1/me/preferences", Some(&admin), body.clone())
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}: {}", r.text());
    }
    let r = h
        .put(
            "/api/v1/me/preferences",
            Some(&admin),
            json!({"subtitleMode": "never"}),
        )
        .await;
    assert!(r.status.is_client_error(), "{}", r.text());
    assert_eq!(
        h.get("/api/v1/me/preferences", Some(&admin))
            .await
            .json_ok()["audioLanguage"],
        "jpn",
        "a refused save changes nothing"
    );

    // A client from before these fields sends the document back without them: they stay.
    let r = h
        .put(
            "/api/v1/me/preferences",
            Some(&admin),
            json!({"showTechBadges": true}),
        )
        .await;
    let r = r.json_ok();
    assert_eq!(r["showTechBadges"], true);
    assert_eq!(
        (
            &r["audioLanguage"],
            &r["subtitleLanguage"],
            &r["subtitleMode"]
        ),
        (&json!("jpn"), &json!("eng"), &json!("audio_differs"))
    );
    // `null` clears one; the others stay.
    let r = h
        .put(
            "/api/v1/me/preferences",
            Some(&admin),
            json!({"audioLanguage": null}),
        )
        .await;
    let r = r.json_ok();
    assert_eq!(
        (&r["audioLanguage"], &r["subtitleLanguage"]),
        (&Value::Null, &json!("eng"))
    );
    let got = h
        .get("/api/v1/me/preferences", Some(&admin))
        .await
        .json_ok();
    assert_eq!(
        (&got["audioLanguage"], &got["subtitleMode"]),
        (&Value::Null, &json!("audio_differs"))
    );
}

#[tokio::test]
async fn the_defaults_that_apply_are_ones_own_then_the_roles() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let films = role(
        &h,
        &admin,
        json!({"name": "Films", "languages": {"audioLanguage": "eng", "subtitleLanguage": "spa", "subtitleMode": "always"}}),
    )
    .await;
    let ana = user(&h, &admin, "ana", films).await;

    // Nothing of her own: the role's.
    assert_eq!(
        effective(&h, &ana).await,
        languages(json!("eng"), json!("spa"), json!("always"))
    );
    // The sign-in answer carries them too.
    let login = h.login("ana", PASSWORD).await.json_ok();
    assert_eq!(login["user"]["languageDefaults"]["subtitleLanguage"], "spa");

    let me = h.get("/api/v1/auth/me", Some(&ana)).await.json_ok();
    assert_eq!(me["roleLanguageDefaults"], me["languageDefaults"]);

    // Her own audio language wins; the rest stays the role's.
    h.put(
        "/api/v1/me/preferences",
        Some(&ana),
        json!({"audioLanguage": "ja", "subtitleLanguage": null, "subtitleMode": null}),
    )
    .await
    .json_ok();
    assert_eq!(
        effective(&h, &ana).await,
        languages(json!("jpn"), json!("spa"), json!("always"))
    );
    let me = h.get("/api/v1/auth/me", Some(&ana)).await.json_ok();
    assert_eq!(
        me["roleLanguageDefaults"],
        languages(json!("eng"), json!("spa"), json!("always")),
        "the role's alone, whatever she set"
    );

    // A change to the role reaches what she hasn't set herself.
    h.patch(
        &format!("/api/v1/roles/{films}"),
        Some(&admin),
        json!({"languages": {"audioLanguage": "ger", "subtitleMode": "off"}}),
    )
    .await
    .json_ok();
    assert_eq!(
        effective(&h, &ana).await,
        languages(json!("jpn"), Value::Null, json!("off"))
    );

    // Her own mode wins over the role's.
    h.put(
        "/api/v1/me/preferences",
        Some(&ana),
        json!({"subtitleMode": "audio_differs", "subtitleLanguage": "fr"}),
    )
    .await
    .json_ok();
    assert_eq!(
        effective(&h, &ana).await,
        languages(json!("jpn"), json!("fre"), json!("audio_differs"))
    );

    // Moved to a role without defaults: only her own are left.
    let plain = role(&h, &admin, json!({"name": "Plain"})).await;
    let ana_id = h.get("/api/v1/auth/me", Some(&ana)).await.json_ok()["id"]
        .as_i64()
        .unwrap();
    h.patch(
        &format!("/api/v1/users/{ana_id}"),
        Some(&admin),
        json!({"roleId": plain}),
    )
    .await
    .json_ok();
    h.put(
        "/api/v1/me/preferences",
        Some(&ana),
        json!({"audioLanguage": null}),
    )
    .await
    .json_ok();
    assert_eq!(
        effective(&h, &ana).await,
        languages(Value::Null, json!("fre"), json!("audio_differs"))
    );

    // Someone else's account doesn't carry them.
    let users = h.get("/api/v1/users", Some(&admin)).await.json_ok();
    let listed = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "ana")
        .unwrap();
    assert_eq!(listed["languageDefaults"], Value::Null);
    assert_eq!(listed["roleLanguageDefaults"], Value::Null);
}
