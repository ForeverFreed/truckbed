//! Plugin settings: a small JSON Schema subset, the same one the dashboard renders forms
//! from for the server's own settings.
//!
//! A plugin's `settings` schema is an object whose `properties` are flat fields:
//! `string` (optionally with `enum`), `integer`, `number`, `boolean`, or an `array` of
//! strings. Each may have `title`, `description`, `default`, `minimum`/`maximum` (numbers),
//! and the dashboard extensions `x-secret` and `x-advanced`. Field names are `snake_case`,
//! so they work as config keys and environment variables.

use serde_json::{Map, Value};

const FIELD_KEYS: &[&str] = &[
    "type",
    "title",
    "description",
    "default",
    "enum",
    "minimum",
    "maximum",
    "items",
    "x-secret",
    "x-advanced",
];

/// Checks that a manifest's settings schema stays within the supported subset.
pub fn check_schema(schema: &Value) -> Result<(), String> {
    let obj = schema
        .as_object()
        .ok_or("the settings schema must be an object")?;
    if obj.get("type").and_then(Value::as_str) != Some("object") {
        return Err("the settings schema must have `\"type\": \"object\"`".into());
    }
    for key in obj.keys() {
        if !["type", "properties", "title", "description"].contains(&key.as_str()) {
            return Err(format!("settings schema: `{key}` isn't supported"));
        }
    }
    let props = properties(schema);
    if props.len() > 100 {
        return Err("settings schema: at most 100 settings".into());
    }
    for (name, prop) in props {
        if !is_field_name(name) {
            return Err(format!(
                "setting `{name}`: names are snake_case (lowercase letters, digits, `_`)"
            ));
        }
        let prop = prop
            .as_object()
            .ok_or_else(|| format!("setting `{name}` must be an object"))?;
        for key in prop.keys() {
            if !FIELD_KEYS.contains(&key.as_str()) {
                return Err(format!("setting `{name}`: `{key}` isn't supported"));
            }
        }
        let ty = prop.get("type").and_then(Value::as_str).unwrap_or_default();
        match ty {
            "string" | "integer" | "number" | "boolean" => {}
            "array" => {
                if prop
                    .get("items")
                    .and_then(|i| i.get("type"))
                    .and_then(Value::as_str)
                    != Some("string")
                {
                    return Err(format!(
                        "setting `{name}`: only lists of strings are supported"
                    ));
                }
            }
            _ => {
                return Err(format!(
                    "setting `{name}`: type must be string, integer, number, boolean or array"
                ));
            }
        }
        if let Some(choices) = prop.get("enum") {
            let ok = ty == "string"
                && choices
                    .as_array()
                    .is_some_and(|c| !c.is_empty() && c.iter().all(Value::is_string));
            if !ok {
                return Err(format!(
                    "setting `{name}`: `enum` must be a non-empty list of strings on a string"
                ));
            }
        }
        if let Some(default) = prop.get("default") {
            check_value(name, prop, default)
                .map_err(|e| format!("setting `{name}`: bad default: {e}"))?;
        }
    }
    Ok(())
}

/// Fills in defaults and checks `values` against the schema. Unknown fields are errors, so a
/// typo in the config file is reported rather than ignored. `null` means "the default".
pub fn resolve(schema: Option<&Value>, values: &Map<String, Value>) -> Result<Value, String> {
    let empty = Map::new();
    let props = schema.map(properties).unwrap_or(&empty);
    for name in values.keys() {
        if !props.contains_key(name) {
            return Err(format!("unknown setting `{name}`"));
        }
    }
    let mut out = Map::new();
    for (name, prop) in props {
        let prop = prop.as_object().expect("checked schema");
        let value = match values.get(name) {
            Some(Value::Null) | None => match prop.get("default") {
                Some(default) => default.clone(),
                None => empty_value(prop),
            },
            Some(value) => {
                let value = coerce(prop, value);
                check_value(name, prop, &value)?;
                value
            }
        };
        out.insert(name.clone(), value);
    }
    Ok(Value::Object(out))
}

/// Names of the `x-secret` settings.
pub fn secret_fields(schema: Option<&Value>) -> Vec<String> {
    schema
        .map(properties)
        .into_iter()
        .flatten()
        .filter(|(_, p)| p.get("x-secret") == Some(&Value::Bool(true)))
        .map(|(name, _)| name.clone())
        .collect()
}

fn properties(schema: &Value) -> &Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}

/// Environment variables arrive as strings; numbers and booleans in them are converted.
fn coerce(prop: &Map<String, Value>, value: &Value) -> Value {
    let Value::String(s) = value else {
        return value.clone();
    };
    match prop.get("type").and_then(Value::as_str) {
        Some("integer") => s
            .trim()
            .parse::<i64>()
            .map(Value::from)
            .unwrap_or(value.clone()),
        Some("number") => s
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(|n| serde_json::Number::from_f64(n).map(Value::Number))
            .unwrap_or(value.clone()),
        Some("boolean") => match s.trim() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => value.clone(),
        },
        _ => value.clone(),
    }
}

fn empty_value(prop: &Map<String, Value>) -> Value {
    match prop.get("type").and_then(Value::as_str) {
        Some("string") => prop
            .get("enum")
            .and_then(|c| c.get(0))
            .cloned()
            .unwrap_or(Value::String(String::new())),
        Some("boolean") => Value::Bool(false),
        Some("array") => Value::Array(vec![]),
        _ => Value::Null,
    }
}

fn check_value(name: &str, prop: &Map<String, Value>, value: &Value) -> Result<(), String> {
    let ty = prop.get("type").and_then(Value::as_str).unwrap_or_default();
    let ok = match ty {
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "array" => value
            .as_array()
            .is_some_and(|items| items.iter().all(Value::is_string)),
        _ => false,
    };
    if !ok {
        return Err(format!("`{name}` must be a {}", type_name(ty)));
    }
    if let Some(choices) = prop.get("enum").and_then(Value::as_array)
        && !choices.contains(value)
    {
        let list: Vec<&str> = choices.iter().filter_map(Value::as_str).collect();
        return Err(format!("`{name}` must be one of {}", list.join(", ")));
    }
    if let Some(n) = value.as_f64() {
        if let Some(min) = prop.get("minimum").and_then(Value::as_f64)
            && n < min
        {
            return Err(format!("`{name}` must be at least {min}"));
        }
        if let Some(max) = prop.get("maximum").and_then(Value::as_f64)
            && n > max
        {
            return Err(format!("`{name}` must be at most {max}"));
        }
    }
    Ok(())
}

fn type_name(ty: &str) -> &str {
    match ty {
        "string" => "text",
        "integer" => "whole number",
        "boolean" => "true or false",
        "array" => "list of text",
        other => other,
    }
}

fn is_field_name(s: &str) -> bool {
    s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": { "type": "string", "title": "URL", "default": "" },
                "token": { "type": "string", "x-secret": true },
                "count": { "type": "integer", "minimum": 1, "maximum": 10, "default": 3 },
                "mode": { "type": "string", "enum": ["fast", "slow"] },
                "on": { "type": "boolean" },
                "tags": { "type": "array", "items": { "type": "string" } },
            }
        })
    }

    #[test]
    fn defaults_fill_in_and_values_are_checked() {
        let s = schema();
        check_schema(&s).unwrap();
        let resolved = resolve(Some(&s), &Map::new()).unwrap();
        assert_eq!(
            resolved,
            json!({ "url": "", "token": "", "count": 3, "mode": "fast", "on": false, "tags": [] })
        );
        let values = json!({ "count": "7", "on": "true", "mode": "slow", "url": null });
        let resolved = resolve(Some(&s), values.as_object().unwrap()).unwrap();
        assert_eq!(
            (resolved["count"].clone(), resolved["on"].clone()),
            (json!(7), json!(true))
        );
        assert_eq!(resolved["url"], "");

        for (values, expected) in [
            (json!({ "count": 11 }), "at most 10"),
            (json!({ "count": "x" }), "whole number"),
            (json!({ "mode": "medium" }), "one of fast, slow"),
            (json!({ "tags": [1] }), "list of text"),
            (json!({ "nope": 1 }), "unknown setting"),
        ] {
            let err = resolve(Some(&s), values.as_object().unwrap()).unwrap_err();
            assert!(err.contains(expected), "{values}: {err}");
        }
        assert_eq!(secret_fields(Some(&s)), vec!["token".to_owned()]);
        assert_eq!(resolve(None, &Map::new()).unwrap(), json!({}));
    }

    #[test]
    fn unsupported_schemas_are_refused() {
        for (schema, expected) in [
            (json!({ "type": "string" }), "type\": \"object"),
            (json!({ "type": "object", "$defs": {} }), "isn't supported"),
            (
                json!({ "type": "object", "properties": { "Bad": { "type": "string" } } }),
                "snake_case",
            ),
            (
                json!({ "type": "object", "properties": { "a": { "type": "object" } } }),
                "type must be",
            ),
            (
                json!({ "type": "object", "properties": { "a": { "type": "array", "items": { "type": "integer" } } } }),
                "lists of strings",
            ),
            (
                json!({ "type": "object", "properties": { "a": { "type": "integer", "enum": [1] } } }),
                "enum",
            ),
            (
                json!({ "type": "object", "properties": { "a": { "type": "integer", "default": "x" } } }),
                "bad default",
            ),
            (
                json!({ "type": "object", "properties": { "a": { "type": "string", "pattern": "x" } } }),
                "`pattern` isn't supported",
            ),
        ] {
            let err = check_schema(&schema).unwrap_err();
            assert!(err.contains(expected), "{schema}: {err}");
        }
    }
}
