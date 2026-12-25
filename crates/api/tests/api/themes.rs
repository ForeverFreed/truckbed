//! Themes: the catalog, custom themes, the server's theme, and the theme each person wears
//! under their role's rules.

use crate::common::{Harness, open_events, read_until, role};
use axum::http::StatusCode;
use serde_json::{Value, json};
use truckbed_db::sqlx;

const PASSWORD: &str = "a good password 1";

/// A custom theme's colors: `ground` behind everything, `text` on it.
fn colors(ground: &str, text: &str) -> Value {
    json!({
        "bg": ground, "surface1": ground, "surface2": ground, "surface3": ground,
        "border": "#808080", "text1": text, "text2": text, "text3": text,
        "accent": "#e8a23a", "accentHover": "#f0b358", "onAccent": "#141414",
        "accentText": "#e8a23a",
        "success": "#4caf7a", "warning": "#d9a441", "danger": "#e05a4f",
        "dangerText": "#ec6e64", "info": "#5b9bd5",
    })
}

/// Adds a custom theme and returns its id (`custom-<n>`).
async fn theme(h: &Harness, admin: &str, name: &str, ground: &str, text: &str) -> String {
    let r = h
        .post(
            "/api/v1/themes",
            Some(admin),
            json!({"name": name, "colors": colors(ground, text)}),
        )
        .await;
    r.json_at(StatusCode::CREATED)["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Creates an account in a role, signs it in and returns its token.
async fn user(h: &Harness, admin: &str, name: &str, role_id: i64) -> String {
    let created = h
        .post(
            "/api/v1/users",
            Some(admin),
            json!({"username": name, "password": PASSWORD, "roleId": role_id}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    h.login(name, PASSWORD).await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Saves the caller's preferences with this `theme` and returns the response.
async fn choose(h: &Harness, token: &str, theme: Value) -> crate::common::Resp {
    let mut prefs = h.get("/api/v1/me/preferences", Some(token)).await.json_ok();
    prefs["theme"] = theme;
    h.put("/api/v1/me/preferences", Some(token), prefs).await
}

/// What `GET /appearance` answers: `(choice, source, ids of the themes sent along)`.
async fn appearance(h: &Harness, token: Option<&str>) -> (Value, String, Vec<String>) {
    let body = h.get("/api/v1/appearance", token).await.json_ok();
    let ids = body["themes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_owned())
        .collect();
    (
        body["choice"].clone(),
        body["source"].as_str().unwrap().to_owned(),
        ids,
    )
}

fn one(theme: &str) -> Value {
    json!({"matchDevice": false, "theme": theme, "darkTheme": "dark", "lightTheme": "light"})
}

#[track_caller]
fn assert_error(r: &crate::common::Resp, status: StatusCode, code: &str, what: &str) {
    assert_eq!(r.status, status, "{what}: body {:?}", r.text());
    assert_eq!(r.json()["code"], code, "{what}");
}

#[tokio::test]
async fn the_catalog_lists_the_built_in_themes_then_custom_ones() {
    let h = Harness::new().await;
    let admin = h.admin().await;

    let catalog = h.get("/api/v1/themes", Some(&admin)).await.json_ok();
    let themes = catalog["themes"].as_array().unwrap();
    let ids: Vec<&str> = themes.iter().map(|t| t["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["dark", "light", "midnight", "aurora"]);
    assert_eq!(
        themes[0],
        json!({"id": "dark", "name": "TruckBed Dark", "builtin": true, "scheme": "dark",
               "animated": false, "colors": null})
    );
    let light: Vec<&str> = themes
        .iter()
        .filter(|t| t["scheme"] == "light")
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(light, ["light"]);
    let animated: Vec<&str> = themes
        .iter()
        .filter(|t| t["animated"] == true)
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(animated, ["aurora"]);
    assert_eq!(catalog["server"], one("dark"));
    assert_eq!(catalog["canChoose"], true);
    assert_eq!(catalog["allowed"].as_array().unwrap().len(), 4);

    let zebra = theme(&h, &admin, "Zebra", "#FFFFFF", "#000000").await;
    let apple = theme(&h, &admin, "apple", "#000000", "#ffffff").await;
    let catalog = h.get("/api/v1/themes", Some(&admin)).await.json_ok();
    let themes = catalog["themes"].as_array().unwrap();
    assert_eq!(themes.len(), 6);
    assert_eq!(themes[4]["id"], apple.as_str(), "custom themes by name");
    assert_eq!(
        themes[5],
        json!({"id": zebra, "name": "Zebra", "builtin": false, "scheme": "light",
               "animated": false, "colors": colors("#ffffff", "#000000")}),
        "light because its background is; colors stored in lower case"
    );
    assert_eq!(catalog["allowed"].as_array().unwrap().len(), 6);

    assert_eq!(
        h.get("/api/v1/themes", None).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn custom_themes_are_validated_changed_and_deleted() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let id = theme(&h, &admin, "  Mine  ", "#101010", "#f0f0f0").await;
    let url = format!("/api/v1/themes/{id}");

    let post = async |body: Value| h.post("/api/v1/themes", Some(&admin), body).await;
    let r = post(json!({"name": "mine", "colors": colors("#101010", "#f0f0f0")})).await;
    assert_error(&r, StatusCode::CONFLICT, "conflict", "the name is taken");
    let r = post(json!({"name": " ", "colors": colors("#101010", "#f0f0f0")})).await;
    assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", "no name");
    let r = post(json!({"name": "Short", "colors": colors("#111", "#f0f0f0")})).await;
    assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", "#rgb");
    assert!(
        r.json()["message"].as_str().unwrap().contains("`bg`"),
        "{}",
        r.text()
    );
    let r = post(json!({"name": "Fog", "colors": colors("#808080", "#909090")})).await;
    assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", "unreadable");
    assert!(
        r.json()["message"]
            .as_str()
            .unwrap()
            .contains("can't be read"),
        "{}",
        r.text()
    );
    let mut extra = colors("#101010", "#f0f0f0");
    extra["glow"] = json!("#ffffff");
    let r = post(json!({"name": "Extra", "colors": extra})).await;
    assert!(r.status.is_client_error(), "an unknown color: {}", r.text());

    // A new name keeps the colors; new colors keep the name.
    let renamed = h
        .patch(&url, Some(&admin), json!({"name": "Ours"}))
        .await
        .json_ok();
    assert_eq!(renamed["name"], "Ours");
    assert_eq!(renamed["colors"], colors("#101010", "#f0f0f0"));
    let recolored = h
        .patch(
            &url,
            Some(&admin),
            json!({"colors": colors("#fafafa", "#101010")}),
        )
        .await
        .json_ok();
    assert_eq!(recolored["name"], "Ours");
    assert_eq!(recolored["scheme"], "light");
    let r = h
        .patch(
            &url,
            Some(&admin),
            json!({"colors": colors("#fafafa", "#f0f0f0")}),
        )
        .await;
    assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", "unreadable");

    // Built-in themes stay as they are; an id that names nothing is a 404.
    let r = h
        .patch("/api/v1/themes/dark", Some(&admin), json!({"name": "Mine"}))
        .await;
    assert_error(&r, StatusCode::CONFLICT, "conflict", "built in");
    let r = h.delete("/api/v1/themes/aurora", Some(&admin)).await;
    assert_error(&r, StatusCode::CONFLICT, "conflict", "built in");
    for missing in ["/api/v1/themes/custom-999", "/api/v1/themes/neon"] {
        let r = h.patch(missing, Some(&admin), json!({"name": "x"})).await;
        assert_error(&r, StatusCode::NOT_FOUND, "not_found", missing);
        let r = h.delete(missing, Some(&admin)).await;
        assert_error(&r, StatusCode::NOT_FOUND, "not_found", missing);
    }

    assert_eq!(
        h.delete(&url, Some(&admin)).await.status,
        StatusCode::NO_CONTENT
    );
    let r = h.delete(&url, Some(&admin)).await;
    assert_error(&r, StatusCode::NOT_FOUND, "not_found", "already deleted");
}

#[tokio::test]
async fn the_servers_theme_is_what_signed_out_pages_wear() {
    let h = Harness::new().await;

    // Before first-run setup, and without a sign-in.
    let (choice, source, themes) = appearance(&h, None).await;
    assert_eq!(choice, one("dark"));
    assert_eq!(source, "server");
    assert_eq!(themes, ["dark"]);

    let admin = h.admin().await;
    let night = theme(&h, &admin, "Night", "#000000", "#ffffff").await;
    let day = theme(&h, &admin, "Day", "#ffffff", "#000000").await;
    let put = async |body: Value| h.put("/api/v1/appearance", Some(&admin), body).await;

    let r = put(one("neon")).await;
    assert!(r.status.is_client_error(), "no such name: {}", r.text());
    let r = put(one("custom-999")).await;
    assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", "no such theme");
    let pair = |dark: &str, light: &str| json!({"matchDevice": true, "theme": "dark", "darkTheme": dark, "lightTheme": light});
    let r = put(pair("light", "light")).await;
    assert_error(
        &r,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "a light theme as the dark one",
    );
    let r = put(pair("dark", &night)).await;
    assert_error(
        &r,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "a dark theme as the light one",
    );
    assert_eq!(appearance(&h, None).await.0, one("dark"), "nothing saved");

    // One theme, with a pair that isn't in use and names nothing: saved with the defaults.
    let saved = put(
        json!({"matchDevice": false, "theme": night, "darkTheme": "custom-999",
        "lightTheme": "custom-999"}),
    )
    .await
    .json_ok();
    assert_eq!(saved, one(&night));
    let signed_out = h.get("/api/v1/appearance", None).await.json_ok();
    assert_eq!(signed_out["choice"], one(&night));
    assert_eq!(signed_out["themes"].as_array().unwrap().len(), 1);
    assert_eq!(
        signed_out["themes"][0]["colors"],
        colors("#000000", "#ffffff"),
        "a custom theme comes with its colors"
    );

    // A pair: both themes are sent.
    assert_eq!(put(pair("aurora", &day)).await.status, StatusCode::OK);
    let (choice, source, themes) = appearance(&h, None).await;
    assert_eq!(choice, pair("aurora", &day));
    assert_eq!(source, "server");
    assert_eq!(themes, ["aurora".to_owned(), day.clone()]);
    let catalog = h.get("/api/v1/themes", Some(&admin)).await.json_ok();
    assert_eq!(catalog["server"], pair("aurora", &day));

    // The light theme turns dark: the pair's light side falls back to the default light
    // theme. Deleted: the same.
    let r = h
        .patch(
            &format!("/api/v1/themes/{day}"),
            Some(&admin),
            json!({"colors": colors("#000000", "#ffffff")}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(appearance(&h, None).await.0, pair("aurora", "light"));
    assert_eq!(
        h.delete(&format!("/api/v1/themes/{day}"), Some(&admin))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let (choice, _, themes) = appearance(&h, None).await;
    assert_eq!(choice, pair("aurora", "light"));
    assert_eq!(themes, ["light", "aurora"], "in the catalog's order");
}

#[tokio::test]
async fn people_wear_their_own_theme_when_their_role_lets_them() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let mine = theme(&h, &admin, "Mine", "#000000", "#ffffff").await;
    let day = theme(&h, &admin, "Day", "#ffffff", "#000000").await;
    let anything = role(&h, &admin, json!({"name": "Anything"})).await;
    let some = role(
        &h,
        &admin,
        json!({"name": "Some", "allThemes": false, "themeIds": ["midnight", "light", mine, "midnight"]}),
    )
    .await;
    let fixed = role(&h, &admin, json!({"name": "Fixed", "chooseTheme": false})).await;
    let any = user(&h, &admin, "any", anything).await;
    let few = user(&h, &admin, "few", some).await;
    let none = user(&h, &admin, "none", fixed).await;
    assert_eq!(
        h.put("/api/v1/appearance", Some(&admin), one("aurora"))
            .await
            .status,
        StatusCode::OK
    );

    // Nobody chose yet: everyone wears the server's theme.
    for token in [&any, &few, &none] {
        let (choice, source, _) = appearance(&h, Some(token)).await;
        assert_eq!((choice, source.as_str()), (one("aurora"), "server"));
    }

    // What each may pick.
    let catalog = async |token: &str| h.get("/api/v1/themes", Some(token)).await.json_ok();
    let c = catalog(&any).await;
    assert_eq!(c["canChoose"], true);
    assert_eq!(c["allowed"].as_array().unwrap().len(), 6);
    let c = catalog(&few).await;
    assert_eq!(c["canChoose"], true);
    assert_eq!(
        c["allowed"],
        json!(["light", "midnight", mine]),
        "in the catalog's order"
    );
    assert_eq!(c["themes"].as_array().unwrap().len(), 6, "all are listed");
    let c = catalog(&none).await;
    assert_eq!(c["canChoose"], false);
    assert_eq!(c["allowed"], json!([]));
    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    let stored = roles
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == some)
        .unwrap();
    assert_eq!(stored["chooseTheme"], true);
    assert_eq!(stored["allThemes"], false);
    assert_eq!(
        stored["themeIds"].as_array().unwrap().len(),
        3,
        "each once: {stored}"
    );

    // Any theme.
    assert_eq!(
        choose(&h, &any, one("midnight")).await.status,
        StatusCode::OK
    );
    let (choice, source, themes) = appearance(&h, Some(&any)).await;
    assert_eq!((choice, source.as_str()), (one("midnight"), "user"));
    assert_eq!(themes, ["midnight"]);
    let r = choose(&h, &any, one("custom-999")).await;
    assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", "no such theme");
    assert_eq!(appearance(&h, None).await.0, one("aurora"), "signed out");

    // Only the role's list; a pair needs both sides on it.
    assert_eq!(choose(&h, &few, one(&mine)).await.status, StatusCode::OK);
    assert_eq!(appearance(&h, Some(&few)).await.0, one(&mine));
    let r = choose(&h, &few, one("aurora")).await;
    assert_error(
        &r,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "not on the list",
    );
    let pair = |dark: &str, light: &str| json!({"matchDevice": true, "theme": "dark", "darkTheme": dark, "lightTheme": light});
    let r = choose(&h, &few, pair("midnight", &day)).await;
    assert_error(
        &r,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "the light one isn't listed",
    );
    assert_eq!(
        choose(&h, &few, pair("midnight", "light")).await.status,
        StatusCode::OK
    );
    let (choice, source, themes) = appearance(&h, Some(&few)).await;
    assert_eq!(
        (choice, source.as_str()),
        (pair("midnight", "light"), "user"),
        "the unused single theme is the default"
    );
    assert_eq!(themes, ["light", "midnight"]);

    // No choice at all; the rest of the preferences still save.
    let r = choose(&h, &none, one("midnight")).await;
    assert_error(&r, StatusCode::FORBIDDEN, "forbidden", "may not choose");
    let saved = choose(&h, &none, Value::Null).await.json_ok();
    assert_eq!(saved["theme"], Value::Null);
    assert_eq!(appearance(&h, Some(&none)).await.1, "server");

    // Back to the server's theme.
    assert_eq!(choose(&h, &any, Value::Null).await.status, StatusCode::OK);
    let (choice, source, _) = appearance(&h, Some(&any)).await;
    assert_eq!((choice, source.as_str()), (one("aurora"), "server"));
}

/// A role that stops allowing a theme, and a theme that goes away, put the people who wore
/// it back on the server's theme. Their saved preference is neither refused nor rewritten.
#[tokio::test]
async fn a_choice_the_role_stops_allowing_gives_way_to_the_servers_theme() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let mine = theme(&h, &admin, "Mine", "#000000", "#ffffff").await;
    let viewers = role(&h, &admin, json!({"name": "Viewers"})).await;
    let vera = user(&h, &admin, "vera", viewers).await;
    let patch_role = async |body: Value| {
        let r = h
            .patch(&format!("/api/v1/roles/{viewers}"), Some(&admin), body)
            .await;
        r.json_ok()
    };
    assert_eq!(choose(&h, &vera, one(&mine)).await.status, StatusCode::OK);
    assert_eq!(appearance(&h, Some(&vera)).await.1, "user");

    // Off the list.
    let role = patch_role(json!({"allThemes": false, "themeIds": ["light"]})).await;
    assert_eq!(role["themeIds"], json!(["light"]));
    let (choice, source, _) = appearance(&h, Some(&vera)).await;
    assert_eq!((choice, source.as_str()), (one("dark"), "server"));
    // The whole document, old theme included, still saves: only a new theme is checked.
    let mut prefs = h.get("/api/v1/me/preferences", Some(&vera)).await.json_ok();
    assert_eq!(prefs["theme"], one(&mine));
    prefs["autoplayNext"] = json!(false);
    let saved = h.put("/api/v1/me/preferences", Some(&vera), prefs).await;
    assert_eq!(saved.json_ok()["autoplayNext"], false);
    let r = choose(&h, &vera, one("aurora")).await;
    assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", "a new theme");

    // On the list again: the choice is back without saving it again.
    patch_role(json!({"themeIds": ["light", mine]})).await;
    assert_eq!(appearance(&h, Some(&vera)).await.0, one(&mine));

    // The role stops letting its accounts choose.
    patch_role(json!({"chooseTheme": false})).await;
    assert_eq!(appearance(&h, Some(&vera)).await.1, "server");
    patch_role(json!({"chooseTheme": true, "allThemes": true})).await;
    assert_eq!(appearance(&h, Some(&vera)).await.1, "user");

    // The theme is deleted: gone from the role's list and from what vera wears.
    assert_eq!(
        h.delete(&format!("/api/v1/themes/{mine}"), Some(&admin))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let (choice, source, _) = appearance(&h, Some(&vera)).await;
    assert_eq!((choice, source.as_str()), (one("dark"), "server"));
    let role = patch_role(json!({})).await;
    assert_eq!(role["themeIds"], json!(["light"]));

    // A role's list takes existing themes only, and the built-in Admin role's stays open.
    let r = h
        .patch(
            &format!("/api/v1/roles/{viewers}"),
            Some(&admin),
            json!({"themeIds": ["light", mine]}),
        )
        .await;
    assert_error(
        &r,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "a deleted theme",
    );
    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    let admin_role = roles[0]["id"].as_i64().unwrap();
    let r = h
        .patch(
            &format!("/api/v1/roles/{admin_role}"),
            Some(&admin),
            json!({"chooseTheme": false}),
        )
        .await;
    assert_error(&r, StatusCode::CONFLICT, "conflict", "the Admin role");
}

/// Built-in themes of an older version, which a stored row or a client may still name, and a
/// name no version had.
const UNKNOWN: [&str; 8] = [
    "graphite",
    "paper",
    "fjord",
    "forest",
    "amber",
    "ember",
    "starfield",
    "neon",
];

#[tokio::test]
async fn a_request_that_names_no_theme_is_refused() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let viewers = role(&h, &admin, json!({"name": "Viewers"})).await;
    let pair = |dark: &str, light: &str| json!({"matchDevice": true, "theme": "dark", "darkTheme": dark, "lightTheme": light});
    for name in UNKNOWN {
        for choice in [one(name), pair(name, "light"), pair("dark", name)] {
            let r = h
                .put("/api/v1/appearance", Some(&admin), choice.clone())
                .await;
            assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", name);
            let r = choose(&h, &admin, choice).await;
            assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", name);
        }
        let list = json!({"name": "Some", "allThemes": false, "themeIds": ["light", name]});
        let r = h.post("/api/v1/roles", Some(&admin), list.clone()).await;
        assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", name);
        let r = h
            .patch(&format!("/api/v1/roles/{viewers}"), Some(&admin), list)
            .await;
        assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", name);
        let url = format!("/api/v1/themes/{name}");
        let r = h.patch(&url, Some(&admin), json!({"name": "x"})).await;
        assert_error(&r, StatusCode::NOT_FOUND, "not_found", name);
        let r = h.delete(&url, Some(&admin)).await;
        assert_error(&r, StatusCode::NOT_FOUND, "not_found", name);
    }
    assert_eq!(appearance(&h, None).await.0, one("dark"), "nothing saved");
}

/// A stored choice that shows a name that is no theme counts as no choice, and costs its
/// account nothing else it saved.
#[tokio::test]
async fn a_stored_choice_that_names_no_theme_is_no_choice() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let viewers = role(&h, &admin, json!({"name": "Viewers"})).await;
    let vera = user(&h, &admin, "vera", viewers).await;
    let id = h.get("/api/v1/auth/me", Some(&vera)).await.json_ok()["id"]
        .as_i64()
        .unwrap();
    let r = h
        .put("/api/v1/appearance", Some(&admin), one("midnight"))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let choice = |pair: bool, theme: &str, dark: &str, light: &str| json!({"matchDevice": pair, "theme": theme, "darkTheme": dark, "lightTheme": light});
    let store = async |theme: &Value| {
        let doc = json!({"density": "compact", "audioLanguage": "ger", "theme": theme});
        truckbed_db::user_data::set_preferences(&h.state.db, id, &doc.to_string())
            .await
            .unwrap();
    };
    for name in UNKNOWN {
        for stored in [
            choice(false, name, "dark", "light"),
            choice(true, "dark", name, "light"),
            choice(true, "dark", "dark", name),
            json!({"theme": name}),
        ] {
            store(&stored).await;
            let (worn, source, _) = appearance(&h, Some(&vera)).await;
            assert_eq!(
                (worn, source.as_str()),
                (one("midnight"), "server"),
                "{stored}"
            );
            let prefs = h.get("/api/v1/me/preferences", Some(&vera)).await.json_ok();
            assert_eq!(prefs["theme"], Value::Null, "{stored}");
            assert_eq!(prefs["density"], "compact", "the rest is kept: {stored}");
            assert_eq!(prefs["audioLanguage"], "ger", "the rest is kept: {stored}");
            let saved = h.put("/api/v1/me/preferences", Some(&vera), prefs).await;
            assert_eq!(saved.json_ok()["density"], "compact");
        }

        // Named only where the choice doesn't show it: the choice holds.
        for (stored, expected) in [
            (choice(false, "aurora", name, name), one("aurora")),
            (
                choice(true, name, "aurora", "light"),
                choice(true, "dark", "aurora", "light"),
            ),
        ] {
            store(&stored).await;
            let (worn, source, _) = appearance(&h, Some(&vera)).await;
            assert_eq!((&worn, source.as_str()), (&expected, "user"), "{stored}");
            let prefs = h.get("/api/v1/me/preferences", Some(&vera)).await.json_ok();
            assert_eq!(prefs["theme"], expected, "{stored}");
            assert_eq!(prefs["density"], "compact", "{stored}");
        }
    }
}

/// A role's list drops what is no theme. With nothing left on it, its accounts may still
/// choose, have nothing to choose from, and wear the server's theme, whether the names were
/// unknown or the list's only theme was deleted.
#[tokio::test]
async fn a_roles_list_without_a_theme_left_offers_none() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let r = h
        .put("/api/v1/appearance", Some(&admin), one("midnight"))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let mine = theme(&h, &admin, "Mine", "#000000", "#ffffff").await;
    let listed = async |name: &str, ids: Value| {
        role(
            &h,
            &admin,
            json!({"name": name, "allThemes": false, "themeIds": ids}),
        )
        .await
    };
    let some = listed("Some", json!(["light"])).await;
    let unknown = listed("Unknown", json!([])).await;
    let deleted = listed("Deleted", json!([mine])).await;
    for role_id in [some, unknown] {
        for name in UNKNOWN {
            sqlx::query("INSERT INTO role_themes (role_id, theme) VALUES (?, ?)")
                .bind(role_id)
                .bind(name)
                .execute(h.state.db.pool())
                .await
                .unwrap();
        }
    }
    let few = user(&h, &admin, "few", some).await;
    let gone = user(&h, &admin, "gone", deleted).await;
    assert_eq!(choose(&h, &gone, one(&mine)).await.status, StatusCode::OK);
    let r = h
        .delete(&format!("/api/v1/themes/{mine}"), Some(&admin))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);

    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    let ids = |role_id: i64| {
        let mut roles = roles.as_array().unwrap().iter();
        roles.find(|r| r["id"] == role_id).unwrap()["themeIds"].clone()
    };
    assert_eq!(ids(some), json!(["light"]));
    let catalog = h.get("/api/v1/themes", Some(&few)).await.json_ok();
    assert_eq!(catalog["allowed"], json!(["light"]));

    let never = user(&h, &admin, "never", unknown).await;
    for (role_id, token) in [(unknown, &never), (deleted, &gone)] {
        assert_eq!(ids(role_id), json!([]));
        let catalog = h.get("/api/v1/themes", Some(token)).await.json_ok();
        assert_eq!(catalog["canChoose"], true);
        assert_eq!(catalog["allowed"], json!([]));
        let (worn, source, _) = appearance(&h, Some(token)).await;
        assert_eq!((worn, source.as_str()), (one("midnight"), "server"));
        let r = choose(&h, token, one("light")).await;
        assert_error(&r, StatusCode::BAD_REQUEST, "bad_request", "not listed");
    }
}

/// Everyone hears that the theme they may be wearing changed.
#[tokio::test]
async fn a_theme_change_is_announced_to_everyone() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let viewers = role(&h, &admin, json!({"name": "Viewers"})).await;
    let vera = user(&h, &admin, "vera", viewers).await;
    let announced = json!({"type": "appearance_changed"});
    let count = |seen: &[(String, Value)]| seen.iter().filter(|(_, d)| *d == announced).count();

    let mut body = open_events(&h, &vera, "").await;
    let id = theme(&h, &admin, "Mine", "#000000", "#ffffff").await;
    let url = format!("/api/v1/themes/{id}");
    let r = h.patch(&url, Some(&admin), json!({"name": "Ours"})).await;
    assert_eq!(r.status, StatusCode::OK);
    let r = h.put("/api/v1/appearance", Some(&admin), one(&id)).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        h.delete(&url, Some(&admin)).await.status,
        StatusCode::NO_CONTENT
    );
    let seen = read_until(&mut body, |s| count(s) == 4).await;
    assert_eq!(seen.len(), 4, "nothing else: {seen:?}");

    // What changed nothing announces nothing: a refused request, then one that works.
    let r = h.put("/api/v1/appearance", Some(&admin), one(&id)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text());
    let r = h
        .put("/api/v1/appearance", Some(&admin), one("light"))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let seen = read_until(&mut body, |s| count(s) == 1).await;
    assert_eq!(seen.len(), 1, "{seen:?}");
}
