//! `PATCH /me/preferences`: a change names only what it changes, and two devices changing
//! different things at the same moment both get theirs.

use axum::http::{Method, StatusCode, header};
use serde_json::{Map, Value, json};
use truckbed_db::{sqlx, user_data};

use crate::caps::together;
use crate::common::{Harness, Resp, role, user};
use crate::contract::{OPERATIONS, resolved, wrong};

const PREFERENCES: &str = "/api/v1/me/preferences";

async fn change(h: &Harness, token: &str, body: Value) -> Resp {
    h.patch(PREFERENCES, Some(token), body).await
}

async fn saved(h: &Harness, token: &str) -> Value {
    h.get(PREFERENCES, Some(token)).await.json_ok()
}

/// `document` with the fields of `changes` in place of its own.
fn with(document: &Value, changes: Value) -> Value {
    let mut document = document.clone();
    for (field, value) in changes.as_object().unwrap() {
        document[field] = value.clone();
    }
    document
}

/// A library's view as it is answered, sorted by `sort`.
fn view(sort: &str) -> Value {
    json!({
        "view": "list", "sort": sort, "order": "desc", "group": "none", "columns": ["title"],
        "filters": {"played": null, "resolutions": [], "codecs": [], "hdr": null,
                    "addedWithinDays": null, "missingMetadata": null},
    })
}

/// A theme choice of one theme, as it is answered.
fn one(theme: &str) -> Value {
    json!({"matchDevice": false, "theme": theme, "darkTheme": "dark", "lightTheme": "light"})
}

/// Every preference, each with a value that isn't its default.
fn all_set() -> Value {
    json!({
        "showTechBadges": true, "density": "compact", "autoplayNext": false,
        "subtitleSize": "large", "subtitleBackground": false, "subtitleColor": "cyan",
        "subtitleEdge": "raised", "keyboardShortcuts": false, "theme": one("aurora"),
        "audioLanguage": "jpn", "subtitleLanguage": "eng", "subtitleMode": "always",
        "disclosure": {"techDetails": true}, "libraries": {"1": view("rating")},
    })
}

#[tokio::test]
async fn a_change_touches_only_the_fields_it_names() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let defaults = saved(&h, &admin).await;

    let answer = change(&h, &admin, json!({"density": "compact"})).await;
    let compact = with(&defaults, json!({"density": "compact"}));
    assert_eq!(answer.json_ok(), compact, "the whole document comes back");
    let answer = change(
        &h,
        &admin,
        json!({"autoplayNext": false, "audioLanguage": "ja"}),
    )
    .await;
    let both = with(
        &compact,
        json!({"autoplayNext": false, "audioLanguage": "jpn"}),
    );
    assert_eq!(answer.json_ok(), both, "the language in its stored form");
    assert_eq!(saved(&h, &admin).await, both);

    // Someone else's are their own.
    let (_, sam) = user(&h, &admin, "sam", json!({})).await;
    assert_eq!(saved(&h, &sam).await, defaults);
}

#[tokio::test]
async fn an_empty_change_answers_what_is_stored_and_saves_nothing() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let me = h.get("/api/v1/auth/me", Some(&admin)).await.json_ok();
    let id = me["id"].as_i64().unwrap();
    let defaults = saved(&h, &admin).await;
    assert_eq!(change(&h, &admin, json!({})).await.json_ok(), defaults);
    let stored = user_data::preferences(&h.state.db, id).await.unwrap();
    assert_eq!(stored, None);

    let set = change(&h, &admin, all_set()).await.json_ok();
    sqlx::query("UPDATE user_preferences SET updated_at = 1")
        .execute(h.state.db.pool())
        .await
        .unwrap();
    assert_eq!(change(&h, &admin, json!({})).await.json_ok(), set);
    let written: i64 = sqlx::query_scalar("SELECT updated_at FROM user_preferences")
        .fetch_one(h.state.db.pool())
        .await
        .unwrap();
    assert_eq!(written, 1);
}

/// Every preference there is, one at a time.
#[tokio::test]
async fn null_puts_a_field_back_to_its_default() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let defaults = saved(&h, &admin).await;
    let mut expected = change(&h, &admin, all_set()).await.json_ok();
    assert_eq!(expected, all_set());
    for (field, default) in defaults.as_object().unwrap() {
        assert_ne!(&expected[field], default, "{field} was set");
        expected[field] = default.clone();
        let mut request = Map::new();
        request.insert(field.clone(), Value::Null);
        let answer = change(&h, &admin, request.into()).await;
        assert_eq!(answer.json_ok(), expected, "{field}");
        assert_eq!(saved(&h, &admin).await, expected, "{field}");
    }
    assert_eq!(expected, defaults);
}

/// A request can name every field the document has and no other, and may leave each out or
/// send `null` for it.
#[test]
fn the_contract_lets_a_change_name_every_preference() {
    let named = |method: Method| {
        let operation = OPERATIONS
            .iter()
            .find(|o| o.path == PREFERENCES && o.method == method);
        operation.unwrap_or_else(|| panic!("the contract has no {method} {PREFERENCES}"))
    };
    let request = resolved(named(Method::PATCH).json_body().unwrap());
    let document = resolved(named(Method::GET).json_answer(StatusCode::OK).unwrap());
    let fields = |schema: &'static Value| -> Vec<&String> {
        schema["properties"].as_object().unwrap().keys().collect()
    };
    assert_eq!(fields(request), fields(document));
    assert_eq!(request.get("required"), None, "each can be left out");
    let takes_null = |schema: &Value| {
        let kinds = schema["type"].as_array();
        let choices = schema["oneOf"].as_array();
        kinds.is_some_and(|kinds| kinds.contains(&json!("null")))
            || choices.is_some_and(|choices| choices.contains(&json!({"type": "null"})))
    };
    for (field, schema) in request["properties"].as_object().unwrap() {
        assert!(takes_null(schema), "{field}: {schema}");
        // A default would say that leaving the field out sets it.
        assert_eq!(schema.get("default"), None, "{field}");
        // So can an entry of a map.
        if let Some(entry) = schema.get("additionalProperties") {
            assert!(takes_null(resolved(entry)), "{field}'s entries: {entry}");
        }
    }
}

#[tokio::test]
async fn each_panel_and_each_library_is_a_field_of_its_own() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let first = json!({
        "disclosure": {"techDetails": true, "advanced": false},
        "libraries": {"1": view("rating"), "2": view("size")},
    });
    let start = change(&h, &admin, first).await.json_ok();

    // One is replaced, one is new, one is removed, and one that isn't there is removed again.
    let next = json!({
        "disclosure": {"techDetails": false, "cast": true, "advanced": null, "gone": null},
        "libraries": {"2": {"sort": "date_added"}, "3": view("title"), "9": null},
    });
    let answer = change(&h, &admin, next).await.json_ok();
    // A view is replaced whole: what the request's leaves out is at its default, not as it was.
    let plain = json!({
        "view": "grid", "sort": "date_added", "order": "asc", "group": "none", "columns": [],
        "filters": view("title")["filters"],
    });
    let expected = json!({
        "disclosure": {"techDetails": false, "cast": true},
        "libraries": {"1": view("rating"), "2": plain, "3": view("title")},
    });
    let expected = with(&start, expected);
    assert_eq!(answer, expected);
    assert_eq!(saved(&h, &admin).await, expected);

    let answer = change(
        &h,
        &admin,
        json!({"libraries": {"1": null}, "disclosure": {}}),
    )
    .await;
    let mut expected = expected;
    expected["libraries"].as_object_mut().unwrap().remove("1");
    assert_eq!(answer.json_ok(), expected);
}

#[tokio::test]
async fn a_refused_change_changes_nothing() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    // As many panels as one account can have, so that the bound is about what is stored too.
    let panels: Map<String, Value> = (0..200).map(|n| (format!("p{n}"), json!(true))).collect();
    let stored = with(&all_set(), json!({ "disclosure": panels }));
    let before = change(&h, &admin, stored).await.json_ok();
    let long = "x".repeat(65);
    for body in [
        json!({"noSuchField": 1}),
        json!({"noSuchField": null}),
        json!({"libraries": {"1": {"noSuchField": 1}}}),
        json!({"density": "huge"}),
        json!({"showTechBadges": "yes"}),
        json!({"libraries": {"movies": {}}}),
        json!({"libraries": {"2": {"columns": vec!["title"; 31]}}}),
        json!({"disclosure": {"one more": true}}),
        json!({"disclosure": {"p0": null, long: true}}),
        json!({"audioLanguage": "japanese"}),
        json!({"subtitleLanguage": ""}),
        json!({"subtitleMode": "never"}),
        json!({"theme": one("no-such-theme")}),
        json!({"theme": one("custom-9")}),
    ] {
        // With a change that is fine by itself.
        let r = change(&h, &admin, with(&body, json!({"autoplayNext": true}))).await;
        let problem = wrong(&r, StatusCode::BAD_REQUEST, "bad_request");
        assert_eq!(problem, None, "{body}");
        assert_eq!(saved(&h, &admin).await, before, "{body}");
    }
    let r = h
        .patch(PREFERENCES, None, json!({"density": "compact"}))
        .await;
    let problem = wrong(&r, StatusCode::UNAUTHORIZED, "unauthorized");
    assert_eq!(problem, None);

    // Room for one panel: another takes its place.
    let swapped = change(
        &h,
        &admin,
        json!({"disclosure": {"p0": null, "one more": true}}),
    )
    .await;
    let panels = &swapped.json_ok()["disclosure"];
    assert_eq!(panels.as_object().unwrap().len(), 200);
    assert_eq!(
        (panels.get("p0"), &panels["one more"]),
        (None, &json!(true))
    );
}

/// A theme is checked when a request names one, so what the role stopped allowing stands in
/// the way of nothing else.
#[tokio::test]
async fn a_theme_is_checked_against_the_role_when_a_change_names_one() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let viewers = role(&h, &admin, json!({"name": "Viewers"})).await;
    let (_, vera) = user(&h, &admin, "vera", json!({"roleId": viewers})).await;
    let set_role = async |body: Value| {
        let uri = format!("/api/v1/roles/{viewers}");
        h.patch(&uri, Some(&admin), body).await.json_ok();
    };
    let start = change(&h, &vera, json!({"theme": one("aurora")})).await;
    let start = start.json_ok();
    assert_eq!(start["theme"], one("aurora"));

    set_role(json!({"allThemes": false, "themeIds": ["light"]})).await;
    let answer = change(&h, &vera, json!({"autoplayNext": false})).await;
    let kept = with(&start, json!({"autoplayNext": false}));
    assert_eq!(answer.json_ok(), kept, "the stored theme stays as it is");
    for theme in ["aurora", "midnight"] {
        let r = change(
            &h,
            &vera,
            json!({"theme": one(theme), "density": "compact"}),
        )
        .await;
        let problem = wrong(&r, StatusCode::BAD_REQUEST, "bad_request");
        assert_eq!(problem, None, "{theme}");
    }
    assert_eq!(saved(&h, &vera).await, kept);
    let answer = change(&h, &vera, json!({"theme": one("light")})).await;
    assert_eq!(answer.json_ok()["theme"], one("light"));

    set_role(json!({"chooseTheme": false})).await;
    let r = change(&h, &vera, json!({"theme": one("light")})).await;
    assert_eq!(wrong(&r, StatusCode::FORBIDDEN, "forbidden"), None);
    let answer = change(&h, &vera, json!({"density": "compact"})).await;
    assert_eq!(answer.json_ok()["density"], "compact");
    let answer = change(&h, &vera, json!({"theme": null})).await;
    assert_eq!(answer.json_ok()["theme"], Value::Null, "always allowed");
}

/// A stored document keeps what it says when it is older than a field, or has one that is gone.
#[tokio::test]
async fn an_older_document_takes_a_change() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let defaults = saved(&h, &admin).await;
    let me = h.get("/api/v1/auth/me", Some(&admin)).await.json_ok();
    let id = me["id"].as_i64().unwrap();
    let older = json!({"density": "compact", "libraries": {"1": {"sort": "rating"}}, "gone": 1});
    user_data::set_preferences(&h.state.db, id, &older.to_string())
        .await
        .unwrap();
    let answer = change(
        &h,
        &admin,
        json!({"subtitleEdge": "raised", "disclosure": {"cast": true}}),
    )
    .await;
    let mut expected = with(
        &defaults,
        json!({"density": "compact", "subtitleEdge": "raised", "disclosure": {"cast": true}}),
    );
    let mut kept = view("rating");
    for (field, default) in [("view", "grid"), ("order", "asc")] {
        kept[field] = json!(default);
    }
    kept["columns"] = json!([]);
    expected["libraries"]["1"] = kept;
    assert_eq!(answer.json_ok(), expected);
    assert_eq!(saved(&h, &admin).await, expected);
}

/// There is one way to save preferences.
#[tokio::test]
async fn the_whole_document_has_no_route_of_its_own() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let document = saved(&h, &admin).await;
    let r = h.put(PREFERENCES, Some(&admin), document).await;
    let problem = wrong(&r, StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed");
    assert_eq!(problem, None);
    let allowed = r.headers[header::ALLOW].to_str().unwrap();
    let mut allowed: Vec<&str> = allowed.split(',').collect();
    allowed.sort_unstable();
    assert_eq!(allowed, ["GET", "HEAD", "PATCH"]);
}

/// Two devices of one account, each saving another thing at the same moment. Reading the
/// document, changing it and writing it back in steps would lose one of the two.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_changes_of_different_things_all_hold() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let defaults = saved(&h, &admin).await;
    let mut lost = Vec::new();
    for (account, one, other, both) in [
        (
            "two-fields",
            json!({"density": "compact"}),
            json!({"autoplayNext": false}),
            json!({"density": "compact", "autoplayNext": false}),
        ),
        (
            "two-libraries",
            json!({"libraries": {"1": view("rating")}}),
            json!({"libraries": {"2": view("size")}}),
            json!({"libraries": {"1": view("rating"), "2": view("size")}}),
        ),
        (
            "two-panels",
            json!({"disclosure": {"cast": true}}),
            json!({"disclosure": {"techDetails": false}}),
            json!({"disclosure": {"cast": true, "techDetails": false}}),
        ),
    ] {
        let (_, token) = user(&h, &admin, account, json!({})).await;
        let requests = [one, other].map(|body| change(&h, &token, body));
        for answer in together(&h, requests).await {
            answer.json_ok();
        }
        let after = saved(&h, &token).await;
        if after != with(&defaults, both) {
            lost.push(format!("{account}: {after}"));
        }
    }
    assert!(lost.is_empty(), "a change was lost:\n{}", lost.join("\n"));
}
