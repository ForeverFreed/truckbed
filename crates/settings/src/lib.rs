//! The Nitrate settings registry.
//!
//! Every setting in Nitrate is declared exactly once, as a field on a [`SettingsSection`]
//! struct, and registered here. From that single declaration we get:
//!
//! * **layered loading**: built-in defaults < `nitrate.toml` < `NITRATE__SECTION__KEY` env vars;
//! * **validation**: unknown keys and bad values are errors that name the offending key;
//! * **a JSON Schema** of all sections, which the dashboard renders forms from (so a new
//!   setting appears in the UI without frontend work) and which is committed as
//!   `settings.schema.json` so changes show up in review.
//!
//! Field doc comments become the help text. Extra UI metadata uses schema extensions:
//!
//! ```ignore
//! /// Address and port to listen on.
//! #[schemars(extend("x-restart" = true))]
//! pub bind: String,
//! ```
//!
//! Known extensions: `x-restart` (change needs a restart), `x-secret` (never echo the value
//! back; reserved for e.g. SMTP passwords), `x-env` (added automatically: the env var name).
//!
//! Plugins will register sections described by a JSON Schema instead of a Rust type; the
//! registry stores schemas as JSON values so that can be added without changing callers.

use std::collections::BTreeMap;
use std::path::Path;

use figment::Figment;
use figment::providers::{Env, Format, Serialized, Toml};
use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

/// Prefix of environment variables that override settings: `NITRATE__SERVER__BIND`.
pub const ENV_PREFIX: &str = "NITRATE__";
/// Separator between section and key in environment variable names.
pub const ENV_SEPARATOR: &str = "__";

/// A group of related settings, stored under `[KEY]` in `nitrate.toml`.
///
/// Sections should use `#[serde(default, deny_unknown_fields)]`, so a partial section in the
/// file is filled from defaults and typos are reported instead of silently ignored.
pub trait SettingsSection:
    Serialize + DeserializeOwned + JsonSchema + Default + Send + Sync + 'static
{
    /// Table name in the config file and the second part of env var names. `snake_case`.
    const KEY: &'static str;
    /// Heading shown in the dashboard.
    const TITLE: &'static str;

    /// Cross-field validation beyond what the types already enforce.
    fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// The figment error is already in the message, so it is deliberately not a `#[source]`
    /// (that would print it twice in error chains).
    #[error("invalid settings: {0}")]
    Load(Box<figment::Error>),
    #[error("invalid settings in [{section}]: {message}")]
    Invalid {
        section: &'static str,
        message: String,
    },
    #[error("section [{0}] is registered twice")]
    Duplicate(&'static str),
    #[error("no settings section [{0}]")]
    UnknownSection(String),
    #[error("cannot store `{key}`: {message}")]
    Unsupported { key: String, message: String },
    #[error("the config file isn't valid TOML: {0}")]
    File(String),
    #[error("cannot write the config file: {0}")]
    Io(#[from] std::io::Error),
}

impl From<Box<figment::Error>> for SettingsError {
    fn from(error: Box<figment::Error>) -> Self {
        Self::Load(error)
    }
}

type Extract = fn(&Figment) -> Result<Value, SettingsError>;

struct Entry {
    title: &'static str,
    schema: Value,
    default: Value,
    extract: Extract,
}

/// All known settings sections. Build it once at startup, then [`load`](Self::load).
#[derive(Default)]
pub struct SettingsRegistry {
    sections: BTreeMap<&'static str, Entry>,
}

/// Result of loading settings: the validated values plus non-fatal warnings
/// (e.g. a section in the config file that nothing registered).
#[derive(Debug)]
pub struct Loaded {
    pub settings: Settings,
    pub warnings: Vec<String>,
}

/// Validated settings values, one JSON value per registered section.
#[derive(Debug, Clone)]
pub struct Settings {
    values: BTreeMap<&'static str, Value>,
}

impl SettingsRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a section. Panics on a duplicate key: that's a programming error.
    pub fn register<S: SettingsSection>(&mut self) -> &mut Self {
        self.try_register::<S>()
            .expect("duplicate settings section");
        self
    }

    pub fn try_register<S: SettingsSection>(&mut self) -> Result<&mut Self, SettingsError> {
        if self.sections.contains_key(S::KEY) {
            return Err(SettingsError::Duplicate(S::KEY));
        }
        let default = serde_json::to_value(S::default()).expect("settings default serializes");
        self.sections.insert(
            S::KEY,
            Entry {
                title: S::TITLE,
                schema: section_schema::<S>(),
                default,
                extract: extract_section::<S>,
            },
        );
        Ok(self)
    }

    /// Keys of all registered sections, sorted.
    pub fn keys(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.sections.keys().copied()
    }

    /// Defaults < config file (if it exists) < environment.
    pub fn layered(&self, config_file: Option<&Path>) -> Figment {
        let mut figment = self.defaults();
        if let Some(path) = config_file.filter(|p| p.is_file()) {
            figment = figment.merge(Toml::file_exact(path));
        }
        figment.merge(Env::prefixed(ENV_PREFIX).split(ENV_SEPARATOR))
    }

    /// Only the built-in defaults; merge further providers onto this.
    pub fn defaults(&self) -> Figment {
        let defaults: Map<String, Value> = self
            .sections
            .iter()
            .map(|(key, entry)| ((*key).to_owned(), entry.default.clone()))
            .collect();
        Figment::from(Serialized::defaults(Value::Object(defaults)))
    }

    /// Loads defaults, the config file and env vars, and validates every section.
    pub fn load(&self, config_file: Option<&Path>) -> Result<Loaded, SettingsError> {
        self.load_from(&self.layered(config_file))
    }

    /// Validates every registered section from an already-layered figment.
    pub fn load_from(&self, figment: &Figment) -> Result<Loaded, SettingsError> {
        let mut values = BTreeMap::new();
        for (key, entry) in &self.sections {
            values.insert(*key, (entry.extract)(figment)?);
        }

        let mut warnings = Vec::new();
        if let Ok(Value::Object(all)) = figment.extract::<Value>() {
            for key in all.keys() {
                if !self.sections.contains_key(key.as_str()) {
                    warnings.push(format!("ignoring unknown settings section [{key}]"));
                }
            }
        }

        Ok(Loaded {
            settings: Settings { values },
            warnings,
        })
    }

    /// Replaces values of `x-secret` settings with `"********"` (for display and export).
    pub fn redact(&self, mut values: Value) -> Value {
        if let Value::Object(sections) = &mut values {
            for (key, entry) in &self.sections {
                let (Some(Value::Object(section)), Some(Value::Object(props))) =
                    (sections.get_mut(*key), entry.schema.get("properties"))
                else {
                    continue;
                };
                for (field, schema) in props {
                    let secret = schema.get("x-secret") == Some(&Value::Bool(true));
                    if secret && section.get(field).is_some_and(|v| !v.is_null()) {
                        section.insert(field.clone(), Value::String("********".into()));
                    }
                }
            }
        }
        values
    }

    /// Settings set through environment variables, as `section.key`. Those win over the
    /// config file, so the dashboard shows them read-only.
    pub fn env_overrides(&self) -> Vec<String> {
        let mut keys: Vec<String> = std::env::vars()
            .filter_map(|(name, _)| {
                let rest = name.strip_prefix(ENV_PREFIX)?;
                let (section, key) = rest.split_once(ENV_SEPARATOR)?;
                let section = section.to_lowercase();
                self.sections
                    .contains_key(section.as_str())
                    .then(|| format!("{section}.{}", key.to_lowercase()))
            })
            .collect();
        keys.sort();
        keys
    }

    /// Writes section `key` of the config file: each field in `values` is set, and `null`
    /// removes it (back to the default). Other sections, fields and comments in the file are
    /// kept. A secret sent back as `"********"` keeps its saved value.
    ///
    /// The result (with environment variables on top) is validated before anything is
    /// written, so a bad value never reaches the file. Returns the settings the file now
    /// gives, which apply after a restart.
    pub fn save_section(
        &self,
        config_file: &Path,
        key: &str,
        values: &Map<String, Value>,
    ) -> Result<Loaded, SettingsError> {
        let entry = self
            .sections
            .get(key)
            .ok_or_else(|| SettingsError::UnknownSection(key.to_owned()))?;
        let text = match std::fs::read_to_string(config_file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        let mut doc: toml_edit::DocumentMut = text
            .parse()
            .map_err(|e: toml_edit::TomlError| SettingsError::File(e.to_string()))?;
        if !doc.contains_table(key) {
            doc.insert(key, toml_edit::Item::Table(toml_edit::Table::new()));
        }
        let table = doc[key]
            .as_table_mut()
            .ok_or_else(|| SettingsError::File(format!("[{key}] is not a table")))?;
        let props = entry.schema.get("properties");
        for (field, value) in values {
            let secret = props
                .and_then(|p| p.get(field))
                .and_then(|p| p.get("x-secret"))
                == Some(&Value::Bool(true));
            if secret && value.as_str() == Some("********") {
                continue;
            }
            match value {
                Value::Null => {
                    table.remove(field);
                }
                v => {
                    let item = toml_item(v).ok_or_else(|| SettingsError::Unsupported {
                        key: format!("{key}.{field}"),
                        message: "only strings, numbers, booleans and lists are stored".into(),
                    })?;
                    table.insert(field, item);
                }
            }
        }
        let new_text = doc.to_string();
        let figment = self
            .defaults()
            .merge(Toml::string(&new_text))
            .merge(Env::prefixed(ENV_PREFIX).split(ENV_SEPARATOR));
        let loaded = self.load_from(&figment)?;
        if let Some(dir) = config_file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = config_file.with_extension("toml.tmp");
        std::fs::write(&tmp, new_text)?;
        std::fs::rename(&tmp, config_file)?;
        Ok(loaded)
    }

    /// JSON Schema (draft 2020-12) describing every registered section.
    pub fn json_schema(&self) -> Value {
        let properties: Map<String, Value> = self
            .sections
            .iter()
            .map(|(key, entry)| {
                let mut schema = entry.schema.clone();
                if let Value::Object(obj) = &mut schema {
                    obj.insert("title".into(), Value::String(entry.title.into()));
                }
                ((*key).to_owned(), schema)
            })
            .collect();
        json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "Nitrate settings",
            "description": "Generated from the settings registry. Do not edit; run `dev/mf codegen`.",
            "type": "object",
            "additionalProperties": false,
            "properties": properties,
        })
    }
}

impl Settings {
    /// Typed access to a registered section.
    ///
    /// Panics if `S` was never registered, which is a programming error caught by the
    /// first test that touches the setting.
    pub fn get<S: SettingsSection>(&self) -> S {
        let value = self
            .values
            .get(S::KEY)
            .unwrap_or_else(|| panic!("settings section [{}] is not registered", S::KEY));
        serde_json::from_value(value.clone()).expect("validated settings deserialize")
    }

    /// The effective settings as one JSON object (for diagnostics and export).
    pub fn to_json(&self) -> Value {
        Value::Object(
            self.values
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.clone()))
                .collect(),
        )
    }
}

fn toml_item(value: &Value) -> Option<toml_edit::Item> {
    toml_value(value).map(toml_edit::Item::Value)
}

fn toml_value(value: &Value) -> Option<toml_edit::Value> {
    Some(match value {
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64()?.into(),
        },
        Value::String(s) => s.as_str().into(),
        Value::Array(items) => {
            let mut array = toml_edit::Array::new();
            for item in items {
                array.push(toml_value(item)?);
            }
            array.into()
        }
        Value::Null | Value::Object(_) => return None,
    })
}

fn extract_section<S: SettingsSection>(figment: &Figment) -> Result<Value, SettingsError> {
    let section: S = figment.extract_inner(S::KEY).map_err(Box::new)?;
    section
        .validate()
        .map_err(|message| SettingsError::Invalid {
            section: S::KEY,
            message,
        })?;
    Ok(serde_json::to_value(section).expect("settings serialize"))
}

fn section_schema<S: SettingsSection>() -> Value {
    let mut settings = SchemaSettings::draft2020_12();
    settings.inline_subschemas = true;
    let schema = settings.into_generator().into_root_schema_for::<S>();
    let mut value = serde_json::to_value(schema).expect("schema serializes");
    if let Value::Object(obj) = &mut value {
        obj.remove("$schema");
        obj.remove("title");
        if let Some(Value::Object(props)) = obj.get_mut("properties") {
            for (field, prop) in props.iter_mut() {
                if let Value::Object(prop) = prop {
                    let env = format!(
                        "{ENV_PREFIX}{}{ENV_SEPARATOR}{}",
                        S::KEY.to_uppercase(),
                        field.to_uppercase()
                    );
                    prop.insert("x-env".into(), Value::String(env));
                }
            }
        }
    }
    value
}

#[cfg(test)]
// figment's `Jail` closures return `figment::Error`, which is large; fine in tests.
#[allow(clippy::result_large_err)]
mod tests {
    use super::*;
    use figment::Jail;
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(default, deny_unknown_fields)]
    struct Demo {
        /// Port to listen on.
        #[schemars(extend("x-restart" = true))]
        port: u16,
        /// Friendly name.
        name: String,
    }

    impl Default for Demo {
        fn default() -> Self {
            Self {
                port: 8420,
                name: "demo".into(),
            }
        }
    }

    impl SettingsSection for Demo {
        const KEY: &'static str = "demo";
        const TITLE: &'static str = "Demo";

        fn validate(&self) -> Result<(), String> {
            if self.port == 0 {
                return Err("port must not be 0".into());
            }
            Ok(())
        }
    }

    fn registry() -> SettingsRegistry {
        let mut registry = SettingsRegistry::new();
        registry.register::<Demo>();
        registry
    }

    #[test]
    fn defaults_apply_without_file_or_env() {
        Jail::expect_with(|_| {
            let loaded = registry().load(None).unwrap();
            assert_eq!(loaded.settings.get::<Demo>(), Demo::default());
            assert!(loaded.warnings.is_empty());
            Ok(())
        });
    }

    #[test]
    fn file_then_env_override_in_order() {
        Jail::expect_with(|jail| {
            jail.create_file(
                "nitrate.toml",
                "[demo]\nport = 9000\nname = \"from-file\"\n",
            )?;
            jail.set_env("NITRATE__DEMO__NAME", "from-env");
            let path = jail.directory().join("nitrate.toml");
            let demo: Demo = registry().load(Some(&path)).unwrap().settings.get();
            assert_eq!(demo.port, 9000, "file overrides default");
            assert_eq!(demo.name, "from-env", "env overrides file");
            Ok(())
        });
    }

    #[test]
    fn partial_section_keeps_other_defaults() {
        Jail::expect_with(|jail| {
            jail.create_file("nitrate.toml", "[demo]\nname = \"x\"\n")?;
            let path = jail.directory().join("nitrate.toml");
            let demo: Demo = registry().load(Some(&path)).unwrap().settings.get();
            assert_eq!(demo.port, 8420);
            Ok(())
        });
    }

    #[test]
    fn unknown_field_is_an_error_naming_the_key() {
        Jail::expect_with(|jail| {
            jail.set_env("NITRATE__DEMO__PROT", "1");
            let err = registry().load(None).unwrap_err().to_string();
            assert!(err.contains("prot"), "{err}");
            Ok(())
        });
    }

    #[test]
    fn validation_errors_name_the_section() {
        Jail::expect_with(|jail| {
            jail.set_env("NITRATE__DEMO__PORT", "0");
            let err = registry().load(None).unwrap_err().to_string();
            assert!(
                err.contains("[demo]") && err.contains("port must not be 0"),
                "{err}"
            );
            Ok(())
        });
    }

    #[test]
    fn unknown_section_is_a_warning() {
        Jail::expect_with(|jail| {
            jail.create_file("nitrate.toml", "[nope]\nx = 1\n")?;
            let path = jail.directory().join("nitrate.toml");
            let loaded = registry().load(Some(&path)).unwrap();
            assert_eq!(loaded.warnings.len(), 1);
            assert!(loaded.warnings[0].contains("nope"));
            Ok(())
        });
    }

    #[test]
    fn schema_has_help_text_defaults_and_extensions() {
        let schema = registry().json_schema();
        let port = &schema["properties"]["demo"]["properties"]["port"];
        assert_eq!(port["description"], "Port to listen on.");
        assert_eq!(port["default"], 8420);
        assert_eq!(port["x-restart"], true);
        assert_eq!(port["x-env"], "NITRATE__DEMO__PORT");
        assert_eq!(schema["properties"]["demo"]["title"], "Demo");
    }

    #[test]
    fn save_section_validates_and_keeps_the_rest_of_the_file() {
        // Jail: env vars set by other tests (NITRATE__DEMO__*) must not leak in.
        Jail::expect_with(|_| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("nitrate.toml");
            std::fs::write(
                &path,
                "# my notes\n[demo]\nname = \"kept\"\n\n[other]\nx = 1\n",
            )
            .unwrap();
            let reg = registry();
            let set = |v: Value| v.as_object().unwrap().clone();

            let loaded = reg
                .save_section(&path, "demo", &set(json!({"port": 9001})))
                .unwrap();
            assert_eq!(
                loaded.settings.get::<Demo>(),
                Demo {
                    port: 9001,
                    name: "kept".into()
                }
            );
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(
                text.contains("# my notes") && text.contains("[other]"),
                "{text}"
            );

            // Invalid values are rejected and nothing is written.
            let err = reg
                .save_section(&path, "demo", &set(json!({"port": 0})))
                .unwrap_err();
            assert!(err.to_string().contains("port must not be 0"), "{err}");
            let err = reg
                .save_section(&path, "demo", &set(json!({"prot": 1})))
                .unwrap_err();
            assert!(err.to_string().contains("prot"), "{err}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            assert!(matches!(
                reg.save_section(&path, "nope", &Map::new()),
                Err(SettingsError::UnknownSection(_))
            ));

            // null: back to the default.
            let loaded = reg
                .save_section(&path, "demo", &set(json!({"name": null})))
                .unwrap();
            assert_eq!(loaded.settings.get::<Demo>().name, "demo");
            Ok(())
        });
    }

    #[test]
    fn duplicate_registration_is_rejected() {
        let mut registry = registry();
        assert!(matches!(
            registry.try_register::<Demo>(),
            Err(SettingsError::Duplicate("demo"))
        ));
    }
}
