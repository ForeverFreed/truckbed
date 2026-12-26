//! A request body names only what its route knows (`docs/decisions.md`, "API and bridge
//! compatibility policy"): a field the route doesn't define is refused, never ignored. The
//! routes come from the contract, so one that is added is covered with it.

use std::fmt::Write as _;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{Harness, PASSWORD, movie, user};
use crate::contract::{OPERATIONS, example, resolved, wrong};

/// A field a client believes in must not silently do nothing. `allLibraries` is in every answer
/// about an account and in a role's request, and `role` reads like one: an account or invite
/// made with `allLibraries: false` and no more would see every library of its role.
#[tokio::test]
async fn an_account_meant_to_be_limited_is_refused_not_made_unlimited() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (sam, _) = user(&h, &admin, "sam", json!({})).await;
    let new = json!({"username": "kim", "password": PASSWORD});
    let account = format!("/api/v1/users/{sam}");
    for (what, method, uri, body) in [
        ("a new account", Method::POST, "/api/v1/users", new),
        ("a changed account", Method::PATCH, &account, json!({})),
        ("an invite", Method::POST, "/api/v1/invites", json!({})),
    ] {
        for (field, value) in [
            ("allLibraries", json!(false)),
            ("allLibraries", json!(true)),
            ("allLibraries", json!("nothing")),
            ("role", json!("admin")),
        ] {
            let mut body = body.clone();
            body[field] = value.clone();
            let what = format!("{what} with {field}: {value}");
            let r = h
                .send(method.clone(), uri, Some(&admin), Some(body), &[])
                .await;
            let problem = wrong(&r, StatusCode::BAD_REQUEST, "bad_request");
            assert_eq!(problem, None, "{what}");
            assert_eq!(
                r.json()["message"],
                format!("unknown field `{field}`: this request doesn't take it"),
                "{what}"
            );
        }
    }
    let users = h.get("/api/v1/users", Some(&admin)).await.json_ok();
    let users = users.as_array().unwrap().iter();
    let names: Vec<&Value> = users.map(|u| &u["username"]).collect();
    assert_eq!(names, ["admin", "sam"], "no account was made");
    let invites = h.get("/api/v1/invites", Some(&admin)).await.json_ok();
    assert_eq!(invites, json!([]), "no invite was made");
}

/// The operations whose body has no fixed fields, each with who reads it.
const FREE_FORM: [(&str, &str); 2] = [
    (
        "PUT /api/v1/plugins/{id}/settings",
        "the fields are the plugin's own; one its settings schema doesn't have is refused when \
         they are checked against it",
    ),
    (
        "PUT /api/v1/settings/{section}",
        "the fields are the section's; the settings registry refuses one it doesn't have",
    ),
];

/// Bodies a schema takes, each with one field more than it defines: one body for every object
/// in it, however deep. With each comes the path of the extra field.
fn with_unknown_field(
    schema: &'static Value,
    seen: &mut Vec<&'static Value>,
) -> Vec<(String, Value)> {
    let schema = resolved(schema);
    for choices in ["oneOf", "anyOf", "allOf"] {
        if let Some(choices) = schema[choices].as_array() {
            return choices
                .iter()
                .flat_map(|choice| with_unknown_field(choice, seen))
                .collect();
        }
    }
    if schema["type"] == "array" || schema["type"][0] == "array" {
        return with_unknown_field(&schema["items"], seen)
            .into_iter()
            .map(|(path, item)| (format!("[0]{path}"), json!([item])))
            .collect();
    }
    let mut bodies = Vec::new();
    // A filter group holds filter groups: once is enough.
    if seen.iter().any(|s| std::ptr::eq(*s, schema)) {
        return bodies;
    }
    seen.push(schema);
    if let Some(fields) = schema["properties"].as_object() {
        let whole = example(schema);
        let mut extra = whole.clone();
        extra["noSuchField"] = json!(1);
        bodies.push((".noSuchField".to_owned(), extra));
        for (name, field) in fields {
            for (path, value) in with_unknown_field(field, seen) {
                let mut body = whole.clone();
                body[name] = value;
                bodies.push((format!(".{name}{path}"), body));
            }
        }
    } else if schema["additionalProperties"].is_object() {
        // A map: its keys are data, and what it maps them to may be an object.
        for (path, value) in with_unknown_field(&schema["additionalProperties"], seen) {
            bodies.push((format!(".x{path}"), json!({"x": value})));
        }
    }
    seen.pop();
    bodies
}

#[tokio::test]
async fn every_operation_refuses_a_field_it_does_not_define() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let mut problems = String::new();
    let (mut free_form, mut nested) = (Vec::new(), 0);
    for operation in OPERATIONS.iter() {
        let Some(schema) = operation.json_body() else {
            continue;
        };
        let name = operation.name();
        if FREE_FORM.iter().any(|(skip, _)| *skip == name) {
            free_form.push(name);
            continue;
        }
        let bodies = with_unknown_field(schema, &mut Vec::new());
        assert!(!bodies.is_empty(), "{name} has a body without fields");
        nested += bodies.len() - 1;
        for (path, body) in bodies {
            let path = path.trim_start_matches('.');
            let uri = operation.uri("", "");
            let r = h
                .send(
                    operation.method.clone(),
                    &uri,
                    Some(&admin),
                    Some(body),
                    &[],
                )
                .await;
            let problem = wrong(&r, StatusCode::BAD_REQUEST, "bad_request").or_else(|| {
                let message = r.json()["message"].as_str().unwrap().to_owned();
                let named = message.contains("unknown field `") && message.contains(path);
                (!named).then(|| format!("{message:?} doesn't name it"))
            });
            if let Some(problem) = problem {
                writeln!(problems, "{name}, {path}: {problem}").unwrap();
            }
        }
    }
    assert!(
        problems.is_empty(),
        "unknown fields got through:\n{problems}"
    );
    assert!(nested > 0, "objects within a body are walked too");
    free_form.sort();
    let listed: Vec<String> = FREE_FORM.iter().map(|(n, _)| (*n).to_owned()).collect();
    assert_eq!(
        free_form, listed,
        "the list names operations the contract has"
    );
}

/// The same filter in a saved view's body and in the `filter` query parameter of the routes
/// that list a library: refused alike, by the same words.
#[tokio::test]
async fn a_filter_in_the_query_is_refused_like_one_in_a_body() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (library, _) = movie(&h, "Film").await;
    let encoded = |filter: &Value| -> String {
        let text = filter.to_string();
        text.bytes().map(|b| format!("%{b:02X}")).collect()
    };
    let title = json!({"field": "title", "op": "contains", "value": "film"});
    let mut extra = title.clone();
    extra["negate"] = json!(true);
    let mut problems = String::new();
    for (filter, path) in [
        (json!({"match": "all", "rules": [title]}), None),
        (
            json!({"match": "all", "rules": [title], "not": true}),
            Some("not"),
        ),
        (
            json!({"match": "all", "rules": [title, extra]}),
            Some("rules[1].negate"),
        ),
        (
            json!({"match": "all", "groups": [{"match": "any", "rule": []}]}),
            Some("groups[0].rule"),
        ),
    ] {
        let view = json!({"libraryId": library, "name": "V", "query": {"filter": filter}});
        let saved = h.post("/api/v1/me/views", Some(&admin), view).await;
        for route in ["items", "items/ids", "items/genres"] {
            let uri = format!(
                "/api/v1/libraries/{library}/{route}?filter={}",
                encoded(&filter)
            );
            let listed = h.get(&uri, Some(&admin)).await;
            let Some(path) = path else {
                assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.text());
                assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
                continue;
            };
            let refused = saved.json_at(StatusCode::BAD_REQUEST);
            let message =
                |path: &str| format!("unknown field `{path}`: this request doesn't take it");
            assert_eq!(refused["message"], message(&format!("query.filter.{path}")));
            let problem = wrong(&listed, StatusCode::BAD_REQUEST, "bad_request").or_else(|| {
                let (said, wanted) = (listed.json(), message(&format!("filter.{path}")));
                (said["code"] != refused["code"] || said["message"] != wanted)
                    .then(|| said.to_string())
            });
            if let Some(problem) = problem {
                writeln!(problems, "{route}, {path}: {problem}").unwrap();
            }
        }
    }
    assert!(problems.is_empty(), "the query took these:\n{problems}");
}
