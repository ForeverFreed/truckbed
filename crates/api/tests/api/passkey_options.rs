//! The passkey options are the JSON of `webauthn-rs`, sent as it is, and the contract describes
//! them (`routes/account.rs`, `routes/security.rs`). These tests hold the description to what the
//! routes answer, both ways: a crate update that adds, drops or renames something fails here.

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use truckbed_db::accounts as stored;

use crate::accounts::{HOST, ORIGIN, SoftAuthenticator, harness};
use crate::common::{PASSWORD, user};
use crate::contract::{OPERATIONS, resolved};

const REGISTER: &str = "/api/v1/me/passkeys/start";
const SIGN_IN: &str = "/api/v1/auth/passkey/start";

/// The schema of what a route answers under `options`.
fn described_options(path: &str) -> &'static Value {
    let operation = OPERATIONS.iter().find(|o| o.path == path).unwrap();
    let answer = operation.json_answer(StatusCode::OK).unwrap();
    &resolved(answer)["properties"]["options"]
}

/// Answers compared with their schema.
#[derive(Default)]
struct Comparison {
    /// What an answer had and the schema doesn't allow, or the other way around.
    problems: Vec<String>,
    /// The fields and enum values that were in an answer.
    seen: BTreeSet<String>,
    /// The fields that were left out of an answer.
    left_out: BTreeSet<String>,
}

impl Comparison {
    fn add(&mut self, path: &str, schema: &'static Value, value: &Value) {
        let schema = resolved(schema);
        let kind = match value {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "integer",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        if schema["type"] != kind {
            let described = &schema["type"];
            self.problems
                .push(format!("{path} is {kind}, described as {described}"));
            return;
        }
        self.seen.insert(path.to_owned());
        if let Some(values) = schema["enum"].as_array() {
            self.seen.insert(format!("{path} = {value}"));
            if !values.contains(value) {
                self.problems
                    .push(format!("{path} is {value}, none of {values:?}"));
            }
        }
        for item in value.as_array().into_iter().flatten() {
            self.add(&format!("{path}[]"), &schema["items"], item);
        }
        let Some(fields) = value.as_object() else {
            return;
        };
        for (name, value) in fields {
            match schema["properties"].get(name) {
                Some(described) => self.add(&format!("{path}.{name}"), described, value),
                None => self
                    .problems
                    .push(format!("{path}.{name} isn't described: {value}")),
            }
        }
        for (name, _) in schema["properties"].as_object().into_iter().flatten() {
            if !fields.contains_key(name) {
                self.left_out.insert(format!("{path}.{name}"));
            }
        }
        for name in required(schema) {
            if !fields.contains_key(name) {
                self.problems
                    .push(format!("{path}.{name} is required and missing"));
            }
        }
    }

    /// Goes through the whole schema for what no answer had: a field or an enum value that isn't
    /// sent, and an optional field that always is.
    fn unused(&mut self, path: &str, schema: &'static Value) {
        let schema = resolved(schema);
        if !self.seen.contains(path) {
            self.problems.push(format!("{path} is never sent"));
            return;
        }
        for value in schema["enum"].as_array().into_iter().flatten() {
            if !self.seen.contains(&format!("{path} = {value}")) {
                self.problems
                    .push(format!("{path} is never sent as {value}"));
            }
        }
        if schema.get("items").is_some() {
            self.unused(&format!("{path}[]"), &schema["items"]);
        }
        for (name, described) in schema["properties"].as_object().into_iter().flatten() {
            let path = format!("{path}.{name}");
            if !required(schema).any(|r| r == name) && !self.left_out.contains(&path) {
                self.problems
                    .push(format!("{path} is always sent, described as optional"));
            }
            self.unused(&path, described);
        }
    }
}

fn required(schema: &Value) -> impl Iterator<Item = &str> {
    let names = schema["required"].as_array().into_iter().flatten();
    names.filter_map(Value::as_str)
}

#[tokio::test]
async fn the_contract_describes_the_options_the_routes_send() {
    let h = harness().await;
    let admin = h.admin().await;
    let (sam, token) = user(&h, &admin, "sam", json!({})).await;
    let browser = [("origin", ORIGIN), ("host", HOST)];
    let send = |uri, token, body| h.send(Method::POST, uri, token, Some(body), &browser);
    let register = async || {
        let body = json!({"password": PASSWORD});
        send(REGISTER, Some(&token), body).await.json_ok()
    };
    let second_step = async || {
        let challenge = h.login("sam", PASSWORD).await;
        let challenge = challenge.json_at(StatusCode::ACCEPTED);
        let body = json!({"mfaToken": challenge["mfaToken"]});
        send(SIGN_IN, None, body).await.json_ok()
    };

    let first = register().await;
    let credential = SoftAuthenticator::new().create(&first["options"]);
    let body = json!({"ceremony": first["ceremony"], "credential": credential});
    let added = send("/api/v1/me/passkeys/finish", Some(&token), body).await;
    added.json_at(StatusCode::CREATED);

    // Any passkey, then the account's own: one whose transports aren't known, and one with every
    // transport there is. The crate reads one it doesn't know as `unknown`.
    let any = send(SIGN_IN, None, json!({})).await.json_ok();
    let own = second_step().await;
    let transports = json!([
        "usb",
        "nfc",
        "ble",
        "internal",
        "hybrid",
        "test",
        "smart-card"
    ]);
    let db = &h.state.db;
    let key = stored::passkeys(db, sam).await.unwrap().remove(0);
    let mut credential: Value = serde_json::from_str(&key.credential).unwrap();
    assert_eq!(credential["cred"]["transports"], Value::Null);
    credential["cred"]["transports"] = transports;
    stored::passkey_used(db, key.id, Some(&credential.to_string()))
        .await
        .unwrap();
    let signing_in = [any, own, second_step().await];
    // A second passkey, which leaves out the first.
    let registering = [first, register().await];

    let mut compared = Comparison::default();
    for (path, answers) in [(REGISTER, &registering[..]), (SIGN_IN, &signing_in)] {
        let schema = described_options(path);
        for answer in answers {
            compared.add(path, schema, &answer["options"]);
        }
        compared.unused(path, schema);
    }
    let problems = compared.problems.join("\n");
    assert!(
        problems.is_empty(),
        "the options and the contract differ:\n{problems}"
    );
}
