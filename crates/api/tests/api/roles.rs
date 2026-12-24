//! Configurable roles: role management, what each permission opens, the rules against
//! handing out more than you hold, library access through roles, and the request fields
//! from before roles were configurable.

use crate::common::{
    ADMIN_PASSWORD, Harness, PASSWORD, next_frame, open_events, read_until, role, user,
};
use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use truckbed_api::accounts::MfaRequirement;
use truckbed_core::model::Permission;

/// Adds a library over a folder of its own.
async fn library(h: &Harness, admin: &str, name: &str) -> i64 {
    let folder = h.media.path().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let r = h
        .post(
            "/api/v1/libraries",
            Some(admin),
            json!({"name": name, "kind": "movies", "paths": [folder]}),
        )
        .await;
    r.json_at(StatusCode::CREATED)["id"].as_i64().unwrap()
}

/// The built-in roles' ids: `(admin, default)`.
async fn builtin_roles(h: &Harness, admin: &str) -> (i64, i64) {
    let roles = h.get("/api/v1/roles", Some(admin)).await.json_ok();
    let id = |builtin: &str| {
        roles
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["builtin"] == builtin)
            .unwrap_or_else(|| panic!("no {builtin} role: {roles}"))["id"]
            .as_i64()
            .unwrap()
    };
    (id("admin"), id("default"))
}

/// Ids of the libraries the caller sees, sorted.
async fn visible_libraries(h: &Harness, token: &str) -> Vec<i64> {
    let mut ids: Vec<i64> = h
        .get("/api/v1/libraries", Some(token))
        .await
        .json_ok()
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_i64().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

#[track_caller]
fn assert_error(r: &crate::common::Resp, status: StatusCode, code: &str, what: &str) {
    assert_eq!(r.status, status, "{what}: body {:?}", r.text());
    assert_eq!(r.json()["code"], code, "{what}");
}

#[tokio::test]
async fn role_crud_and_validation() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let lib = library(&h, &admin, "Films").await;

    // A new server has the two built-in roles, Admin first.
    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    assert_eq!(
        roles,
        json!([
            {"id": roles[0]["id"], "name": "Admin", "builtin": "admin", "allLibraries": true,
             "libraryIds": [], "fileDetails": true, "userCount": 1,
             "chooseTheme": true, "allThemes": true, "themeIds": [],
             "languages": {"audioLanguage": null, "subtitleLanguage": null, "subtitleMode": null},
             "playlists": true, "remoteStreams": 0,
             "permissions": ["manage_users", "manage_libraries", "manage_settings", "manage_plugins"],
             "settingsAreas": crate::settings_areas::AREAS},
            {"id": roles[1]["id"], "name": "User", "builtin": "default", "allLibraries": true,
             "libraryIds": [], "fileDetails": true, "userCount": 0, "permissions": [],
             "settingsAreas": [],
             "chooseTheme": true, "allThemes": true, "themeIds": [],
             "languages": {"audioLanguage": null, "subtitleLanguage": null, "subtitleMode": null},
             "playlists": true, "remoteStreams": 0},
        ])
    );
    let (admin_role, default_role) = builtin_roles(&h, &admin).await;

    // The defaults of a new role: every library, file details, no permission.
    let plain = h
        .post(
            "/api/v1/roles",
            Some(&admin),
            json!({"name": "  Friends  "}),
        )
        .await
        .json_at(StatusCode::CREATED);
    assert_eq!(plain["name"], "Friends", "the name is trimmed");
    assert_eq!(plain["builtin"], Value::Null);
    assert_eq!(plain["allLibraries"], true);
    assert_eq!(plain["fileDetails"], true);
    assert_eq!(plain["playlists"], true);
    assert_eq!(plain["permissions"], json!([]));
    assert_eq!(plain["userCount"], 0);

    let kids = h
        .post(
            "/api/v1/roles",
            Some(&admin),
            json!({"name": "Kids", "allLibraries": false, "libraryIds": [lib], "fileDetails": false}),
        )
        .await
        .json_at(StatusCode::CREATED);
    assert_eq!(kids["libraryIds"], json!([lib]));
    assert_eq!(kids["allLibraries"], false);
    assert_eq!(kids["fileDetails"], false);
    let kids = kids["id"].as_i64().unwrap();

    // Validation: plain 400s, and 409 for a name that's taken.
    for (body, what) in [
        (json!({"name": "   "}), "an empty name"),
        (json!({"name": "x".repeat(65)}), "a long name"),
        (json!({"name": "two\nlines"}), "a line break"),
        (
            json!({"name": "Ghost", "allLibraries": false, "libraryIds": [lib + 100]}),
            "an unknown library",
        ),
        (
            json!({"name": "Librarians", "allLibraries": false, "permissions": ["manage_libraries"]}),
            "managing libraries without seeing them all",
        ),
    ] {
        let r = h.post("/api/v1/roles", Some(&admin), body).await;
        assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", what);
    }
    let unknown = h
        .post(
            "/api/v1/roles",
            Some(&admin),
            json!({"name": "X", "permissions": ["fly"]}),
        )
        .await;
    assert!(
        unknown.status.is_client_error(),
        "an unknown permission: {}",
        unknown.status
    );
    let taken = h
        .post("/api/v1/roles", Some(&admin), json!({"name": "kids"}))
        .await;
    assert_error(
        &taken,
        StatusCode::CONFLICT,
        "conflict",
        "a taken name, any case",
    );
    let renamed = h
        .patch(
            &format!("/api/v1/roles/{kids}"),
            Some(&admin),
            json!({"name": "FRIENDS"}),
        )
        .await;
    assert_error(
        &renamed,
        StatusCode::CONFLICT,
        "conflict",
        "renaming onto another role",
    );
    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    assert_eq!(
        roles.as_array().unwrap().len(),
        4,
        "refused roles weren't created"
    );

    // Editing: fields left out stay.
    let edited = h
        .patch(
            &format!("/api/v1/roles/{kids}"),
            Some(&admin),
            json!({"name": "Children", "permissions": ["manage_plugins"]}),
        )
        .await
        .json_ok();
    assert_eq!(edited["name"], "Children");
    assert_eq!(edited["permissions"], json!(["manage_plugins"]));
    assert_eq!(edited["libraryIds"], json!([lib]));
    assert_eq!(edited["fileDetails"], false);
    let missing = h
        .patch(
            "/api/v1/roles/9999",
            Some(&admin),
            json!({"name": "Nobody"}),
        )
        .await;
    assert_error(&missing, StatusCode::NOT_FOUND, "not_found", "no such role");
    let bad = h
        .patch(
            &format!("/api/v1/roles/{kids}"),
            Some(&admin),
            json!({"permissions": ["manage_libraries"]}),
        )
        .await;
    assert_error(
        &bad,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "libraries without all of them",
    );

    // The built-in Admin role: its name changes; anything else is refused, but sending its
    // own values back is no change.
    let whole = h
        .patch(
            &format!("/api/v1/roles/{admin_role}"),
            Some(&admin),
            json!({"name": "Owners", "allLibraries": true, "libraryIds": [], "fileDetails": true,
                   "permissions": ["manage_plugins", "manage_settings", "manage_libraries", "manage_users"]}),
        )
        .await
        .json_ok();
    assert_eq!(whole["name"], "Owners");
    for change in [
        json!({"permissions": ["manage_users"]}),
        json!({"fileDetails": false}),
        json!({"allLibraries": false}),
        json!({"libraryIds": [lib]}),
    ] {
        let r = h
            .patch(
                &format!("/api/v1/roles/{admin_role}"),
                Some(&admin),
                change.clone(),
            )
            .await;
        assert_error(&r, StatusCode::CONFLICT, "conflict", &change.to_string());
    }
    let me = h.get("/api/v1/auth/me", Some(&admin)).await.json_ok();
    assert_eq!(me["roleName"], "Owners");
    assert_eq!(
        me["permissions"].as_array().unwrap().len(),
        Permission::ALL.len()
    );

    // The default role can be edited.
    let default = h
        .patch(
            &format!("/api/v1/roles/{default_role}"),
            Some(&admin),
            json!({"fileDetails": false}),
        )
        .await
        .json_ok();
    assert_eq!(default["fileDetails"], false);
    assert_eq!(default["builtin"], "default");

    // Deleting: not the built-in ones, not a role in use by an account or an invite.
    for builtin in [admin_role, default_role] {
        let r = h
            .delete(&format!("/api/v1/roles/{builtin}"), Some(&admin))
            .await;
        assert_error(&r, StatusCode::CONFLICT, "conflict", "a built-in role");
    }
    let (kid, _) = user(&h, &admin, "kid", json!({"roleId": kids})).await;
    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    let count = roles
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == kids)
        .unwrap()["userCount"]
        .clone();
    assert_eq!(count, 1);
    let in_use = h
        .delete(&format!("/api/v1/roles/{kids}"), Some(&admin))
        .await;
    assert_error(
        &in_use,
        StatusCode::CONFLICT,
        "conflict",
        "a role with an account",
    );
    assert!(
        in_use.json()["message"]
            .as_str()
            .unwrap()
            .contains("still use this role")
    );
    let moved = h
        .patch(
            &format!("/api/v1/users/{kid}"),
            Some(&admin),
            json!({"roleId": default_role}),
        )
        .await;
    assert_eq!(moved.json_ok()["roleId"], default_role);
    let invite = h
        .post("/api/v1/invites", Some(&admin), json!({"roleId": kids}))
        .await
        .json_at(StatusCode::CREATED);
    let in_use = h
        .delete(&format!("/api/v1/roles/{kids}"), Some(&admin))
        .await;
    assert_error(
        &in_use,
        StatusCode::CONFLICT,
        "conflict",
        "a role with an invite",
    );
    let invite_id = invite["invite"]["id"].as_i64().unwrap();
    assert_eq!(
        h.delete(&format!("/api/v1/invites/{invite_id}"), Some(&admin))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.delete(&format!("/api/v1/roles/{kids}"), Some(&admin))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let gone = h
        .delete(&format!("/api/v1/roles/{kids}"), Some(&admin))
        .await;
    assert_error(&gone, StatusCode::NOT_FOUND, "not_found", "already deleted");
}

/// Every route a permission guards, and which one. `GET /events` is checked by
/// `the_live_feed_follows_the_permissions`.
const GUARDED: &[(&str, &str, Permission)] = &[
    ("GET", "/api/v1/users", Permission::ManageUsers),
    ("POST", "/api/v1/users", Permission::ManageUsers),
    ("PATCH", "/api/v1/users/{id}", Permission::ManageUsers),
    ("DELETE", "/api/v1/users/{id}", Permission::ManageUsers),
    (
        "GET",
        "/api/v1/users/{id}/sessions",
        Permission::ManageUsers,
    ),
    (
        "DELETE",
        "/api/v1/users/{id}/sessions",
        Permission::ManageUsers,
    ),
    ("DELETE", "/api/v1/users/{id}/mfa", Permission::ManageUsers),
    ("PUT", "/api/v1/system/logo", Permission::ManageSettings),
    ("DELETE", "/api/v1/system/logo", Permission::ManageSettings),
    (
        "POST",
        "/api/v1/users/{id}/password-reset",
        Permission::ManageUsers,
    ),
    ("GET", "/api/v1/users/{id}/history", Permission::ManageUsers),
    (
        "DELETE",
        "/api/v1/users/{id}/history",
        Permission::ManageUsers,
    ),
    (
        "DELETE",
        "/api/v1/users/{id}/history/{entry}",
        Permission::ManageUsers,
    ),
    (
        "GET",
        "/api/v1/users/{id}/statistics",
        Permission::ManageUsers,
    ),
    (
        "GET",
        "/api/v1/statistics/most-played",
        Permission::ManageUsers,
    ),
    ("GET", "/api/v1/statistics/users", Permission::ManageUsers),
    ("GET", "/api/v1/roles", Permission::ManageUsers),
    ("POST", "/api/v1/roles", Permission::ManageUsers),
    ("PATCH", "/api/v1/roles/{id}", Permission::ManageUsers),
    ("DELETE", "/api/v1/roles/{id}", Permission::ManageUsers),
    ("GET", "/api/v1/invites", Permission::ManageUsers),
    ("POST", "/api/v1/invites", Permission::ManageUsers),
    ("DELETE", "/api/v1/invites/{id}", Permission::ManageUsers),
    ("GET", "/api/v1/playback", Permission::ManageUsers),
    ("POST", "/api/v1/playback/messages", Permission::ManageUsers),
    (
        "POST",
        "/api/v1/playback/{session}/message",
        Permission::ManageUsers,
    ),
    (
        "POST",
        "/api/v1/playback/{session}/stop",
        Permission::ManageUsers,
    ),
    ("POST", "/api/v1/libraries", Permission::ManageLibraries),
    (
        "PATCH",
        "/api/v1/libraries/{id}",
        Permission::ManageLibraries,
    ),
    (
        "DELETE",
        "/api/v1/libraries/{id}",
        Permission::ManageLibraries,
    ),
    (
        "POST",
        "/api/v1/libraries/{id}/scan",
        Permission::ManageLibraries,
    ),
    (
        "POST",
        "/api/v1/libraries/scan",
        Permission::ManageLibraries,
    ),
    (
        "GET",
        "/api/v1/libraries/activity",
        Permission::ManageLibraries,
    ),
    (
        "POST",
        "/api/v1/libraries/index/pause",
        Permission::ManageLibraries,
    ),
    (
        "POST",
        "/api/v1/libraries/index/resume",
        Permission::ManageLibraries,
    ),
    (
        "GET",
        "/api/v1/system/directories",
        Permission::ManageLibraries,
    ),
    (
        "POST",
        "/api/v1/items/{id}/refresh",
        Permission::ManageLibraries,
    ),
    (
        "POST",
        "/api/v1/items/bulk/refresh",
        Permission::ManageLibraries,
    ),
    ("GET", "/api/v1/settings", Permission::ManageSettings),
    (
        "PUT",
        "/api/v1/settings/{section}",
        Permission::ManageSettings,
    ),
    ("GET", "/api/v1/settings/audit", Permission::ManageSettings),
    ("GET", "/api/v1/settings/export", Permission::ManageSettings),
    (
        "POST",
        "/api/v1/settings/import",
        Permission::ManageSettings,
    ),
    ("PUT", "/api/v1/appearance", Permission::ManageSettings),
    ("POST", "/api/v1/themes", Permission::ManageSettings),
    ("PATCH", "/api/v1/themes/{id}", Permission::ManageSettings),
    ("DELETE", "/api/v1/themes/{id}", Permission::ManageSettings),
    ("POST", "/api/v1/system/restart", Permission::ManageSettings),
    ("GET", "/api/v1/system/logs", Permission::ManageSettings),
    ("GET", "/api/v1/system/metrics", Permission::ManageSettings),
    ("GET", "/api/v1/system/problems", Permission::ManageSettings),
    (
        "GET",
        "/api/v1/system/transcoding",
        Permission::ManageSettings,
    ),
    (
        "POST",
        "/api/v1/system/email/test",
        Permission::ManageSettings,
    ),
    ("GET", "/api/v1/plugins", Permission::ManagePlugins),
    ("POST", "/api/v1/plugins", Permission::ManagePlugins),
    ("POST", "/api/v1/plugins/rescan", Permission::ManagePlugins),
    ("GET", "/api/v1/plugins/{id}", Permission::ManagePlugins),
    ("DELETE", "/api/v1/plugins/{id}", Permission::ManagePlugins),
    (
        "POST",
        "/api/v1/plugins/{id}/enable",
        Permission::ManagePlugins,
    ),
    (
        "POST",
        "/api/v1/plugins/{id}/disable",
        Permission::ManagePlugins,
    ),
    (
        "POST",
        "/api/v1/plugins/{id}/tasks/{task}",
        Permission::ManagePlugins,
    ),
    (
        "GET",
        "/api/v1/plugins/{id}/settings",
        Permission::ManagePlugins,
    ),
    (
        "PUT",
        "/api/v1/plugins/{id}/settings",
        Permission::ManagePlugins,
    ),
    (
        "GET",
        "/api/v1/notifications/destinations",
        Permission::ManageSettings,
    ),
    (
        "POST",
        "/api/v1/notifications/destinations",
        Permission::ManageSettings,
    ),
    (
        "PATCH",
        "/api/v1/notifications/destinations/{id}",
        Permission::ManageSettings,
    ),
    (
        "DELETE",
        "/api/v1/notifications/destinations/{id}",
        Permission::ManageSettings,
    ),
    (
        "POST",
        "/api/v1/notifications/destinations/{id}/test",
        Permission::ManageSettings,
    ),
    (
        "GET",
        "/api/v1/notifications/options",
        Permission::ManageSettings,
    ),
];

/// The permission a refusal names (`... it needs the `manage_x` permission`), if the
/// response is one. A refusal over a settings area counts as `manage_settings`, which stands
/// for all of them: `settings_areas.rs` walks each route's own area.
fn refused_for(r: &crate::common::Resp) -> Option<Permission> {
    if r.status != StatusCode::FORBIDDEN {
        return None;
    }
    let body = r.json();
    let message = body["message"].as_str()?;
    if message.ends_with("settings area") {
        return Some(Permission::ManageSettings);
    }
    let name = message.split_once("needs the `")?.1.split_once('`')?.0;
    Some(name.parse().unwrap_or_else(|e| panic!("{message}: {e}")))
}

/// A user with one permission gets past exactly that permission's routes; a user with none
/// gets past none. The table above is the whole list: the contract has no other guarded route.
#[tokio::test]
async fn each_permission_opens_exactly_its_routes() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, nobody) = user(&h, &admin, "nobody", json!({})).await;
    let mut holders = Vec::new();
    for permission in Permission::ALL {
        let id = role(
            &h,
            &admin,
            json!({"name": format!("only {permission}"), "permissions": [permission]}),
        )
        .await;
        let (_, token) = user(
            &h,
            &admin,
            &format!("u_{permission}"),
            json!({"roleId": id}),
        )
        .await;
        let me = h.get("/api/v1/auth/me", Some(&token)).await.json_ok();
        assert_eq!(me["permissions"], json!([permission]));
        assert_eq!(
            me["role"], "user",
            "only the built-in Admin role reads as admin"
        );
        holders.push((*permission, token));
    }

    // Any value does for a path parameter: who's asking is checked first.
    let uri_of = |path: &str| -> String {
        path.split('/')
            .skip(1)
            .map(|part| {
                if part.starts_with('{') {
                    "/1".to_owned()
                } else {
                    format!("/{part}")
                }
            })
            .collect()
    };

    // What the contract's routes answer someone with no permission.
    let doc = serde_json::to_value(truckbed_api::openapi()).unwrap();
    let mut guarded = Vec::new();
    for (path, operations) in doc["paths"].as_object().unwrap() {
        // An endless stream, and the one call that would end the asker's own sign-in.
        if path == "/api/v1/events" || path == "/api/v1/auth/logout" {
            continue;
        }
        for method in operations.as_object().unwrap().keys() {
            let method = Method::from_bytes(method.to_uppercase().as_bytes()).unwrap();
            let r = h
                .send(method.clone(), &uri_of(path), Some(&nobody), None, &[])
                .await;
            if let Some(permission) = refused_for(&r) {
                guarded.push((method.to_string(), path.clone(), permission));
            }
        }
    }
    let mut expected: Vec<(String, String, Permission)> = GUARDED
        .iter()
        .map(|(m, p, permission)| ((*m).to_owned(), (*p).to_owned(), *permission))
        .collect();
    let key = |row: &(String, String, Permission)| (row.1.clone(), row.0.clone());
    expected.sort_by_key(key);
    guarded.sort_by_key(key);
    assert_eq!(guarded, expected, "the routes a permission guards");

    for (held, token) in &holders {
        for (method, path, needed) in GUARDED {
            let method = Method::from_bytes(method.as_bytes()).unwrap();
            let r = h
                .send(method.clone(), &uri_of(path), Some(token), None, &[])
                .await;
            let refused = refused_for(&r);
            if held == needed {
                assert_eq!(
                    refused,
                    None,
                    "{held} holder, {method} {path}: {}",
                    r.text()
                );
            } else {
                assert_eq!(
                    refused,
                    Some(*needed),
                    "{held} holder, {method} {path}: {}",
                    r.text()
                );
            }
        }
    }

    // What isn't a route of its own: server paths, and other people's playbacks.
    let lib = library(&h, &admin, "Films").await;
    for (held, token) in &holders {
        let libs = h.get("/api/v1/libraries", Some(token)).await.json_ok();
        let shows_paths = libs[0].get("paths").is_some();
        assert_eq!(
            shows_paths,
            *held == Permission::ManageLibraries,
            "{held}: {libs}"
        );
        let one = h
            .get(&format!("/api/v1/libraries/{lib}"), Some(token))
            .await
            .json_ok();
        assert_eq!(
            one.get("paths").is_some(),
            *held == Permission::ManageLibraries,
            "{held}"
        );
    }
}

#[tokio::test]
async fn the_live_feed_follows_the_permissions() {
    use truckbed_events::Event;
    use truckbed_events::logs::LogLevel;

    let h = Harness::new().await;
    let admin = h.admin().await;
    let lib = library(&h, &admin, "Films").await;
    let hidden = library(&h, &admin, "Hidden").await;
    let mut tokens = std::collections::HashMap::new();
    for permission in Permission::ALL {
        // Roles limited to one library, where the permission allows it.
        let mut body = json!({"name": format!("only {permission}"), "permissions": [permission]});
        if *permission != Permission::ManageLibraries {
            body["allLibraries"] = json!(false);
            body["libraryIds"] = json!([lib]);
        }
        let id = role(&h, &admin, body).await;
        let name = format!("u_{permission}");
        tokens.insert(
            *permission,
            user(&h, &admin, &name, json!({"roleId": id})).await,
        );
    }
    let plain = user(
        &h,
        &admin,
        "plain",
        json!({"allLibraries": false, "libraryIds": [lib]}),
    )
    .await;

    let last = json!({"type": "library_updated", "libraryId": lib});
    let own = |id: i64| json!({"type": "item_played", "userId": id, "itemId": 906, "played": true});
    // A log line and one of every kind of event, ending with one that everybody who sees
    // `lib` gets: what arrived before it is everything the stream lets through.
    let burst = |own: i64| {
        h.state
            .logs
            .push(1, LogLevel::Warn, "test".into(), "a log line".into());
        for event in [
            Event::UserCreated { user_id: 900 },
            Event::UserUpdated { user_id: 901 },
            Event::ItemPlayed {
                user_id: 902,
                item_id: 1,
                played: true,
            },
            Event::RoleCreated { role_id: 903 },
            Event::LibraryScanStarted { library_id: lib },
            Event::ItemUpdated { item_id: 904 },
            Event::MetadataRefreshed { item_id: 905 },
            Event::LibraryUpdated { library_id: hidden },
            Event::ItemPlayed {
                user_id: own,
                item_id: 906,
                played: true,
            },
            Event::LibraryUpdated { library_id: lib },
        ] {
            h.state.bus.publish(event);
        }
    };
    let has = |seen: &[(String, Value)], kind: &str| seen.iter().any(|(k, _)| k == kind);
    let ended = |seen: &[(String, Value)]| seen.iter().any(|(_, data)| *data == last);
    let of_kind = |seen: &[(String, Value)], kind: &str| -> Vec<Value> {
        seen.iter()
            .filter(|(k, _)| k == kind)
            .map(|(_, d)| d.clone())
            .collect()
    };
    let kinds = |seen: &[(String, Value)]| -> std::collections::BTreeSet<String> {
        seen.iter().map(|(k, _)| k.clone()).collect()
    };
    let set = |names: &[&str]| {
        names
            .iter()
            .map(|n| (*n).to_owned())
            .collect::<std::collections::BTreeSet<_>>()
    };

    // manage_users: every account, role and playback, and the `sessions` message.
    let (id, token) = &tokens[&Permission::ManageUsers];
    let mut body = open_events(&h, token, "?logs=true").await;
    burst(*id);
    let seen = read_until(&mut body, |s| ended(s) && has(s, "sessions")).await;
    assert_eq!(
        of_kind(&seen, "server"),
        [
            json!({"type": "user_created", "userId": 900}),
            json!({"type": "user_updated", "userId": 901}),
            json!({"type": "item_played", "userId": 902, "itemId": 1, "played": true}),
            json!({"type": "role_created", "roleId": 903}),
            own(*id),
            last.clone(),
        ]
    );
    assert_eq!(of_kind(&seen, "sessions"), [json!([])]);
    assert_eq!(
        kinds(&seen),
        set(&["server", "sessions"]),
        "no activity, no log lines"
    );

    // manage_libraries: what the library workers do, in every library, and `activity`.
    let (id, token) = &tokens[&Permission::ManageLibraries];
    let mut body = open_events(&h, token, "?logs=true").await;
    burst(*id);
    let seen = read_until(&mut body, |s| ended(s) && has(s, "activity")).await;
    assert_eq!(
        of_kind(&seen, "server"),
        [
            json!({"type": "library_scan_started", "libraryId": lib}),
            json!({"type": "item_updated", "itemId": 904}),
            json!({"type": "metadata_refreshed", "itemId": 905}),
            json!({"type": "library_updated", "libraryId": hidden}),
            own(*id),
            last.clone(),
        ]
    );
    assert!(
        of_kind(&seen, "activity")[0].get("queued").is_some(),
        "{seen:?}"
    );
    assert_eq!(
        kinds(&seen),
        set(&["activity", "server"]),
        "no sessions, no log lines"
    );

    // manage_settings: log lines (asked for with `?logs=true`), nothing of other people's.
    let (id, token) = &tokens[&Permission::ManageSettings];
    let mut body = open_events(&h, token, "?logs=true").await;
    burst(*id);
    let seen = read_until(&mut body, |s| ended(s) && has(s, "log")).await;
    assert_eq!(of_kind(&seen, "server"), [own(*id), last.clone()]);
    assert_eq!(of_kind(&seen, "log")[0]["message"], "a log line");
    assert_eq!(kinds(&seen), set(&["log", "server"]));

    // manage_plugins, and no permission at all: their own and their libraries' events.
    for (id, token) in [&tokens[&Permission::ManagePlugins], &plain] {
        let mut body = open_events(&h, token, "?logs=true").await;
        burst(*id);
        let seen = read_until(&mut body, ended).await;
        assert_eq!(of_kind(&seen, "server"), [own(*id), last.clone()]);
        assert_eq!(kinds(&seen), set(&["server"]));
    }
}

/// An open stream ends when its user's role changes what they may see, so the client
/// reconnects into the new view; a change that doesn't (a new name) arrives as an event.
#[tokio::test]
async fn a_role_edit_ends_its_members_event_streams() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let lib = library(&h, &admin, "Films").await;
    let viewers = role(&h, &admin, json!({"name": "Viewers"})).await;
    let others = role(&h, &admin, json!({"name": "Others"})).await;
    let (_, token) = user(&h, &admin, "vera", json!({"roleId": viewers})).await;
    let patch_role = async |id: i64, body: Value| {
        let r = h
            .patch(&format!("/api/v1/roles/{id}"), Some(&admin), body)
            .await;
        r.json_ok()
    };

    for change in [
        json!({"fileDetails": false}),
        json!({"permissions": ["manage_plugins"]}),
        json!({"allLibraries": false, "libraryIds": []}),
        json!({"libraryIds": [lib]}),
        json!({"playlists": false}),
    ] {
        let mut body = open_events(&h, &token, "").await;
        // Another role changing, and this one's name, leave the stream open; the member is
        // told about their own role.
        patch_role(others, json!({"fileDetails": false})).await;
        patch_role(others, json!({"fileDetails": true})).await;
        patch_role(viewers, json!({"name": format!("Viewers {change}")})).await;
        let seen = read_until(&mut body, |s| !s.is_empty()).await;
        assert_eq!(
            seen,
            [(
                "server".to_owned(),
                json!({"type": "role_updated", "roleId": viewers})
            )]
        );
        patch_role(viewers, change.clone()).await;
        let end = next_frame(&mut body).await;
        assert_eq!(end, None, "the stream ends after {change}");
        // The sign-in still stands: a new stream opens.
        let me = h.get("/api/v1/auth/me", Some(&token)).await.json_ok();
        assert!(
            me["roleName"].as_str().unwrap().starts_with("Viewers "),
            "{me}"
        );
    }
    let me = h.get("/api/v1/auth/me", Some(&token)).await.json_ok();
    assert_eq!(me["fileDetails"], false);
    assert_eq!(me["permissions"], json!(["manage_plugins"]));
    assert_eq!(me["allLibraries"], false);
    assert_eq!(me["libraryIds"], json!([lib]));
    assert_eq!(me["playlists"], false);

    // Moving the user to another role ends it too.
    let mut body = open_events(&h, &token, "").await;
    let id = me["id"].as_i64().unwrap();
    let moved = h
        .patch(
            &format!("/api/v1/users/{id}"),
            Some(&admin),
            json!({"roleId": others}),
        )
        .await;
    assert_eq!(moved.json_ok()["roleId"], others);
    assert_eq!(
        next_frame(&mut body).await,
        None,
        "the stream ends after a move"
    );
}

/// Nobody hands out, or reaches, more than they hold themselves.
#[tokio::test]
async fn nobody_reaches_past_their_own_permissions() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (admin_role, default_role) = builtin_roles(&h, &admin).await;
    let helpers = role(
        &h,
        &admin,
        json!({"name": "Helpers", "permissions": ["manage_users"]}),
    )
    .await;
    let ops = role(
        &h,
        &admin,
        json!({"name": "Ops", "permissions": ["manage_settings"]}),
    )
    .await;
    let (helper_id, helper) = user(&h, &admin, "helper", json!({"roleId": helpers})).await;
    let (op_id, op) = user(&h, &admin, "op", json!({"roleId": ops})).await;
    let (plain_id, _) = user(&h, &admin, "plain", json!({})).await;
    let forbidden = |r: &crate::common::Resp, what: &str| {
        assert_error(r, StatusCode::FORBIDDEN, "forbidden", what);
        assert!(
            r.json()["message"]
                .as_str()
                .unwrap()
                .contains("your own role doesn't have"),
            "{what}: {}",
            r.text()
        );
    };

    // (a) Roles: none with a permission the helper lacks, by creating or by editing; and no
    // touching a role that has one.
    let r = h
        .post(
            "/api/v1/roles",
            Some(&helper),
            json!({"name": "Mine", "permissions": ["manage_users", "manage_plugins"]}),
        )
        .await;
    forbidden(&r, "creating a role beyond the helper");
    let mine = role(
        &h,
        &helper,
        json!({"name": "Mine", "permissions": ["manage_users"]}),
    )
    .await;
    let r = h
        .patch(
            &format!("/api/v1/roles/{mine}"),
            Some(&helper),
            json!({"permissions": ["manage_users", "manage_settings"]}),
        )
        .await;
    forbidden(&r, "raising a role beyond the helper");
    let r = h
        .patch(
            &format!("/api/v1/roles/{helpers}"),
            Some(&helper),
            json!({"permissions": ["manage_users", "manage_libraries"]}),
        )
        .await;
    forbidden(&r, "raising the helper's own role");
    for (target, what) in [(ops, "the Ops role"), (admin_role, "the Admin role")] {
        let r = h
            .patch(
                &format!("/api/v1/roles/{target}"),
                Some(&helper),
                json!({"name": "Renamed"}),
            )
            .await;
        forbidden(&r, &format!("renaming {what}"));
        let r = h
            .patch(
                &format!("/api/v1/roles/{target}"),
                Some(&helper),
                json!({"permissions": []}),
            )
            .await;
        forbidden(&r, &format!("reducing {what}"));
    }
    let r = h
        .delete(&format!("/api/v1/roles/{ops}"), Some(&helper))
        .await;
    forbidden(&r, "deleting the Ops role");
    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    let stored = |id: i64| {
        roles
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(stored(ops)["permissions"], json!(["manage_settings"]));
    assert_eq!(stored(ops)["name"], "Ops");
    assert_eq!(stored(mine)["permissions"], json!(["manage_users"]));
    assert_eq!(stored(helpers)["permissions"], json!(["manage_users"]));

    // (b) Accounts and invites: only into roles within the helper's permissions.
    for (body, what) in [
        (json!({"roleId": ops}), "the Ops role"),
        (json!({"roleId": admin_role}), "the Admin role"),
        (json!({"role": "admin"}), "the older `role: admin`"),
    ] {
        let mut new = json!({"username": "sneak", "password": PASSWORD});
        new.as_object_mut()
            .unwrap()
            .extend(body.as_object().unwrap().clone());
        let r = h.post("/api/v1/users", Some(&helper), new).await;
        forbidden(&r, &format!("creating an account in {what}"));
        let r = h
            .patch(
                &format!("/api/v1/users/{plain_id}"),
                Some(&helper),
                body.clone(),
            )
            .await;
        forbidden(&r, &format!("moving an account to {what}"));
    }
    for target in [ops, admin_role] {
        let r = h
            .post("/api/v1/invites", Some(&helper), json!({"roleId": target}))
            .await;
        forbidden(&r, "an invite beyond the helper");
    }
    assert_eq!(
        h.login("sneak", PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.get("/api/v1/invites", Some(&admin)).await.json_ok(),
        json!([])
    );
    // Within them it works.
    let moved = h
        .patch(
            &format!("/api/v1/users/{plain_id}"),
            Some(&helper),
            json!({"roleId": mine}),
        )
        .await;
    assert_eq!(moved.json_ok()["permissions"], json!(["manage_users"]));
    let invited = h
        .post("/api/v1/invites", Some(&helper), json!({"roleId": mine}))
        .await;
    assert_eq!(
        invited.json_at(StatusCode::CREATED)["invite"]["roleName"],
        "Mine"
    );

    // (c) Accounts whose role has more than the helper's: hands off.
    for (target, what) in [(op_id, "the op"), (1, "the admin")] {
        let uri = format!("/api/v1/users/{target}");
        for body in [
            json!({"displayName": "Renamed"}),
            json!({"password": "another password 1"}),
            json!({"disabled": true}),
            json!({"roleId": default_role}),
            json!({"role": "user"}),
            json!({"allLibraries": false, "libraryIds": []}),
            json!({"email": "helper@example.com"}),
        ] {
            let r = h.patch(&uri, Some(&helper), body.clone()).await;
            forbidden(&r, &format!("{what}: {body}"));
        }
        forbidden(
            &h.delete(&uri, Some(&helper)).await,
            &format!("deleting {what}"),
        );
        forbidden(
            &h.delete(&format!("{uri}/sessions"), Some(&helper)).await,
            &format!("signing {what} out"),
        );
        forbidden(
            &h.delete(&format!("{uri}/mfa"), Some(&helper)).await,
            &format!("resetting two-step sign-in of {what}"),
        );
    }
    // Nothing happened to them: both still sign in with their passwords, and the op's
    // session still works.
    assert_eq!(h.login("op", PASSWORD).await.status, StatusCode::OK);
    assert_eq!(
        h.login("admin", ADMIN_PASSWORD).await.status,
        StatusCode::OK
    );
    let me = h.get("/api/v1/auth/me", Some(&op)).await.json_ok();
    assert_eq!(me["displayName"], "op");
    assert_eq!(me["roleId"], ops);
    assert_eq!(me["email"], Value::Null);

    // (d) Nobody changes their own role, not even to a lesser one.
    for body in [json!({"roleId": default_role}), json!({"roleId": mine})] {
        let r = h
            .patch(&format!("/api/v1/users/{helper_id}"), Some(&helper), body)
            .await;
        assert_error(
            &r,
            StatusCode::FORBIDDEN,
            "forbidden",
            "the helper's own role",
        );
        assert_eq!(r.json()["message"], "you can't change your own role");
    }
    // Sending their own role back is no change.
    let same = h
        .patch(
            &format!("/api/v1/users/{helper_id}"),
            Some(&helper),
            json!({"roleId": helpers, "displayName": "Helper"}),
        )
        .await;
    assert_eq!(same.json_ok()["displayName"], "Helper");

    // Members of the built-in Admin role can do all of it.
    let all = role(
        &h,
        &admin,
        json!({"name": "Everything", "permissions": ["manage_users", "manage_libraries", "manage_settings", "manage_plugins"]}),
    )
    .await;
    assert_eq!(
        h.patch(
            &format!("/api/v1/roles/{ops}"),
            Some(&admin),
            json!({"permissions": []})
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        h.patch(
            &format!("/api/v1/users/{op_id}"),
            Some(&admin),
            json!({"roleId": all, "disabled": true})
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        h.delete(&format!("/api/v1/users/{op_id}/mfa"), Some(&admin))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.delete(&format!("/api/v1/users/{op_id}"), Some(&admin))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn the_last_enabled_admin_stays() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (admin_role, default_role) = builtin_roles(&h, &admin).await;
    let last = |r: &crate::common::Resp, what: &str| {
        assert_error(r, StatusCode::CONFLICT, "conflict", what);
        assert_eq!(r.json()["message"], "can't remove the last admin", "{what}");
    };

    for body in [json!({"role": "user"}), json!({"roleId": default_role})] {
        let r = h.patch("/api/v1/users/1", Some(&admin), body.clone()).await;
        last(&r, &body.to_string());
    }
    let r = h
        .patch("/api/v1/users/1", Some(&admin), json!({"disabled": true}))
        .await;
    assert_error(&r, StatusCode::CONFLICT, "conflict", "disabling yourself");
    let r = h.delete("/api/v1/users/1", Some(&admin)).await;
    assert_error(&r, StatusCode::CONFLICT, "conflict", "deleting yourself");

    // A second admin who is disabled doesn't count.
    let (grace_id, grace) = user(&h, &admin, "grace", json!({"roleId": admin_role})).await;
    let grace_uri = format!("/api/v1/users/{grace_id}");
    assert_eq!(
        h.patch(&grace_uri, Some(&admin), json!({"disabled": true}))
            .await
            .status,
        StatusCode::OK
    );
    let r = h
        .patch("/api/v1/users/1", Some(&admin), json!({"role": "user"}))
        .await;
    last(&r, "demoting the only enabled admin");
    assert_eq!(
        h.patch(&grace_uri, Some(&admin), json!({"disabled": false}))
            .await
            .status,
        StatusCode::OK
    );
    let grace = {
        // Disabling signed her out.
        assert_eq!(
            h.get("/api/v1/auth/me", Some(&grace)).await.status,
            StatusCode::UNAUTHORIZED
        );
        h.login("grace", PASSWORD).await.json_ok()["token"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    // Two admins taking each other out at the same moment: one of them stays.
    let (a, b) = tokio::join!(
        h.patch(&grace_uri, Some(&admin), json!({"role": "user"})),
        h.patch("/api/v1/users/1", Some(&grace), json!({"role": "user"})),
    );
    let users = sqlx_admins(&h).await;
    assert_eq!(
        users, 1,
        "exactly one admin is left: {} and {}",
        a.status, b.status
    );
    assert!(
        [a.status, b.status].contains(&StatusCode::OK),
        "one of the two went through: {} / {}",
        a.text(),
        b.text()
    );
}

/// Enabled accounts in the built-in Admin role.
async fn sqlx_admins(h: &Harness) -> i64 {
    truckbed_db::sqlx::query_scalar(
        "SELECT COUNT(*) FROM users JOIN roles r ON r.id = users.role_id
         WHERE r.builtin = 'admin' AND users.disabled = 0",
    )
    .fetch_one(h.state.db.pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn libraries_come_from_the_role_and_the_users_mode() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let a = library(&h, &admin, "A").await;
    let b = library(&h, &admin, "B").await;
    let c = library(&h, &admin, "C").await;
    let (admin_role, _) = builtin_roles(&h, &admin).await;
    let kids = role(
        &h,
        &admin,
        json!({"name": "Kids", "allLibraries": false, "libraryIds": [a]}),
    )
    .await;

    // The role's libraries.
    let (id, token) = user(&h, &admin, "kid", json!({"roleId": kids})).await;
    let uri = format!("/api/v1/users/{id}");
    let me = h.get("/api/v1/auth/me", Some(&token)).await.json_ok();
    assert_eq!(me["libraryAccess"], "role");
    assert_eq!(me["allLibraries"], false);
    assert_eq!(me["libraryIds"], json!([a]));
    assert_eq!(me["ownLibraryIds"], json!([]));
    assert_eq!(visible_libraries(&h, &token).await, [a]);
    assert_eq!(
        h.get(&format!("/api/v1/libraries/{b}"), Some(&token))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // The role's plus the user's own.
    let plus = h
        .patch(
            &uri,
            Some(&admin),
            json!({"libraryAccess": "role_plus", "libraryIds": [b]}),
        )
        .await
        .json_ok();
    assert_eq!(plus["libraryAccess"], "role_plus");
    assert_eq!(plus["libraryIds"], json!([a, b]));
    assert_eq!(plus["ownLibraryIds"], json!([b]));
    assert_eq!(visible_libraries(&h, &token).await, [a, b]);

    // Only the user's own; the list stays when only the mode is sent.
    let own = h
        .patch(&uri, Some(&admin), json!({"libraryAccess": "own"}))
        .await
        .json_ok();
    assert_eq!(own["libraryIds"], json!([b]));
    assert_eq!(visible_libraries(&h, &token).await, [b]);

    // The role's list changes: users on it follow, users on their own list don't.
    let (_, other) = user(&h, &admin, "kid2", json!({"roleId": kids})).await;
    let changed = h
        .patch(
            &format!("/api/v1/roles/{kids}"),
            Some(&admin),
            json!({"libraryIds": [a, c]}),
        )
        .await;
    assert_eq!(changed.json_ok()["libraryIds"], json!([a, c]));
    assert_eq!(visible_libraries(&h, &other).await, [a, c]);
    assert_eq!(visible_libraries(&h, &token).await, [b]);
    let back = h
        .patch(&uri, Some(&admin), json!({"libraryAccess": "role_plus"}))
        .await
        .json_ok();
    assert_eq!(back["libraryIds"], json!([a, b, c]));
    // ...and every library once the role says so.
    let all = h
        .patch(
            &format!("/api/v1/roles/{kids}"),
            Some(&admin),
            json!({"allLibraries": true}),
        )
        .await;
    assert_eq!(all.status, StatusCode::OK);
    let me = h.get("/api/v1/auth/me", Some(&token)).await.json_ok();
    assert_eq!(me["allLibraries"], true);
    assert_eq!(me["libraryIds"], json!([]));
    assert_eq!(me["ownLibraryIds"], json!([b]));
    assert_eq!(visible_libraries(&h, &token).await, [a, b, c]);

    // Refused: a library that doesn't exist, a role that doesn't, and a list of their own
    // for accounts whose role sees everything.
    for (body, what) in [
        (
            json!({"libraryAccess": "own", "libraryIds": [a, 9999]}),
            "an unknown library",
        ),
        (json!({"roleId": 9999}), "an unknown role"),
    ] {
        let r = h.patch(&uri, Some(&admin), body).await;
        assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", what);
    }
    let librarians = role(
        &h,
        &admin,
        json!({"name": "Librarians", "permissions": ["manage_libraries"]}),
    )
    .await;
    for target in [admin_role, librarians] {
        for mode in ["own", "role_plus"] {
            let r = h
                .post(
                    "/api/v1/users",
                    Some(&admin),
                    json!({"username": "full", "password": PASSWORD, "roleId": target, "libraryAccess": mode, "libraryIds": [a]}),
                )
                .await;
            assert_error(
                &r,
                StatusCode::BAD_REQUEST,
                "bad_request",
                "a list for a full-access role",
            );
            let r = h
                .post(
                    "/api/v1/invites",
                    Some(&admin),
                    json!({"roleId": target, "libraryAccess": mode}),
                )
                .await;
            assert_error(
                &r,
                StatusCode::BAD_REQUEST,
                "bad_request",
                "an invite list for a full-access role",
            );
        }
    }
    let r = h
        .patch(
            "/api/v1/users/1",
            Some(&admin),
            json!({"libraryAccess": "own", "libraryIds": [a]}),
        )
        .await;
    assert_error(
        &r,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "a list for an admin",
    );
    // Moved into such a role, the account sees everything and its mode is the role's.
    let moved = h
        .patch(&uri, Some(&admin), json!({"roleId": librarians}))
        .await
        .json_ok();
    assert_eq!(moved["libraryAccess"], "role");
    assert_eq!(moved["allLibraries"], true);
    assert_eq!(moved["permissions"], json!(["manage_libraries"]));
}

/// Clients from before configurable roles send `role`, `allLibraries` and `libraryIds`.
#[tokio::test]
async fn the_older_request_fields_still_work() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let a = library(&h, &admin, "A").await;
    let b = library(&h, &admin, "B").await;
    let (admin_role, default_role) = builtin_roles(&h, &admin).await;
    let create = async |body: Value| {
        let r = h.post("/api/v1/users", Some(&admin), body).await;
        r.json_at(StatusCode::CREATED)
    };

    // Creating.
    let boss = create(json!({"username": "boss", "password": PASSWORD, "role": "admin", "allLibraries": false, "libraryIds": [a]})).await;
    assert_eq!(
        (boss["role"].clone(), boss["roleId"].clone()),
        (json!("admin"), json!(admin_role))
    );
    assert_eq!(
        boss["allLibraries"], true,
        "an admin sees everything, whatever the flag said"
    );
    assert_eq!(boss["libraryAccess"], "role");
    let open = create(
        json!({"username": "open", "password": PASSWORD, "role": "user", "allLibraries": true}),
    )
    .await;
    assert_eq!(
        (open["role"].clone(), open["roleId"].clone()),
        (json!("user"), json!(default_role))
    );
    assert_eq!(
        (open["libraryAccess"].clone(), open["allLibraries"].clone()),
        (json!("role"), json!(true))
    );
    let bare = create(json!({"username": "bare", "password": PASSWORD})).await;
    assert_eq!(
        (bare["roleId"].clone(), bare["libraryAccess"].clone()),
        (json!(default_role), json!("role"))
    );
    let listed = create(json!({"username": "listed", "password": PASSWORD, "allLibraries": false, "libraryIds": [a]})).await;
    assert_eq!(listed["libraryAccess"], "own");
    assert_eq!(listed["allLibraries"], false);
    assert_eq!(listed["libraryIds"], json!([a]));
    assert_eq!(listed["ownLibraryIds"], json!([a]));
    let listed_uri = format!("/api/v1/users/{}", listed["id"]);

    // The new fields win when both are sent.
    let kids = role(
        &h,
        &admin,
        json!({"name": "Kids", "allLibraries": false, "libraryIds": [a]}),
    )
    .await;
    let both = create(
        json!({"username": "both", "password": PASSWORD, "roleId": kids, "role": "admin",
        "libraryAccess": "role_plus", "allLibraries": true, "libraryIds": [b]}),
    )
    .await;
    assert_eq!(
        (both["role"].clone(), both["roleId"].clone()),
        (json!("user"), json!(kids))
    );
    assert_eq!(both["libraryAccess"], "role_plus");
    assert_eq!(both["libraryIds"], json!([a, b]));
    let both_uri = format!("/api/v1/users/{}", both["id"]);

    // Updating. A client that sends the account back as it read it changes nothing: not
    // the custom role, not the mode, not the user's own list.
    let echo = |user: &Value| json!({"displayName": "Edited", "role": user["role"], "allLibraries": user["allLibraries"], "libraryIds": user["libraryIds"]});
    let edited = h
        .patch(&both_uri, Some(&admin), echo(&both))
        .await
        .json_ok();
    assert_eq!(edited["displayName"], "Edited");
    for field in [
        "roleId",
        "libraryAccess",
        "libraryIds",
        "ownLibraryIds",
        "allLibraries",
    ] {
        assert_eq!(edited[field], both[field], "{field} after an echo");
    }
    let edited = h
        .patch(&listed_uri, Some(&admin), echo(&listed))
        .await
        .json_ok();
    assert_eq!(
        (
            edited["libraryAccess"].clone(),
            edited["libraryIds"].clone()
        ),
        (json!("own"), json!([a]))
    );
    let edited = h
        .patch(
            "/api/v1/users/1",
            Some(&admin),
            json!({"role": "admin", "allLibraries": true, "libraryIds": []}),
        )
        .await
        .json_ok();
    assert_eq!(edited["roleId"], admin_role);

    // A different list, then every library, then a list again.
    let edited = h
        .patch(
            &listed_uri,
            Some(&admin),
            json!({"allLibraries": false, "libraryIds": [b]}),
        )
        .await
        .json_ok();
    assert_eq!(
        (
            edited["libraryAccess"].clone(),
            edited["libraryIds"].clone()
        ),
        (json!("own"), json!([b]))
    );
    let edited = h
        .patch(&listed_uri, Some(&admin), json!({"libraryIds": [a, b]}))
        .await
        .json_ok();
    assert_eq!(
        (
            edited["libraryAccess"].clone(),
            edited["libraryIds"].clone()
        ),
        (json!("own"), json!([a, b]))
    );
    let edited = h
        .patch(
            &listed_uri,
            Some(&admin),
            json!({"allLibraries": true, "libraryIds": []}),
        )
        .await
        .json_ok();
    assert_eq!(
        (
            edited["libraryAccess"].clone(),
            edited["allLibraries"].clone()
        ),
        (json!("role"), json!(true))
    );
    let edited = h
        .patch(&listed_uri, Some(&admin), json!({"allLibraries": false}))
        .await
        .json_ok();
    assert_eq!(
        (
            edited["libraryAccess"].clone(),
            edited["libraryIds"].clone()
        ),
        (json!("own"), json!([a, b]))
    );
    // A role-listed account given a list of its own leaves the role's list behind.
    let edited = h
        .patch(
            &both_uri,
            Some(&admin),
            json!({"allLibraries": false, "libraryIds": [b]}),
        )
        .await
        .json_ok();
    assert_eq!(
        (
            edited["libraryAccess"].clone(),
            edited["libraryIds"].clone()
        ),
        (json!("own"), json!([b]))
    );
    assert_eq!(edited["roleId"], kids, "the role stays");

    // `role` moves between the Admin role and the default role, and only when it differs.
    let promoted = h
        .patch(&both_uri, Some(&admin), json!({"role": "admin"}))
        .await
        .json_ok();
    assert_eq!(
        (promoted["role"].clone(), promoted["roleId"].clone()),
        (json!("admin"), json!(admin_role))
    );
    assert_eq!(
        (
            promoted["libraryAccess"].clone(),
            promoted["allLibraries"].clone()
        ),
        (json!("role"), json!(true))
    );
    let demoted = h
        .patch(
            &both_uri,
            Some(&admin),
            json!({"role": "user", "allLibraries": false, "libraryIds": [a]}),
        )
        .await
        .json_ok();
    assert_eq!(
        (demoted["role"].clone(), demoted["roleId"].clone()),
        (json!("user"), json!(default_role))
    );
    assert_eq!(
        (
            demoted["libraryAccess"].clone(),
            demoted["libraryIds"].clone()
        ),
        (json!("own"), json!([a]))
    );
    let new_wins = h
        .patch(
            &both_uri,
            Some(&admin),
            json!({"roleId": kids, "role": "admin", "libraryAccess": "role", "allLibraries": true}),
        )
        .await
        .json_ok();
    assert_eq!(
        (
            new_wins["roleId"].clone(),
            new_wins["libraryAccess"].clone()
        ),
        (json!(kids), json!("role"))
    );
    assert_eq!(new_wins["libraryIds"], json!([a]));

    // Invites.
    let invite = async |body: Value| {
        let r = h.post("/api/v1/invites", Some(&admin), body).await;
        r.json_at(StatusCode::CREATED)["invite"].clone()
    };
    let old = invite(json!({"allLibraries": false, "libraryIds": [b]})).await;
    assert_eq!(
        (old["roleId"].clone(), old["libraryAccess"].clone()),
        (json!(default_role), json!("own"))
    );
    assert_eq!(
        (old["allLibraries"].clone(), old["libraryIds"].clone()),
        (json!(false), json!([b]))
    );
    let old = invite(json!({})).await;
    assert_eq!(
        (old["libraryAccess"].clone(), old["allLibraries"].clone()),
        (json!("role"), json!(true))
    );
    let new = invite(json!({"roleId": kids, "libraryAccess": "role_plus", "allLibraries": true, "libraryIds": [b]})).await;
    assert_eq!(new["roleName"], "Kids");
    assert_eq!(new["libraryAccess"], "role_plus");
    assert_eq!(new["ownLibraryIds"], json!([b]));
    assert_eq!(
        (new["allLibraries"].clone(), new["libraryIds"].clone()),
        (json!(false), json!([a, b]))
    );
    let unknown = h
        .post("/api/v1/invites", Some(&admin), json!({"roleId": 9999}))
        .await;
    assert_error(
        &unknown,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "an invite into no role",
    );
    let unknown = h
        .post(
            "/api/v1/invites",
            Some(&admin),
            json!({"allLibraries": false, "libraryIds": [9999]}),
        )
        .await;
    assert_error(
        &unknown,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "an invite to no library",
    );
}

/// Setup makes an admin; sign-up gives the default role, or what the invite says.
#[tokio::test]
async fn setup_and_sign_up_assign_the_builtin_roles() {
    let h = Harness::new().await;
    let setup = h
        .post(
            "/api/v1/setup",
            None,
            json!({"setupToken": crate::common::SETUP_TOKEN, "username": "admin", "password": ADMIN_PASSWORD}),
        )
        .await
        .json_at(StatusCode::CREATED);
    let admin = setup["token"].as_str().unwrap().to_owned();
    let (admin_role, default_role) = builtin_roles(&h, &admin).await;
    let me = &setup["user"];
    assert_eq!(
        (me["role"].clone(), me["roleId"].clone()),
        (json!("admin"), json!(admin_role))
    );
    assert_eq!(me["roleName"], "Admin");
    assert_eq!(
        me["permissions"],
        json!([
            "manage_users",
            "manage_libraries",
            "manage_settings",
            "manage_plugins"
        ])
    );
    assert_eq!(me["fileDetails"], true);
    assert_eq!(
        (me["allLibraries"].clone(), me["libraryAccess"].clone()),
        (json!(true), json!("role"))
    );
    let a = library(&h, &admin, "A").await;

    let signup = async |name: &str, invite: Option<&str>| {
        let r = h
            .post(
                "/api/v1/auth/signup",
                None,
                json!({"username": name, "password": PASSWORD, "inviteToken": invite}),
            )
            .await;
        r.json_at(StatusCode::CREATED)["user"].clone()
    };
    // Open sign-up: the default role, with no library until the setting says otherwise.
    h.set_policy(|p| p.open_signup = true);
    let closed = signup("closed", None).await;
    assert_eq!(
        (closed["role"].clone(), closed["roleId"].clone()),
        (json!("user"), json!(default_role))
    );
    assert_eq!(closed["permissions"], json!([]));
    assert_eq!(closed["libraryAccess"], "own");
    assert_eq!(
        (closed["allLibraries"].clone(), closed["libraryIds"].clone()),
        (json!(false), json!([]))
    );
    h.set_policy(|p| p.signup_all_libraries = true);
    let open = signup("open", None).await;
    assert_eq!(
        (open["roleId"].clone(), open["libraryAccess"].clone()),
        (json!(default_role), json!("role"))
    );
    assert_eq!(open["allLibraries"], true);

    // An invite names the role and the libraries.
    let kids = role(
        &h,
        &admin,
        json!({"name": "Kids", "allLibraries": false, "fileDetails": false}),
    )
    .await;
    let invite = h
        .post(
            "/api/v1/invites",
            Some(&admin),
            json!({"roleId": kids, "libraryAccess": "role_plus", "libraryIds": [a]}),
        )
        .await
        .json_at(StatusCode::CREATED);
    let kid = signup("kid", invite["token"].as_str()).await;
    assert_eq!(
        (kid["roleId"].clone(), kid["roleName"].clone()),
        (json!(kids), json!("Kids"))
    );
    assert_eq!(kid["fileDetails"], false);
    assert_eq!(kid["libraryAccess"], "role_plus");
    assert_eq!(
        (kid["allLibraries"].clone(), kid["libraryIds"].clone()),
        (json!(false), json!([a]))
    );
}

/// "Admins must use two-step sign-in" covers everyone whose role manages something.
#[tokio::test]
async fn required_two_step_sign_in_covers_every_managing_role() {
    let h = Harness::builder()
        .account_policy(truckbed_api::accounts::AccountPolicy {
            require_mfa: MfaRequirement::Admins,
            ..Default::default()
        })
        .build()
        .await;
    let admin = h.admin().await;
    // The admin must set it up too: lift the rule while preparing the accounts.
    h.set_policy(|p| p.require_mfa = MfaRequirement::Off);
    let plugins = role(
        &h,
        &admin,
        json!({"name": "Plugins", "permissions": ["manage_plugins"]}),
    )
    .await;
    let (_, manager) = user(&h, &admin, "manager", json!({"roleId": plugins})).await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({})).await;
    h.set_policy(|p| p.require_mfa = MfaRequirement::Admins);

    for (token, required) in [(&admin, true), (&manager, true), (&viewer, false)] {
        let me = h.get("/api/v1/auth/me", Some(token)).await.json_ok();
        assert_eq!(me["mfaSetupRequired"], required, "{}", me["username"]);
        let libraries = h.get("/api/v1/libraries", Some(token)).await;
        if required {
            assert_error(
                &libraries,
                StatusCode::FORBIDDEN,
                "mfa_setup_required",
                "before setup",
            );
        } else {
            assert_eq!(libraries.status, StatusCode::OK);
        }
    }
}

/// A role with file details off: the server leaves them out of everything it sends, and
/// refuses to sort or filter by them. What a player needs stays.
#[tokio::test]
async fn file_details_off_hides_them_everywhere() {
    use truckbed_core::model::StreamKind;
    use truckbed_db::items::{self, MediaStream, ProbeResult};
    use truckbed_db::sqlx;

    let h = Harness::new().await;
    let admin = h.admin().await;
    let db = h.state.db.pool();
    // Straight into the database: a library made through the API is scanned at once, and
    // the scan would remove items that have no folder.
    let lib = truckbed_db::libraries::create(
        &h.state.db,
        "Films",
        truckbed_core::model::LibraryKind::Movies,
        &[h.media.path().to_string_lossy().into_owned()],
    )
    .await
    .unwrap();
    let insert_item = async |kind: &str,
                             title: &str,
                             parent: Option<i64>,
                             index: Option<i64>|
           -> i64 {
        sqlx::query_scalar(
            "INSERT INTO items (library_id, parent_id, kind, identity, title, sort_title, index_number, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0) RETURNING id",
        )
        .bind(lib)
        .bind(parent)
        .bind(kind)
        .bind(format!("{kind}:{title}"))
        .bind(title)
        .bind(title.to_lowercase())
        .bind(index)
        .fetch_one(db)
        .await
        .unwrap()
    };
    let insert_file = async |item: i64, path: &str| -> i64 {
        let file: i64 = sqlx::query_scalar(
            "INSERT INTO media_files (item_id, path, size, mtime_ms, created_at, updated_at)
             VALUES (?, ?, 123456789, 0, 0, 0) RETURNING id",
        )
        .bind(item)
        .bind(path)
        .fetch_one(db)
        .await
        .unwrap();
        items::set_probe(
            &h.state.db,
            file,
            &ProbeResult {
                container: Some("matroska,webm".into()),
                duration_ms: Some(60_000),
                bitrate: Some(8_000_000),
                streams: vec![
                    MediaStream {
                        index: 0,
                        kind: Some(StreamKind::Video),
                        codec: Some("hevc".into()),
                        profile: Some("Main 10".into()),
                        width: Some(3840),
                        height: Some(2160),
                        frame_rate: Some(24.0),
                        bit_depth: Some(10),
                        hdr: Some("hdr10".into()),
                        bitrate: Some(7_000_000),
                        ..Default::default()
                    },
                    MediaStream {
                        index: 1,
                        kind: Some(StreamKind::Audio),
                        codec: Some("eac3".into()),
                        language: Some("eng".into()),
                        title: Some("Surround".into()),
                        is_default: true,
                        channels: Some(6),
                        channel_layout: Some("5.1".into()),
                        sample_rate: Some(48_000),
                        bitrate: Some(640_000),
                        ..Default::default()
                    },
                    MediaStream {
                        index: 2,
                        kind: Some(StreamKind::Subtitle),
                        codec: Some("subrip".into()),
                        language: Some("deu".into()),
                        is_forced: true,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        )
        .await
        .unwrap();
        file
    };
    let movie = insert_item("movie", "Alien", None, None).await;
    let file = insert_file(movie, "/media/films/Alien (1979)/Alien.2160p.mkv").await;
    sqlx::query("INSERT INTO external_subtitles (file_id, path, codec, language) VALUES (?, '/media/films/Alien (1979)/Alien.en.srt', 'srt', 'eng')")
        .bind(file)
        .execute(db)
        .await
        .unwrap();
    let series = insert_item("series", "Show", None, None).await;
    let season = insert_item("season", "Season 1", Some(series), Some(1)).await;
    let episode = insert_item("episode", "Pilot", Some(season), Some(1)).await;
    insert_file(episode, "/media/shows/Show/S01E01.mkv").await;

    let plain = role(&h, &admin, json!({"name": "Plain", "fileDetails": false})).await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({"roleId": plain})).await;
    // Managing libraries shows server paths, but not with file details off.
    let quiet = role(&h, &admin, json!({"name": "Quiet librarians", "fileDetails": false, "permissions": ["manage_libraries"]})).await;
    let (_, librarian) = user(&h, &admin, "librarian", json!({"roleId": quiet})).await;
    let me = h.get("/api/v1/auth/me", Some(&viewer)).await.json_ok();
    assert_eq!(me["fileDetails"], false);
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&admin)).await.json_ok()["fileDetails"],
        true
    );

    // With file details (the admin): everything, as before.
    let detail = h
        .get(&format!("/api/v1/items/{movie}"), Some(&admin))
        .await
        .json_ok();
    assert_eq!(
        detail["media"],
        json!({"resolution": "uhd", "width": 3840, "height": 2160, "videoCodec": "hevc", "hdr": "hdr10",
               "size": 123456789, "missingMetadata": true})
    );
    let full = &detail["files"][0];
    assert_eq!(full["fileName"], "Alien.2160p.mkv");
    assert_eq!(full["path"], "/media/films/Alien (1979)/Alien.2160p.mkv");
    assert_eq!(full["size"], 123456789);
    assert_eq!(full["container"], "matroska,webm");
    assert_eq!(full["bitrate"], 8_000_000);
    assert_eq!(full["streams"][0]["codec"], "hevc");
    assert_eq!(full["streams"][1]["channels"], 6);

    // Without: the item's page.
    let hidden_media = json!({"resolution": null, "width": null, "height": null, "videoCodec": null,
                              "hdr": null, "size": null, "missingMetadata": true});
    for token in [&viewer, &librarian] {
        let detail = h
            .get(&format!("/api/v1/items/{movie}"), Some(token))
            .await
            .json_ok();
        assert_eq!(detail["title"], "Alien");
        assert_eq!(detail["media"], hidden_media);
        assert_eq!(
            detail["files"],
            json!([{
                "id": file,
                "fileName": null,
                "size": null,
                "container": null,
                "durationMs": 60000,
                "bitrate": null,
                "probeError": null,
                "streams": [
                    {"index": 0, "kind": "video", "width": 3840, "height": 2160, "language": null, "title": null,
                     "isDefault": false, "isForced": false, "isHearingImpaired": false, "isCommentary": false,
                     "codec": null, "profile": null, "frameRate": null, "bitDepth": null, "hdr": null,
                     "channels": null, "channelLayout": null, "sampleRate": null, "bitrate": null},
                    {"index": 1, "kind": "audio", "language": "eng", "title": "Surround", "isDefault": true,
                     "isForced": false, "isHearingImpaired": false, "isCommentary": false,
                     "codec": null, "profile": null, "width": null, "height": null, "frameRate": null,
                     "bitDepth": null, "hdr": null, "channels": null, "channelLayout": null,
                     "sampleRate": null, "bitrate": null},
                    {"index": 2, "kind": "subtitle", "language": "deu", "title": null, "isDefault": false,
                     "isForced": true, "isHearingImpaired": false, "isCommentary": false,
                     "codec": "subrip", "profile": null, "width": null, "height": null, "frameRate": null,
                     "bitDepth": null, "hdr": null, "channels": null, "channelLayout": null,
                     "sampleRate": null, "bitrate": null},
                ],
                "externalSubtitles": [{"id": 1, "codec": "srt", "language": "eng", "isForced": false, "isHearingImpaired": false}],
                "chapters": [],
            }]),
            "the file as a player needs it, and nothing of where or how big it is"
        );
        let text = detail.to_string();
        for secret in [
            "Alien.2160p",
            "/media/films",
            "123456789",
            "hevc",
            "eac3",
            "hdr10",
            "matroska",
            "8000000",
        ] {
            assert!(!text.contains(secret), "`{secret}` in {text}");
        }
    }

    // Without: every list of items.
    let lists = [
        format!("/api/v1/libraries/{lib}/items"),
        "/api/v1/items/latest".to_owned(),
        "/api/v1/search?q=alien".to_owned(),
        format!("/api/v1/items/{season}/children"),
        format!("/api/v1/items/{series}/children"),
    ];
    for uri in &lists {
        let with = h.get(uri, Some(&admin)).await.json_ok();
        let without = h.get(uri, Some(&viewer)).await.json_ok();
        let rows = |v: &Value| v.get("items").unwrap_or(v).as_array().unwrap().clone();
        assert!(!rows(&with).is_empty(), "{uri} lists something");
        assert_eq!(rows(&with).len(), rows(&without).len(), "{uri}");
        assert!(
            rows(&with)
                .iter()
                .any(|row| row["media"]["size"].as_i64().unwrap_or(0) > 0),
            "{uri}: details for the admin: {with}"
        );
        for row in rows(&without) {
            assert_eq!(row["media"], hidden_media, "{uri}: {}", row["title"]);
        }
    }
    let next = h
        .get(
            &format!("/api/v1/items/{series}/next-episode"),
            Some(&viewer),
        )
        .await
        .json_ok();
    assert_eq!(next["episode"]["id"], episode);
    assert_eq!(next["episode"]["media"], hidden_media);
    let next = h
        .get(
            &format!("/api/v1/items/{series}/next-episode"),
            Some(&admin),
        )
        .await
        .json_ok();
    assert_eq!(next["episode"]["media"]["videoCodec"], "hevc");

    // The filter menus offer no file-detail values; genres stay.
    let options = h
        .get(&format!("/api/v1/libraries/{lib}/filters"), Some(&admin))
        .await
        .json_ok();
    assert_eq!(options["resolutions"], json!(["uhd"]));
    assert_eq!(options["videoCodecs"], json!(["hevc"]));
    assert_eq!(options["hdr"], true);
    let options = h
        .get(&format!("/api/v1/libraries/{lib}/filters"), Some(&viewer))
        .await
        .json_ok();
    assert_eq!(
        options,
        json!({"resolutions": [], "videoCodecs": [], "hdr": false, "genres": []})
    );

    // Sorting and filtering by a file detail is refused: the order and the matches would
    // tell. For the list and for its ids.
    let filter = |field: &str, op: &str, value: Value| {
        let group = json!({"match": "all", "rules": [], "groups": [
            {"match": "any", "rules": [{"field": field, "op": op, "value": value}]}]});
        let encoded: String = group
            .to_string()
            .bytes()
            .map(|b| format!("%{b:02X}"))
            .collect();
        format!("filter={encoded}")
    };
    let refused = [
        "sort=size".to_owned(),
        "sort=resolution&order=desc".to_owned(),
        "resolution=uhd".to_owned(),
        "codec=hevc".to_owned(),
        "hdr=true".to_owned(),
        "minSize=1".to_owned(),
        "maxSize=999999999999".to_owned(),
        filter("resolution", "is", json!("uhd")),
        filter("codec", "isNot", json!("h264")),
        filter("hdr", "is", json!(true)),
        filter("size", "gt", json!(1)),
    ];
    for query in &refused {
        for path in ["items", "items/ids", "items/genres"] {
            let uri = format!("/api/v1/libraries/{lib}/{path}?{query}");
            let ok = h.get(&uri, Some(&admin)).await;
            assert_eq!(
                ok.status,
                StatusCode::OK,
                "{uri} for the admin: {}",
                ok.text()
            );
            let r = h.get(&uri, Some(&viewer)).await;
            assert_error(&r, StatusCode::FORBIDDEN, "forbidden", &uri);
            assert!(
                r.json()["message"]
                    .as_str()
                    .unwrap()
                    .contains("file details"),
                "{uri}"
            );
        }
    }
    // What isn't a file detail still sorts and filters.
    for query in [
        "sort=title&order=desc".to_owned(),
        "sort=runtime".to_owned(),
        "sort=release_date&order=asc".to_owned(),
        "played=false&missingMetadata=true&addedWithinDays=99999".to_owned(),
        "genre=Horror".to_owned(),
        filter("title", "contains", json!("ali")),
        filter("year", "gt", json!(1900)),
    ] {
        let uri = format!("/api/v1/libraries/{lib}/items?{query}");
        let r = h.get(&uri, Some(&viewer)).await;
        assert_eq!(r.status, StatusCode::OK, "{uri}: {}", r.text());
    }

    // Playback still starts, and its answer is what it is for everyone: it names no file.
    // The client plays the file as it is (HDR and 5.1 included), so no ffmpeg is started.
    let request = json!({"capabilities": {"containers": ["mkv"], "videoCodecs": ["hevc"], "audioCodecs": ["eac3"], "hdr": true, "maxAudioChannels": 6}});
    let uri = format!("/api/v1/items/{movie}/playback");
    let for_admin = h.post(&uri, Some(&admin), request.clone()).await.json_ok();
    let for_viewer = h.post(&uri, Some(&viewer), request).await.json_ok();
    assert_eq!(for_admin["mode"], "direct", "{for_admin}");
    let shape = |v: &Value| -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() };
    assert_eq!(shape(&for_admin), shape(&for_viewer));
    assert_eq!(for_viewer["video"], for_admin["video"]);
    assert_eq!(for_viewer["audio"], for_admin["audio"]);
    assert_eq!(for_viewer["fileId"], file);
    let text = for_viewer.to_string();
    for secret in ["Alien.2160p", "/media/films", "123456789"] {
        assert!(
            !text.contains(secret),
            "`{secret}` in the playback answer: {text}"
        );
    }

    // Turning file details on for the role brings everything back.
    let on = h
        .patch(
            &format!("/api/v1/roles/{plain}"),
            Some(&admin),
            json!({"fileDetails": true}),
        )
        .await;
    assert_eq!(on.status, StatusCode::OK);
    let detail = h
        .get(&format!("/api/v1/items/{movie}"), Some(&viewer))
        .await
        .json_ok();
    assert_eq!(detail["files"][0]["fileName"], "Alien.2160p.mkv");
    assert_eq!(
        detail["files"][0].get("path"),
        None,
        "paths are for people who manage libraries"
    );
    assert_eq!(detail["media"]["size"], 123456789);
    let sorted = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?sort=size"),
            Some(&viewer),
        )
        .await;
    assert_eq!(sorted.status, StatusCode::OK);
}
