//! The errors every route has in common, checked against the contract: the tests walk the
//! operations of the OpenAPI document, so a route added to the router is covered with it.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::LazyLock;

use axum::body::Body;
use axum::http::{Method, StatusCode, header};
use serde_json::{Value, json};

use crate::common::{Harness, Resp, movie, role, start, user, with_files};

/// The contract, as `openapi.json` holds it.
static DOCUMENT: LazyLock<Value> =
    LazyLock::new(|| serde_json::to_value(truckbed_api::openapi()).unwrap());

pub struct Operation {
    pub method: Method,
    /// The path with its parameters in braces.
    pub path: &'static str,
    spec: &'static Value,
}

/// Every operation of the contract.
pub static OPERATIONS: LazyLock<Vec<Operation>> = LazyLock::new(|| {
    let mut operations = Vec::new();
    for (path, methods) in DOCUMENT["paths"].as_object().unwrap() {
        for (method, spec) in methods.as_object().unwrap() {
            operations.push(Operation {
                method: Method::from_bytes(method.to_uppercase().as_bytes()).unwrap(),
                path,
                spec,
            });
        }
    }
    operations
});

impl Operation {
    pub fn name(&self) -> String {
        format!("{} {}", self.method, self.path)
    }

    /// Its parameters in `place` (`path`, `query`), each with its schema.
    fn params(&self, place: &str) -> Vec<(&'static str, &'static Value)> {
        let params = self.spec["parameters"].as_array();
        params
            .into_iter()
            .flatten()
            .filter(|p| p["in"] == place)
            .map(|p| (p["name"].as_str().unwrap(), resolved(&p["schema"])))
            .collect()
    }

    /// The schema of its JSON body, if it takes one.
    pub fn json_body(&self) -> Option<&'static Value> {
        self.spec["requestBody"]["content"]
            .get("application/json")
            .map(|c| &c["schema"])
    }

    /// The schema of its JSON answer with this status, if it has one.
    pub fn json_answer(&self, status: StatusCode) -> Option<&'static Value> {
        self.spec["responses"][status.as_str()]["content"]
            .get("application/json")
            .map(|c| &c["schema"])
    }

    /// It takes a body that isn't JSON: a file as it is.
    fn raw_body(&self) -> bool {
        self.spec.get("requestBody").is_some() && self.json_body().is_none()
    }

    /// Its path with `value` for the parameter `name` and, for the others, one that names
    /// something in the walk's server or could.
    pub fn uri(&self, name: &str, value: &str) -> String {
        let mut uri = self.path.to_owned();
        for (param, schema) in self.params("path") {
            let value = if param == name {
                value.to_owned()
            } else {
                text_of(&example(schema))
            };
            uri = uri.replace(&format!("{{{param}}}"), &value);
        }
        uri
    }
}

/// Where a plugin answers for itself, with any status it likes: no list of statuses holds.
const PLUGIN_ROUTE: &str = "/api/v1/plugins/{id}/http/{path}";

/// What any route can answer, described once in the document's introduction: 405, 413, 415
/// and 500.
const GENERIC: [StatusCode; 4] = [
    StatusCode::METHOD_NOT_ALLOWED,
    StatusCode::PAYLOAD_TOO_LARGE,
    StatusCode::UNSUPPORTED_MEDIA_TYPE,
    StatusCode::INTERNAL_SERVER_ERROR,
];

/// Fails the test when the contract doesn't list `status` for the operation that answered.
/// [`Harness`] calls this for every response. Paths the contract doesn't have (the web UI's,
/// unknown ones) are left alone.
pub fn check_status(method: &Method, uri: &str, status: StatusCode) {
    let path = uri.split('?').next().unwrap_or_default();
    let paths = DOCUMENT["paths"].as_object().unwrap();
    let Some(template) = template_of(path, paths.keys().map(String::as_str)) else {
        return;
    };
    if template == PLUGIN_ROUTE || GENERIC.contains(&status) {
        return;
    }
    // The router answers HEAD with the GET handler.
    let served = if method == Method::HEAD {
        &Method::GET
    } else {
        method
    };
    let responses = &paths[template][served.as_str().to_lowercase()]["responses"];
    assert!(
        responses.get(status.as_str()).is_some(),
        "{method} {template} answered {status}, which its `#[utoipa::path]` doesn't list"
    );
}

/// The one of `templates` a path belongs to, chosen as the router does: from left to right, a
/// segment's own name comes before a parameter.
fn template_of<'a>(path: &str, templates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let is_param = |segment: &str| segment.starts_with('{');
    let path: Vec<&str> = path.split('/').collect();
    templates
        .filter(|template| {
            let segments: Vec<&str> = template.split('/').collect();
            // The last parameter of a plugin's route takes the rest of the path.
            let rest = *template == PLUGIN_ROUTE && path.len() > segments.len();
            (rest || path.len() == segments.len())
                && segments.iter().zip(&path).all(|(segment, sent)| {
                    segment == sent || (is_param(segment) && !sent.is_empty())
                })
        })
        .min_by_key(|template| template.split('/').map(is_param).collect::<Vec<_>>())
}

#[test]
fn a_path_belongs_to_the_most_exact_template() {
    let templates = [
        "/api/v1/users/{id}",
        "/api/v1/users/me",
        "/api/v1/users/{id}/{part}",
        "/api/v1/users/{id}/avatar",
        "/api/v1/users/me/{part}",
        PLUGIN_ROUTE,
        "/api/v1/plugins/{id}",
        "/api/v1/plugins/{id}/tasks/{task}",
    ];
    for (path, template) in [
        ("/api/v1/users/me", Some("/api/v1/users/me")),
        ("/api/v1/users/1", Some("/api/v1/users/{id}")),
        ("/api/v1/users/mes", Some("/api/v1/users/{id}")),
        ("/api/v1/users/1/avatar", Some("/api/v1/users/{id}/avatar")),
        ("/api/v1/users/1/other", Some("/api/v1/users/{id}/{part}")),
        ("/api/v1/users/me/avatar", Some("/api/v1/users/me/{part}")),
        ("/api/v1/users/", None),
        ("/api/v1/users", None),
        ("/api/v1/users/1/", None),
        ("/api/v1/users/1/avatar/x", None),
        ("/api/v1/plugins/p/http/a", Some(PLUGIN_ROUTE)),
        ("/api/v1/plugins/p/http/a/b/c", Some(PLUGIN_ROUTE)),
        ("/api/v1/plugins/p/http", None),
        (
            "/api/v1/plugins/p/tasks/http",
            Some("/api/v1/plugins/{id}/tasks/{task}"),
        ),
        ("/api/v1/plugins/http", Some("/api/v1/plugins/{id}")),
        ("/library/1", None),
    ] {
        assert_eq!(template_of(path, templates.into_iter()), template, "{path}");
        let reversed = templates.into_iter().rev();
        assert_eq!(
            template_of(path, reversed),
            template,
            "{path}, listed the other way"
        );
    }
}

#[test]
#[should_panic(expected = "GET /api/v1/items/{id} answered 418")]
fn a_status_the_contract_does_not_list_fails_the_test_that_got_it() {
    check_status(&Method::GET, "/library/1", StatusCode::IM_A_TEAPOT);
    check_status(
        &Method::GET,
        "/api/v1/plugins/p/http/a/b",
        StatusCode::IM_A_TEAPOT,
    );
    check_status(
        &Method::DELETE,
        "/api/v1/items/1",
        StatusCode::METHOD_NOT_ALLOWED,
    );
    check_status(&Method::HEAD, "/api/v1/items/1?x=/y", StatusCode::OK);
    check_status(&Method::GET, "/api/v1/items/1", StatusCode::IM_A_TEAPOT);
}

/// A schema, with a reference followed.
pub fn resolved(schema: &'static Value) -> &'static Value {
    match schema["$ref"].as_str() {
        Some(reference) => resolved(DOCUMENT.pointer(&reference[1..]).unwrap()),
        None => schema,
    }
}

/// The smallest value a schema takes: only the required fields, the first choice, 1 for a
/// number (the id of the first thing made) and "x" for a text.
pub fn example(schema: &'static Value) -> Value {
    let schema = resolved(schema);
    for choices in ["oneOf", "anyOf", "allOf"] {
        if let Some(choices) = schema[choices].as_array() {
            return example(&choices[0]);
        }
    }
    if let Some(values) = schema["enum"].as_array() {
        return values[0].clone();
    }
    let kind = match &schema["type"] {
        Value::Array(kinds) => &kinds[0],
        kind => kind,
    };
    match kind.as_str().unwrap_or_default() {
        "integer" | "number" => json!(1),
        "boolean" => json!(false),
        "string" => json!("x"),
        "array" => json!([example(&schema["items"])]),
        _ => {
            let required = schema["required"].as_array();
            let fields = required.into_iter().flatten().map(|name| {
                let name = name.as_str().unwrap();
                (name.to_owned(), example(&schema["properties"][name]))
            });
            Value::Object(fields.collect())
        }
    }
}

fn text_of(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// What the contract promises whatever the tests reach: the errors that follow from what an
/// operation takes, each with the API's error body.
#[test]
fn every_operation_lists_the_errors_its_request_can_cause() {
    let mut missing = String::new();
    for operation in OPERATIONS.iter() {
        let name = operation.name();
        let responses = operation.spec["responses"].as_object().unwrap();
        let open = operation.spec["security"]
            .as_array()
            .is_some_and(Vec::is_empty);
        // A plugin reads its own body and query.
        let read = operation.path != PLUGIN_ROUTE
            && (operation.spec.get("requestBody").is_some()
                || !operation.params("query").is_empty());
        for (status, needed) in [
            ("400", read),
            ("401", !open),
            ("403", !open),
            ("404", !operation.params("path").is_empty()),
        ] {
            if needed && !responses.contains_key(status) {
                writeln!(missing, "{name}: {status}").unwrap();
            }
        }
        let errors = responses.iter().filter(|(s, _)| s.starts_with(['4', '5']));
        for (status, response) in errors {
            let schema = &response["content"]["application/json"]["schema"]["$ref"];
            if schema != "#/components/schemas/ApiErrorBody" {
                writeln!(missing, "{name}: {status} without the error body").unwrap();
            }
        }
    }
    assert!(missing.is_empty(), "the contract leaves out:\n{missing}");
}

/// Files are served with what a player or a browser asks of them: a part, or nothing when its
/// copy is current. What can't be served as asked is an error like any other, with the file's
/// length where the range was wrong. [`check_status`] holds each answer to the contract. The
/// files of a conversion need the real ffmpeg: `flows.rs` has them.
#[tokio::test]
async fn files_answer_ranges_and_conditions() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, item) = movie(&h, "Heat").await;
    let (file, subtitle) = with_files(&h, item, b"0123456789").await;
    let session = start(&h, &admin, item, None).await;
    for uri in [
        format!("/api/v1/items/{item}/stream?session={session}"),
        format!("/api/v1/items/{item}/images/poster"),
        format!("/api/v1/items/{item}/images/poster?maxWidth=160"),
        format!("/api/v1/items/{item}/files/{file}/subtitles/x{subtitle}.vtt"),
    ] {
        file_answers(&h, &admin, &uri).await;
    }
}

/// Asks for the file at `uri` whole, in part and on conditions, with GET and with HEAD.
pub async fn file_answers(h: &Harness, token: &str, uri: &str) {
    const PAST: &str = "Mon, 01 Jan 2001 00:00:00 GMT";
    const FUTURE: &str = "Fri, 01 Jan 2100 00:00:00 GMT";
    let whole = h.get(uri, Some(token)).await;
    assert_eq!(whole.status, StatusCode::OK, "{uri}: {}", whole.text());
    let length = whole.body.len();
    let etag = whole.headers[header::ETAG].to_str().unwrap();
    let beyond = format!("bytes={length}-");
    for method in [Method::GET, Method::HEAD] {
        let ask = async |name: &str, value: &str| {
            let asked = [(name, value)];
            h.send(method.clone(), uri, Some(token), None, &asked).await
        };
        let head = method == Method::HEAD;
        let part = ask("range", "bytes=2-4").await;
        assert_eq!(part.status, StatusCode::PARTIAL_CONTENT, "{method} {uri}");
        let expected: &[u8] = if head { b"" } else { &whole.body[2..5] };
        assert_eq!(part.body, expected, "{method} {uri}");
        for (name, value) in [("if-modified-since", FUTURE), ("if-none-match", etag)] {
            let current = ask(name, value).await;
            assert_eq!(current.status, StatusCode::NOT_MODIFIED, "{method} {uri}");
            assert_eq!(current.text(), "", "{method} {uri}, {name}");
            assert_eq!(current.headers[header::ETAG], etag, "{method} {uri}");
        }

        for (name, value, status, code) in [
            (
                "if-unmodified-since",
                PAST,
                StatusCode::PRECONDITION_FAILED,
                "precondition_failed",
            ),
            (
                "if-match",
                "\"another\"",
                StatusCode::PRECONDITION_FAILED,
                "precondition_failed",
            ),
            (
                "range",
                &beyond,
                StatusCode::RANGE_NOT_SATISFIABLE,
                "range_not_satisfiable",
            ),
            (
                "range",
                "bytes=0-1,3-4",
                StatusCode::RANGE_NOT_SATISFIABLE,
                "range_not_satisfiable",
            ),
        ] {
            let refused = ask(name, value).await;
            let what = format!("{method} {uri}, {name}: {value}");
            assert_eq!(refused.status, status, "{what}: {}", refused.text());
            if head {
                assert_eq!(refused.text(), "", "{what}");
            } else {
                assert_eq!(wrong(&refused, status, code), None, "{what}");
            }
            // An answer to this request only, whatever the file's own may be kept for.
            assert_eq!(refused.headers.get(header::CACHE_CONTROL), None, "{what}");
            if status == StatusCode::RANGE_NOT_SATISFIABLE {
                let range = format!("bytes */{length}");
                assert_eq!(refused.headers[header::CONTENT_RANGE], range, "{what}");
                assert_eq!(refused.headers[header::ACCEPT_RANGES], "bytes", "{what}");
                assert_eq!(refused.headers[header::ETAG], etag, "{what}");
                let modified = &whole.headers[header::LAST_MODIFIED];
                assert_eq!(refused.headers[header::LAST_MODIFIED], modified, "{what}");
            }
        }
    }
}

/// A file that is there and can't be opened is the server's trouble, said like any other.
#[cfg(unix)]
#[tokio::test]
async fn a_file_that_cannot_be_opened_is_an_internal_error() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, item) = movie(&h, "Heat").await;
    let (file, _) = with_files(&h, item, b"0123456789").await;
    let circle = h.media.path().join("circle.mp4");
    std::os::unix::fs::symlink(&circle, &circle).unwrap();
    truckbed_db::sqlx::query("UPDATE media_files SET path = ? WHERE id = ?")
        .bind(circle.to_str().unwrap())
        .bind(file)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let session = start(&h, &admin, item, None).await;
    let uri = format!("/api/v1/items/{item}/stream?session={session}");
    let answer = h.get(&uri, Some(&admin)).await;
    let status = StatusCode::INTERNAL_SERVER_ERROR;
    assert_eq!(wrong(&answer, status, "internal"), None);
    assert!(!answer.text().contains("circle"), "{}", answer.text());
}

/// What is wrong with an answer that must be this error in the API's error body; `None` when
/// nothing is.
pub fn wrong(r: &Resp, status: StatusCode, code: &str) -> Option<String> {
    let json = r
        .headers
        .get(header::CONTENT_TYPE)
        .is_some_and(|t| t == "application/json");
    let body: Value = serde_json::from_slice(&r.body).unwrap_or_default();
    let message = body["message"].as_str().unwrap_or_default();
    let right = r.status == status && json && body["code"] == code && !message.is_empty();
    (!right).then(|| {
        let text: String = r.text().chars().take(160).collect();
        format!("wanted {status} `{code}`, got {} {text:?}", r.status)
    })
}

/// The operations [`requests_no_handler_can_read_get_the_error_body`] sends nothing to, each
/// with the reason.
const NOT_WALKED: [(&str, &str); 5] = {
    const PLUGIN: &str = "a plugin's own route: it takes every method, any query and any body; \
         its size limit needs a running plugin and is checked in `plugins.rs`";
    [
        ("DELETE /api/v1/plugins/{id}/http/{path}", PLUGIN),
        ("GET /api/v1/plugins/{id}/http/{path}", PLUGIN),
        ("PATCH /api/v1/plugins/{id}/http/{path}", PLUGIN),
        ("POST /api/v1/plugins/{id}/http/{path}", PLUGIN),
        ("PUT /api/v1/plugins/{id}/http/{path}", PLUGIN),
    ]
};

/// The largest body an operation takes, and the code of its answer to a larger one.
fn body_limit(operation: &Operation) -> (usize, &'static str) {
    match operation.name().as_str() {
        "PUT /api/v1/system/logo" => (truckbed_api::branding::MAX_LOGO_BYTES, "logo_too_large"),
        "POST /api/v1/plugins" => (truckbed_plugin_host::MAX_PLUGIN_BYTES, "payload_too_large"),
        // axum's default.
        _ => (2 << 20, "payload_too_large"),
    }
}

/// A body, query, path or method the server can't read is answered with the API's error body
/// on every route, and never with 422.
#[tokio::test]
async fn requests_no_handler_can_read_get_the_error_body() {
    const JSON: &[(&str, &str)] = &[("content-type", "application/json")];
    const TEXT: &[(&str, &str)] = &[("content-type", "text/plain")];
    const NO_SUCH_ID: &str = "999999999";
    let h = Harness::new().await;
    let admin = h.admin().await;
    let auth = Some(admin.as_str());
    // The ids an `example` holds name something: user, library and item 1.
    assert_eq!(movie(&h, "Heat").await, (1, 1));

    let mut failures = String::new();
    let mut failing = BTreeSet::new();
    let mut skipped = Vec::new();
    for operation in OPERATIONS.iter() {
        let name = operation.name();
        if NOT_WALKED.iter().any(|(skip, _)| *skip == name) {
            skipped.push(name);
            continue;
        }
        let mut report = |case: &str, problem: Option<String>| {
            if let Some(problem) = problem {
                writeln!(failures, "{name}, {case}: {problem}").unwrap();
                failing.insert(name.clone());
            }
        };
        let method = &operation.method;
        let uri = operation.uri("", "");
        let send = async |uri: &str, body: Vec<u8>, extra: &[(&str, &str)]| {
            h.send_body(method.clone(), uri, auth, Body::from(body), extra)
                .await
        };

        let body = operation
            .json_body()
            .map(|schema| example(schema).to_string());
        if let Some(body) = &body {
            for (case, body) in [
                ("malformed JSON", "{\"a\":"),
                ("an array", "[]"),
                ("no body", ""),
            ] {
                let r = send(&uri, body.into(), JSON).await;
                report(case, wrong(&r, StatusCode::BAD_REQUEST, "bad_request"));
            }
            let r = send(&uri, body.clone().into(), TEXT).await;
            let status = StatusCode::UNSUPPORTED_MEDIA_TYPE;
            report(
                "JSON as text/plain",
                wrong(&r, status, "unsupported_media_type"),
            );
        }
        if body.is_some() || operation.raw_body() {
            let (limit, code) = body_limit(operation);
            let r = send(&uri, vec![b' '; limit + 1], JSON).await;
            report(
                "a body over the limit",
                wrong(&r, StatusCode::PAYLOAD_TOO_LARGE, code),
            );
            let r = send(&uri, vec![b' '; limit], JSON).await;
            let refused = r.status == StatusCode::PAYLOAD_TOO_LARGE;
            report("a body at the limit", refused.then(|| "refused".to_owned()));
        }

        for (param, schema) in operation.params("query") {
            // Every text fits a text, but one given twice doesn't.
            let query = if schema["type"] == "string" && schema.get("enum").is_none() {
                format!("{param}=a&{param}=b")
            } else {
                format!("{param}=not-a-value")
            };
            let r = send(&format!("{uri}?{query}"), vec![], &[]).await;
            report(&query, wrong(&r, StatusCode::BAD_REQUEST, "bad_request"));
        }

        for (param, schema) in operation.params("path") {
            let body = || body.clone().unwrap_or_default().into_bytes();
            let r = send(&operation.uri(param, "%FF"), body(), JSON).await;
            report(
                &format!("{param}=%FF"),
                wrong(&r, StatusCode::NOT_FOUND, "not_found"),
            );
            // One that names nothing: an unused id, or a picture the item doesn't have.
            let unknown = match (schema["type"].as_str(), schema.get("enum")) {
                (_, Some(names)) => text_of(&names[0]),
                (Some("integer"), None) => NO_SUCH_ID.to_owned(),
                _ => continue,
            };
            let unread = send(&operation.uri(param, "abc"), body(), JSON).await;
            let unknown = send(&operation.uri(param, &unknown), body(), JSON).await;
            let problem = wrong(&unread, StatusCode::NOT_FOUND, "not_found").or_else(|| {
                (unread.body != unknown.body).then(|| {
                    format!(
                        "{:?} but an unknown one {:?}",
                        unread.text(),
                        unknown.text()
                    )
                })
            });
            report(&format!("{param}=abc"), problem);
        }

        let served = &DOCUMENT["paths"][operation.path];
        let other = [
            Method::DELETE,
            Method::PATCH,
            Method::PUT,
            Method::POST,
            Method::GET,
        ]
        .into_iter()
        .find(|m| served.get(m.as_str().to_lowercase()).is_none())
        .unwrap_or(Method::TRACE);
        let r = h
            .send_body(other.clone(), &uri, auth, Body::empty(), &[])
            .await;
        let allow = r
            .headers
            .get(header::ALLOW)
            .map_or("", |a| a.to_str().unwrap());
        let problem =
            wrong(&r, StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed").or_else(|| {
                (!allow.split(',').any(|m| m == method.as_str()))
                    .then(|| format!("Allow: {allow:?}"))
            });
        report(&format!("the method {other}"), problem);
    }
    let not_walked: Vec<_> = NOT_WALKED
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    skipped.sort();
    assert_eq!(
        skipped, not_walked,
        "the list names operations the contract has"
    );
    assert!(
        failures.is_empty(),
        "{} of {} operations fail:\n{failures}",
        failing.len(),
        OPERATIONS.len(),
    );
}

/// Who is asking is settled before what they sent is looked at: an unreadable path, query or
/// body tells a caller who may not use the route nothing.
#[tokio::test]
async fn an_unreadable_request_is_refused_for_who_sent_it_first() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let nothing = role(
        &h,
        &admin,
        json!({"name": "Nothing", "allLibraries": true, "playlists": false}),
    )
    .await;
    let (_, sam) = user(&h, &admin, "sam", json!({"roleId": nothing})).await;
    let session = [
        (Method::PUT, "/api/v1/auth/password"),
        (Method::GET, "/api/v1/items/abc"),
        (Method::GET, "/api/v1/items/latest?limit=x"),
        (Method::PUT, "/api/v1/me/avatar"),
    ];
    let role = [
        // A permission, playlists.
        (Method::POST, "/api/v1/roles"),
        (Method::DELETE, "/api/v1/roles/abc"),
        (Method::GET, "/api/v1/system/logs?limit=x"),
        (Method::POST, "/api/v1/plugins"),
        (Method::POST, "/api/v1/playlists"),
    ];
    let send = async |method: &Method, uri: &str, auth: Option<&str>| {
        let extra = [("content-type", "application/json")];
        // Not JSON, and over every limit but a plugin's.
        let body = Body::from(vec![b'{'; (2 << 20) + 1]);
        h.send_body(method.clone(), uri, auth, body, &extra).await
    };
    for (method, uri) in session.iter().chain(&role) {
        let r = send(method, uri, None).await;
        let problem = wrong(&r, StatusCode::UNAUTHORIZED, "unauthorized");
        assert_eq!(problem, None, "{method} {uri}, signed out");
    }
    for (method, uri) in &role {
        let r = send(method, uri, Some(&sam)).await;
        let problem = wrong(&r, StatusCode::FORBIDDEN, "forbidden");
        assert_eq!(problem, None, "{method} {uri}, without the permission");
    }
}

/// A path under `/api` that no route has is the JSON 404 for every method, wherever it stops
/// matching a route; other paths are left to the web UI.
#[tokio::test]
async fn unknown_api_paths_are_a_json_404() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    for uri in [
        "/api",
        "/api/",
        "/api/v1",
        "/api/v1/",
        "/api/v2/items",
        "/api/v1/nope",
        "/api/v1/items",
        "/api/v1/items/1/",
        "/api/v1/items/1/nope",
        "/api/v1/items/1/played/nope",
        "/api/v1/plugins/x/http",
    ] {
        for method in [Method::GET, Method::POST, Method::DELETE] {
            for auth in [None, Some(admin.as_str())] {
                let r = h.send(method.clone(), uri, auth, None, &[]).await;
                let problem = wrong(&r, StatusCode::NOT_FOUND, "not_found");
                assert_eq!(problem, None, "{method} {uri}");
                assert_eq!(r.json()["message"], "endpoint not found");
            }
        }
    }
    let ui = h.get("/library/1", None).await;
    assert_eq!((ui.status, ui.text().as_str()), (StatusCode::NOT_FOUND, ""));
}
