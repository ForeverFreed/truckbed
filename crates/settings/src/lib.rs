//! The TruckBed settings registry.
//!
//! Every setting in TruckBed is declared exactly once, as a field on a [`SettingsSection`]
//! struct, and registered here. From that single declaration we get:
//!
//! * **layered loading**: built-in defaults < `truckbed.toml` < `TRUCKBED__SECTION__KEY` env vars;
//! * **validation**: a bad value is an error that names its key, and so is a key no section has
//!   when it comes with a save or an import. In the config file or the environment such a key
//!   is left out and listed ([`UnknownKey`]). A section can check more when a value is saved
//!   ([`SettingsSection::check_save`]);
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
//! Known extensions:
//! * `x-restart`: the change applies after a restart;
//! * `x-rescan`: titles already in the libraries only pick the change up when their
//!   metadata is refreshed (new titles get it straight away);
//! * `x-secret`: never echo the value back (API keys, passwords);
//! * `x-secret-for`: on a secret, the settings of its section that say where it is sent. A save
//!   that changes one of them has to bring the secret again, or clear it
//!   ([`SettingsError::SecretRequired`]). A secret an environment variable sets has to be
//!   brought as it is set, and isn't written ([`SettingsError::SecretFromEnvironment`]);
//! * `x-advanced`: shown under the collapsed "Advanced" section of its page;
//! * `x-category`: the dashboard page the setting appears on (`general`, `libraries`, `users`,
//!   `transcoding`, `playback`, `networking`, `logs`). Defaults to the section's [`SettingsSection::CATEGORY`];
//! * `x-docs`: a "Learn more" link. A relative value (`settings.md#anchor`) is resolved
//!   against [`DOCS_BASE`];
//! * `x-env` (added automatically): the environment variable that overrides it.
//!
//! A section carries `x-category` too, and `x-area`: the [`SettingsArea`] a role needs to see
//! and change it ([`SettingsSection::AREA`]).
//!
//! The first doc paragraph is the description shown under the field, so keep it to one
//! plain-language sentence; line breaks inside a paragraph are joined.
//!
//! Plugin settings live in the same file, under `[plugin.<id>]`, and come from the
//! environment the same way (`TRUCKBED__PLUGIN__<ID>__<KEY>`). Their schemas are only known
//! at runtime, so the registry stores those tables without validating them
//! ([`reserve`](SettingsRegistry::reserve)); the plugin host checks them.

use std::collections::BTreeMap;
use std::path::Path;

use figment::Figment;
use figment::providers::{Env, Format, Serialized, Toml};
use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use truckbed_core::constant_time_eq;
use truckbed_core::model::SettingsArea;

/// Prefix of environment variables that override settings: `TRUCKBED__SERVER__BIND`.
pub const ENV_PREFIX: &str = "TRUCKBED__";
/// Separator between section and key in environment variable names.
pub const ENV_SEPARATOR: &str = "__";
/// Relative `x-docs` links are resolved against this.
pub const DOCS_BASE: &str = "https://github.com/ForeverFreed/truckbed/blob/main/docs/";
/// What secret values are replaced with when shown or exported.
pub const MASK: &str = "********";

/// A group of related settings, stored under `[KEY]` in `truckbed.toml`.
///
/// Sections should use `#[serde(default, deny_unknown_fields)]`, so a partial section in the
/// file is filled from defaults and a save or an import with a mistyped key is refused.
pub trait SettingsSection:
    Serialize + DeserializeOwned + JsonSchema + Default + Send + Sync + 'static
{
    /// Table name in the config file and the second part of env var names. `snake_case`.
    const KEY: &'static str;
    /// Heading shown in the dashboard.
    const TITLE: &'static str;
    /// Who may see and change the section: roles that hold this area.
    const AREA: SettingsArea;
    /// Dashboard page of the section's settings; fields can override it with `x-category`.
    const CATEGORY: &'static str = "general";

    /// Cross-field validation beyond what the types already enforce. It runs whenever the
    /// settings are loaded, so what it refuses stops the server from starting.
    fn validate(&self) -> Result<(), String> {
        Ok(())
    }

    /// Checks made only when settings are saved or imported, never when they're loaded: ones
    /// that touch the disk, and ones for values the server can start without. `fields` holds
    /// what this save sets, so a value that went bad since doesn't refuse a save of another
    /// one. The error names the field. May block.
    fn check_save(&self, _fields: &Map<String, Value>) -> Result<(), String> {
        Ok(())
    }

    /// Keys the section no longer has, which an older config file (or an environment
    /// variable) may still set. At load, [`upgrade`](Self::upgrade) moves their values onto
    /// the keys that replaced them; the next save of the section writes those keys to the
    /// file and drops the retired ones.
    const RETIRED: &'static [&'static str] = &[];

    /// Moves the values of [`RETIRED`](Self::RETIRED) keys onto the keys that replaced them.
    /// `values` holds only what the config file and environment set (no defaults), so a key
    /// that is set can be told from one that isn't: a set key wins over a retired one.
    /// Returns a warning for each retired key found. The retired keys are removed after.
    fn upgrade(_values: &mut Map<String, Value>) -> Vec<String> {
        Vec::new()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// What figment says, without the values of secrets (see [`load_error`]).
    #[error("invalid settings: {0}")]
    Load(String),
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
    #[error("invalid settings in [{table}]: {message}")]
    InvalidTable { table: String, message: String },
    /// The save works only together with the environment variables set here.
    #[error(
        "the config file would stop the server from starting once its environment variables are \
         removed: {0}"
    )]
    NeedsEnvironment(Box<SettingsError>),
    /// The save changes a setting that says where a saved secret goes (`x-secret-for`).
    #[error(
        "[{section}] {changed} changed, and the saved {secret} was entered for the old value: \
         enter {secret} again, or remove it"
    )]
    SecretRequired {
        section: String,
        changed: String,
        secret: String,
    },
    /// The save changes a setting that says where a secret set by an environment variable
    /// goes (`x-secret-for`), without bringing that secret.
    #[error(
        "[{section}] {changed} changed, and {secret} is set by an environment variable for the \
         old value: enter {secret} as it is set there to confirm, or change {changed} where \
         {secret} is set"
    )]
    SecretFromEnvironment {
        section: String,
        changed: String,
        secret: String,
    },
    #[error("the config file isn't valid TOML: {0}")]
    File(String),
    #[error("cannot write the config file: {0}")]
    Io(#[from] std::io::Error),
}

/// Checks a reserved table (`[plugin.<id>]`), given its id and the values it would have; the
/// error says what is wrong.
pub type TableCheck<'a> = &'a dyn Fn(&str, &Map<String, Value>) -> Result<(), String>;

/// A section's validated values and the warnings loading it gave.
type Extract = fn(&Figment) -> Result<(Value, Vec<String>), SettingsError>;
type Upgrade = fn(&mut Map<String, Value>) -> Vec<String>;
/// [`SettingsSection::check_save`] of a section's validated values.
type CheckSave = fn(&Value, &Map<String, Value>) -> Result<(), SettingsError>;

struct Entry {
    title: &'static str,
    area: SettingsArea,
    schema: Value,
    default: Value,
    extract: Extract,
    check_save: CheckSave,
    retired: &'static [&'static str],
    upgrade: Upgrade,
}

impl Entry {
    /// Whether the section has this key.
    fn has(&self, field: &str) -> bool {
        self.schema["properties"].get(field).is_some() || self.retired.contains(&field)
    }
}

/// The name of the provider the built-in defaults come from, so a value from the config file
/// or the environment can be told from a default (see [`SettingsSection::upgrade`]).
const DEFAULTS: &str = "TruckBed's defaults";

/// The built-in defaults, as a figment provider named [`DEFAULTS`].
struct Defaults(Value);

impl figment::Provider for Defaults {
    fn metadata(&self) -> figment::Metadata {
        figment::Metadata::named(DEFAULTS)
    }

    fn data(
        &self,
    ) -> Result<figment::value::Map<figment::Profile, figment::value::Dict>, figment::Error> {
        Serialized::defaults(&self.0).data()
    }
}

/// The `TRUCKBED__SECTION__KEY` environment variables, as a figment provider. figment reads
/// each value as a number, a boolean, a list or text, whichever it looks like; a text
/// setting takes the text whatever it looks like.
struct Environment<'a>(&'a BTreeMap<&'static str, Entry>);

impl Environment<'_> {
    fn variables() -> Env {
        Env::prefixed(ENV_PREFIX).split(ENV_SEPARATOR)
    }
}

impl figment::Provider for Environment<'_> {
    fn metadata(&self) -> figment::Metadata {
        Self::variables().metadata()
    }

    fn data(
        &self,
    ) -> Result<figment::value::Map<figment::Profile, figment::value::Dict>, figment::Error> {
        use figment::value::Value as Read;
        let mut data = Self::variables().data()?;
        for (key, text) in Self::variables().iter() {
            let Some((section, field)) = key.as_str().split_once('.') else {
                continue;
            };
            if !self
                .0
                .get(section)
                .is_some_and(|entry| is_text(&entry.schema, field))
            {
                continue;
            }
            for sections in data.values_mut() {
                if let Some(Read::Dict(_, fields)) = sections.get_mut(section)
                    && let Some(value) = fields.get_mut(field)
                    && !matches!(value, Read::String(..))
                {
                    *value = Read::from(text.trim());
                }
            }
        }
        Ok(data)
    }
}

/// What another figment provider gives, without the keys that name no setting of their
/// section. A section nothing registered stays.
struct Known {
    metadata: figment::Metadata,
    data: Result<figment::value::Map<figment::Profile, figment::value::Dict>, figment::Error>,
    /// The keys left out, as `section.key`.
    left_out: Vec<String>,
}

impl Known {
    /// Looks only at `sections`; any other one is given as it is.
    fn new<'a>(
        provider: &impl figment::Provider,
        sections: impl Iterator<Item = (&'a &'static str, &'a Entry)>,
    ) -> Self {
        let mut data = provider.data();
        let mut left_out = Vec::new();
        for (section, entry) in sections {
            for values in data.iter_mut().flat_map(|profiles| profiles.values_mut()) {
                if let Some(figment::value::Value::Dict(_, fields)) = values.get_mut(*section) {
                    fields.retain(|field, _| {
                        let known = entry.has(field);
                        if !known {
                            left_out.push(format!("{section}.{field}"));
                        }
                        known
                    });
                }
            }
        }
        Self {
            metadata: provider.metadata(),
            data,
            left_out,
        }
    }
}

impl figment::Provider for Known {
    fn metadata(&self) -> figment::Metadata {
        self.metadata.clone()
    }

    fn data(
        &self,
    ) -> Result<figment::value::Map<figment::Profile, figment::value::Dict>, figment::Error> {
        self.data.clone()
    }
}

/// All known settings sections. Build it once at startup, then [`load`](Self::load).
#[derive(Default)]
pub struct SettingsRegistry {
    sections: BTreeMap<&'static str, Entry>,
    /// Tables of tables stored but not validated here (`plugin` → `[plugin.<id>]`).
    reserved: std::collections::BTreeSet<&'static str>,
}

/// Result of loading settings: the validated values plus non-fatal warnings
/// (e.g. a section in the config file that nothing registered).
#[derive(Debug)]
pub struct Loaded {
    pub settings: Settings,
    pub warnings: Vec<String>,
    /// Keys left out because they name no setting. Only [`SettingsRegistry::load`] lists them.
    pub unknown: Vec<UnknownKey>,
}

/// A key of a registered section that names no setting: one an earlier version had, or a
/// mistyped one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownKey {
    /// `section.key`.
    pub key: String,
    /// What sets it: the config file's path, or the environment variable's name.
    pub place: String,
}

/// Validated settings values, one JSON value per registered section.
#[derive(Debug, Clone)]
pub struct Settings {
    values: BTreeMap<&'static str, Value>,
}

/// One setting that changed (see [`SettingsRegistry::diff`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SettingChange {
    pub section: String,
    pub key: String,
    pub from: Value,
    pub to: Value,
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
                area: S::AREA,
                schema: section_schema::<S>(),
                default,
                extract: extract_section::<S>,
                check_save: check_save_section::<S>,
                retired: S::RETIRED,
                upgrade: S::upgrade,
            },
        );
        Ok(self)
    }

    /// Keeps `[key.<name>]` tables in the config file without validating them: their owner
    /// does (plugin settings). They're read with [`table`](Self::table), written with
    /// [`save_table`](Self::save_table), and included in export and import.
    pub fn reserve(&mut self, key: &'static str) -> &mut Self {
        assert!(
            !self.sections.contains_key(key),
            "[{key}] is already a section"
        );
        self.reserved.insert(key);
        self
    }

    /// Keys of all registered sections, sorted.
    pub fn keys(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.sections.keys().copied()
    }

    /// The area a section is in; `None` for a key that is no section.
    pub fn area(&self, key: &str) -> Option<SettingsArea> {
        self.sections.get(key).map(|entry| entry.area)
    }

    /// Only the built-in defaults; merge further providers onto this.
    pub fn defaults(&self) -> Figment {
        let defaults: Map<String, Value> = self
            .sections
            .iter()
            .map(|(key, entry)| ((*key).to_owned(), entry.default.clone()))
            .collect();
        Figment::from(Defaults(Value::Object(defaults)))
    }

    /// Loads defaults < config file (if it exists) < environment, and validates every section.
    /// A key of the file or the environment that names no setting is left out and listed in
    /// [`Loaded::unknown`].
    pub fn load(&self, config_file: Option<&Path>) -> Result<Loaded, SettingsError> {
        let mut figment = self.defaults();
        let mut unknown = Vec::new();
        if let Some(path) = config_file.filter(|p| p.is_file()) {
            let mut file = self.known(&Toml::file_exact(path));
            let place = path.display().to_string();
            unknown.extend(file.left_out.drain(..).map(|key| UnknownKey {
                key,
                place: place.clone(),
            }));
            figment = figment.merge(file);
        }
        unknown.extend(self.unknown_variables());
        let loaded = self.load_from(&figment.merge(self.environment()))?;
        Ok(Loaded { unknown, ..loaded })
    }

    /// What `provider` gives, without the keys that name no setting.
    fn known(&self, provider: &impl figment::Provider) -> Known {
        Known::new(provider, self.sections.iter())
    }

    /// The settings environment variables set.
    fn environment(&self) -> Known {
        self.known(&Environment(&self.sections))
    }

    /// The environment variables that name a registered section and no setting of it.
    fn unknown_variables(&self) -> Vec<UnknownKey> {
        let mut unknown: Vec<UnknownKey> = Environment::variables()
            .iter()
            .filter_map(|(key, _)| {
                let key = key.as_str();
                let (section, field) = key.split_once('.')?;
                // `MAX__HEIGHT` is `height` in `max`.
                let field = field.split('.').next()?;
                let entry = self.sections.get(section)?;
                (!entry.has(field)).then(|| UnknownKey {
                    key: key.to_owned(),
                    place: format!(
                        "{ENV_PREFIX}{}",
                        key.to_uppercase().replace('.', ENV_SEPARATOR)
                    ),
                })
            })
            .collect();
        unknown.sort_by(|a, b| a.key.cmp(&b.key));
        unknown
    }

    /// Validates every registered section from an already-layered figment. A key in it that
    /// names no setting is an error.
    pub fn load_from(&self, figment: &Figment) -> Result<Loaded, SettingsError> {
        let mut values = BTreeMap::new();
        let mut warnings = Vec::new();
        for (key, entry) in &self.sections {
            let (value, notes) = (entry.extract)(figment)?;
            values.insert(*key, value);
            warnings.extend(notes);
        }

        if let Ok(Value::Object(all)) = figment.extract::<Value>() {
            for key in all.keys() {
                if !self.sections.contains_key(key.as_str())
                    && !self.reserved.contains(key.as_str())
                {
                    warnings.push(format!("ignoring unknown settings section [{key}]"));
                }
            }
        }

        Ok(Loaded {
            settings: Settings { values },
            warnings,
            unknown: Vec::new(),
        })
    }

    /// Replaces values of `x-secret` settings with [`MASK`] (for display).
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
                        section.insert(field.clone(), Value::String(MASK.into()));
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
                if self.reserved.contains(section.as_str()) {
                    let (name, field) = key.split_once(ENV_SEPARATOR)?;
                    return Some(format!(
                        "{section}.{}.{}",
                        name.to_lowercase(),
                        field.to_lowercase()
                    ));
                }
                self.sections
                    .get(section.as_str())
                    .is_some_and(|entry| entry.has(&key.to_lowercase()))
                    .then(|| format!("{section}.{}", key.to_lowercase()))
            })
            .collect();
        keys.sort();
        keys
    }

    /// Writes section `key` of the config file: each field in `values` is set, and `null`
    /// removes it (back to the default). Other sections, fields and comments in the file are
    /// kept; keys of the section that name no setting go. A secret sent back as [`MASK`]
    /// keeps its saved value.
    ///
    /// The result is validated before anything is written, with environment variables on top
    /// and as the file alone, and the section's [`check_save`](SettingsSection::check_save)
    /// runs, so a bad value never reaches the file. (A section written by hand that already
    /// needed its environment variables can still be saved.) Returns the settings the file now
    /// gives, which apply after a restart. Blocks: call it on a blocking thread.
    pub fn save_section(
        &self,
        config_file: &Path,
        key: &str,
        values: &Map<String, Value>,
    ) -> Result<Loaded, SettingsError> {
        let mut changes = BTreeMap::new();
        changes.insert(key.to_owned(), values.clone());
        self.save_sections(config_file, &changes)
    }

    /// [`save_section`](Self::save_section) for several sections at once: all of them are
    /// validated together and written in one go, or nothing is written.
    pub fn save_sections(
        &self,
        config_file: &Path,
        sections: &BTreeMap<String, Map<String, Value>>,
    ) -> Result<Loaded, SettingsError> {
        // A reserved table has an owner that checks it: see `save_table` and `import`.
        if let Some(key) = sections.keys().find(|k| self.reserved.contains(k.as_str())) {
            return Err(SettingsError::UnknownSection(key.clone()));
        }
        self.import(config_file, sections, &|_, _| false, &|_, _| Ok(()))
    }

    /// Saves several sections at once, and the reserved tables (`[plugin.<id>]`) among them,
    /// as [`read_import`](Self::read_import) reads them from a file. All of it is validated
    /// first, so a bad value changes nothing. The reserved tables are checked by their owner:
    /// `secret(id, field)` says which fields are secret (one that is [`MASK`] keeps its
    /// value), and `check(id, table)` sees the table the result gives, with environment
    /// variables on top.
    pub fn import(
        &self,
        config_file: &Path,
        sections: &BTreeMap<String, Map<String, Value>>,
        secret: &dyn Fn(&str, &str) -> bool,
        check: TableCheck<'_>,
    ) -> Result<Loaded, SettingsError> {
        let old_text = read_or_empty(config_file)?;
        let mut new_text = old_text.clone();
        let env = self.env_overrides();
        let in_effect = file_values(
            &self
                .defaults()
                .merge(Toml::string(&old_text))
                .merge(Environment(&self.sections)),
        )?;
        for (key, values) in sections {
            if self.reserved.contains(key.as_str()) {
                for (name, table) in values {
                    let Value::Object(table) = table else {
                        return Err(SettingsError::File(format!(
                            "[{key}.{name}] is not a table"
                        )));
                    };
                    new_text =
                        write_table(&new_text, &[key, name], table, |field| secret(name, field))?;
                }
                continue;
            }
            let entry = self
                .sections
                .get(key.as_str())
                .ok_or_else(|| SettingsError::UnknownSection(key.clone()))?;
            let mut values = values.clone();
            confirm_secrets_from_env(key, entry, &env, &in_effect[key], &mut values)?;
            let mut saved: Map<String, Value> = Figment::from(Toml::string(&new_text))
                .extract::<BTreeMap<String, Value>>()
                .map_err(not_toml)?
                .remove(key)
                .and_then(|section| section.as_object().cloned())
                .unwrap_or_default();
            // Keys that name no setting go, unless the save itself brings one: that is refused
            // below.
            for field in saved.keys().filter(|field| !entry.has(field)) {
                values.entry(field.clone()).or_insert(Value::Null);
            }
            // Retired keys: their values move onto the keys that replaced them, then go.
            if entry.retired.iter().any(|old| saved.contains_key(*old)) {
                let before = saved.clone();
                (entry.upgrade)(&mut saved);
                for old in entry.retired {
                    saved.remove(*old);
                    values.entry(*old).or_insert(Value::Null);
                }
                for (field, value) in saved {
                    if !before.contains_key(&field) {
                        values.entry(field).or_insert(value);
                    }
                }
            }
            new_text = write_table(&new_text, &[key], &values, |field| {
                is_secret(&entry.schema, field)
            })?;
        }
        // The sections this saves are read as they are, so a key the save brings that names no
        // setting is refused. One an unsaved section has in the file is no reason to.
        let unsaved = self
            .sections
            .iter()
            .filter(|(key, _)| !sections.contains_key(**key));
        let figment = self
            .defaults()
            .merge(Known::new(&Toml::string(&new_text), unsaved))
            .merge(self.environment());
        let loaded = self.load_from(&figment)?;
        let alone = |text: &str| self.defaults().merge(self.known(&Toml::string(text)));
        let (before, after) = (alone(&old_text), alone(&new_text));
        for (key, fields) in sections {
            if let Some(entry) = self.sections.get(key.as_str())
                && let Err(e) = (entry.extract)(&after)
                && (entry.extract)(&before).is_ok()
            {
                return Err(SettingsError::NeedsEnvironment(Box::new(e)));
            }
            if let (Some(entry), Some(values)) = (
                self.sections.get(key.as_str()),
                loaded.settings.section(key),
            ) {
                (entry.check_save)(values, fields)?;
            }
        }
        let (before, after) = (file_values(&before)?, file_values(&after)?);
        for (key, fields) in sections {
            if let Some(entry) = self.sections.get(key.as_str()) {
                keep_secret_in_place(key, &entry.schema, fields, &before[key], &after[key])?;
            }
        }
        for (root, tables) in sections {
            if !self.reserved.contains(root.as_str()) {
                continue;
            }
            for name in tables.keys() {
                check(name, &self.reserved_table(&new_text, root, name)?).map_err(|message| {
                    SettingsError::InvalidTable {
                        table: format!("{root}.{name}"),
                        message,
                    }
                })?;
            }
        }
        if let Some(dir) = config_file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        replace_file(config_file, &new_text)?;
        Ok(loaded)
    }

    /// A version per section, which changes whenever the section's saved values do. Clients
    /// send it back as `If-Match` so a save never silently overwrites someone else's.
    pub fn versions(&self, settings: &Settings) -> BTreeMap<String, String> {
        settings
            .values
            .iter()
            .map(|(key, value)| ((*key).to_owned(), fingerprint(value)))
            .collect()
    }

    /// What changed between two sets of settings, field by field. Secret values are masked.
    pub fn diff(&self, before: &Settings, after: &Settings) -> Vec<SettingChange> {
        let empty = Map::new();
        let mut changes = Vec::new();
        for (key, entry) in &self.sections {
            let old = before
                .values
                .get(key)
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            let new = after
                .values
                .get(key)
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            changes.extend(diff_table(key, old, new, |field| {
                is_secret(&entry.schema, field)
            }));
        }
        changes
    }

    /// Whether saved values differ from the running ones in a setting marked `x-restart`
    /// (both as from [`Settings::to_json`]). Settings without the mark apply when saved, so
    /// a difference there doesn't need a restart.
    pub fn restart_pending(&self, saved: &Value, running: &Value) -> bool {
        self.sections.iter().any(|(key, entry)| {
            let (old, new) = (&running[*key], &saved[*key]);
            entry
                .schema
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(|props| {
                    props.keys().any(|field| {
                        field_flag(&entry.schema, field, "x-restart") && old[field] != new[field]
                    })
                })
        })
    }

    /// Whether any of `changes` is to a setting marked `x-rescan`.
    pub fn needs_metadata_refresh(&self, changes: &[SettingChange]) -> bool {
        changes.iter().any(|c| {
            self.sections
                .get(c.section.as_str())
                .is_some_and(|entry| field_flag(&entry.schema, &c.key, "x-rescan"))
        })
    }

    /// The config file's settings as a `truckbed.toml` document, for backups: what an admin
    /// set, not the effective values. Defaults stay out (so a later version's better defaults
    /// still apply after an import), and so do settings that come from environment variables
    /// (they belong to the deployment), secrets (so an export is safe to share) and keys that
    /// name no setting (an import refuses them).
    ///
    /// Only the sections `include` takes are in it. `[plugin.<id>]` tables are exported too,
    /// without the fields `secret(id, field)` says are secret.
    pub fn export(
        &self,
        config_file: &Path,
        include: &dyn Fn(&str) -> bool,
        secret: &dyn Fn(&str, &str) -> bool,
    ) -> Result<String, SettingsError> {
        let text = read_or_empty(config_file)?;
        let file: Value = Figment::from(Toml::string(&text))
            .extract()
            .map_err(not_toml)?;
        let env = self.env_overrides();
        let mut doc = toml_edit::DocumentMut::new();
        for (key, entry) in &self.sections {
            if !include(key) {
                continue;
            }
            let Some(Value::Object(values)) = file.get(key) else {
                continue;
            };
            let mut table = toml_edit::Table::new();
            for (field, value) in values {
                if !entry.has(field)
                    || is_secret(&entry.schema, field)
                    || env.contains(&format!("{key}.{field}"))
                {
                    continue;
                }
                if let Some(item) = toml_item(value) {
                    table.insert(field, item);
                }
            }
            if !table.is_empty() {
                doc.insert(key, toml_edit::Item::Table(table));
            }
        }
        for key in &self.reserved {
            let Some(Value::Object(tables)) = file.get(*key) else {
                continue;
            };
            let mut outer = toml_edit::Table::new();
            outer.set_implicit(true);
            for (name, values) in tables {
                let Value::Object(values) = values else {
                    continue;
                };
                let mut table = toml_edit::Table::new();
                for (field, value) in values {
                    if secret(name, field) || env.contains(&format!("{key}.{name}.{field}")) {
                        continue;
                    }
                    if let Some(item) = toml_item(value) {
                        table.insert(field, item);
                    }
                }
                if !table.is_empty() {
                    outer.insert(name, toml_edit::Item::Table(table));
                }
            }
            if !outer.is_empty() {
                doc.insert(key, toml_edit::Item::Table(outer));
            }
        }
        Ok(doc.to_string())
    }

    /// Reads an exported `truckbed.toml` (see [`export`](Self::export)) for
    /// [`import`](Self::import): each section in it with its values. Settings that environment
    /// variables set here are left out: the file would never apply them, and they may describe
    /// another machine (its listen address, its folders).
    pub fn read_import(
        &self,
        text: &str,
    ) -> Result<BTreeMap<String, Map<String, Value>>, SettingsError> {
        let parsed: Value = Figment::from(Toml::string(text))
            .extract()
            .map_err(not_toml)?;
        let env = self.env_overrides();
        let mut sections = BTreeMap::new();
        if let Value::Object(all) = parsed {
            for (key, values) in all {
                let Value::Object(mut values) = values else {
                    return Err(SettingsError::File(format!("[{key}] is not a table")));
                };
                if self.reserved.contains(key.as_str()) {
                    for (name, table) in values.iter_mut() {
                        if let Value::Object(table) = table {
                            table
                                .retain(|field, _| !env.contains(&format!("{key}.{name}.{field}")));
                        }
                    }
                } else {
                    values.retain(|field, _| !env.contains(&format!("{key}.{field}")));
                }
                sections.insert(key, values);
            }
        }
        Ok(sections)
    }

    /// `[root.name]` as saved (config file, then environment variables), not validated.
    pub fn table(
        &self,
        config_file: Option<&Path>,
        root: &str,
        name: &str,
    ) -> Result<Map<String, Value>, SettingsError> {
        let text = match config_file {
            Some(path) => read_or_empty(path)?,
            None => String::new(),
        };
        self.reserved_table(&text, root, name)
    }

    /// `[root.name]` as the config file's `text` gives it, with environment variables on top.
    fn reserved_table(
        &self,
        text: &str,
        root: &str,
        name: &str,
    ) -> Result<Map<String, Value>, SettingsError> {
        let all: Value = Figment::from(Toml::string(text))
            .merge(Environment(&self.sections))
            .extract()
            .map_err(|e| load_error(root, |_| true, e))?;
        Ok(all
            .get(root)
            .and_then(|t| t.get(name))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default())
    }

    /// Writes fields of `[root.name]` (a [`reserve`](Self::reserve)d table): each field in
    /// `values` is set, `null` removes it, and a field in `secrets` sent as [`MASK`] keeps its
    /// value. `check` sees the table the result gives (with environment variables on top);
    /// if it refuses, nothing is written. Returns that table.
    pub fn save_table(
        &self,
        config_file: &Path,
        root: &str,
        name: &str,
        values: &Map<String, Value>,
        secrets: &[String],
        check: impl FnOnce(&Map<String, Value>) -> Result<(), String>,
    ) -> Result<Map<String, Value>, SettingsError> {
        if !self.reserved.contains(root) {
            return Err(SettingsError::UnknownSection(root.to_owned()));
        }
        let new_text = write_table(
            &read_or_empty(config_file)?,
            &[root, name],
            values,
            |field| secrets.iter().any(|s| s == field),
        )?;
        let table = self.reserved_table(&new_text, root, name)?;
        check(&table).map_err(|message| SettingsError::InvalidTable {
            table: format!("{root}.{name}"),
            message,
        })?;
        if let Some(dir) = config_file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        replace_file(config_file, &new_text)?;
        Ok(table)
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
            "title": "TruckBed settings",
            "description": "Generated from the settings registry. Do not edit; run `dev/truckbed codegen`.",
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

    /// One section's values, as JSON.
    pub fn section(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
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

/// The config file's text; empty when there is no file yet.
fn read_or_empty(config_file: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(config_file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        text => text,
    }
}

fn not_toml(e: impl std::fmt::Display) -> SettingsError {
    SettingsError::File(without_excerpt(&e.to_string()))
}

/// A TOML parser's message without the lines of the file it quotes, which can hold a secret.
/// The position stays.
fn without_excerpt(message: &str) -> String {
    let quoted = |line: &str| {
        line.trim_start_matches(|c: char| c == ' ' || c.is_ascii_digit())
            .starts_with('|')
    };
    let lines: Vec<&str> = message
        .lines()
        .filter(|line| !quoted(line) && !line.trim().is_empty())
        .collect();
    lines.join(": ")
}

/// The error for settings of `section` figment can't read: it names the setting and where
/// it was set, and leaves out the value when the setting is `secret`.
fn load_error(
    section: &str,
    secret: impl Fn(&str) -> bool,
    error: figment::Error,
) -> SettingsError {
    use figment::error::Kind;
    let messages: Vec<String> = error
        .into_iter()
        .map(|mut e| {
            // Extracting one section leaves its name behind the field's.
            if e.path.last().is_some_and(|last| last == section) {
                e.path.rotate_right(1);
            }
            if e.path.get(1).is_some_and(|field| secret(field)) {
                e.kind = Kind::Message(match e.kind {
                    Kind::InvalidType(_, expected) | Kind::InvalidValue(_, expected) => {
                        format!("expected {expected}")
                    }
                    _ => "the value can't be used".into(),
                });
            }
            without_excerpt(&e.to_string())
        })
        .collect();
    SettingsError::Load(messages.join("\n"))
}

/// Sets fields of the table at `path` (`["server"]`, `["plugin", "webhook"]`) in the config
/// file's `text`, creating the table as needed; `null` removes a field, and a field `secret`
/// names keeps its value when it's sent as [`MASK`]. The table may be written as `[table]`,
/// as an inline table or with dotted keys. Everything else in the text stays as it is,
/// comments next to a changed field included.
fn write_table(
    text: &str,
    path: &[&str],
    values: &Map<String, Value>,
    secret: impl Fn(&str) -> bool,
) -> Result<String, SettingsError> {
    use toml_edit::{Item, TableLike};
    let name = path.join(".");
    let not_a_table = || SettingsError::File(format!("[{name}] is not a table"));
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(not_toml)?;
    let mut item = doc.as_item_mut();
    for (depth, part) in path.iter().enumerate() {
        let table = item.as_table_like_mut().ok_or_else(not_a_table)?;
        if !table.contains_key(part) {
            let mut new = toml_edit::Table::new();
            new.set_implicit(depth + 1 < path.len());
            table.insert(part, Item::Table(new));
        }
        item = table.get_mut(part).ok_or_else(not_a_table)?;
    }
    let inline = item.is_inline_table();
    let table: &mut dyn TableLike = item.as_table_like_mut().ok_or_else(not_a_table)?;
    // The space before an inline table's closing brace belongs to its last value.
    let end = inline.then(|| take_last_suffix(table));
    let mut removed = Vec::new();
    for (field, value) in values {
        if secret(field) && value.as_str() == Some(MASK) {
            continue;
        }
        if value.is_null() {
            if !inline && table.get(field).is_some_and(Item::is_value) {
                removed.push(field);
            } else {
                table.remove(field);
            }
            continue;
        }
        let mut new = toml_value(value).ok_or_else(|| SettingsError::Unsupported {
            key: format!("{name}.{field}"),
            message: "only strings, numbers, booleans and lists are stored".into(),
        })?;
        match table.get_mut(field) {
            // In place: `insert` would drop the comments above and behind the old value.
            Some(Item::Value(old)) => {
                *new.decor_mut() = old.decor().clone();
                *old = new;
            }
            Some(old) => *old = Item::Value(new),
            None => {
                table.insert(field, Item::Value(new));
            }
        }
    }
    if let Some(end) = end
        && let Some((_, Item::Value(last))) = table.iter_mut().last()
    {
        last.decor_mut().set_suffix(end);
    }
    let mut text = doc.to_string();
    for field in removed {
        text = cut_field(&text, path, field)?;
    }
    Ok(text)
}

/// Takes what follows the last value of an inline table; a space when it has none.
fn take_last_suffix(table: &mut dyn toml_edit::TableLike) -> String {
    let Some((_, toml_edit::Item::Value(last))) = table.iter_mut().last() else {
        return " ".into();
    };
    let suffix = last.decor().suffix().and_then(|s| s.as_str());
    let suffix = suffix.unwrap_or_default().to_owned();
    last.decor_mut().set_suffix("");
    suffix
}

/// Cuts the lines of `field` in the table at `path` out of `text`. The comments above it
/// stay, which removing the key from the parsed document would drop.
fn cut_field(text: &str, path: &[&str], field: &str) -> Result<String, SettingsError> {
    let doc = toml_edit::Document::parse(text).map_err(not_toml)?;
    let mut item = doc.as_item();
    for part in path {
        item = item.get(part).unwrap_or(&toml_edit::Item::None);
    }
    let span = item
        .as_table_like()
        .and_then(|table| table.get_key_value(field))
        .and_then(|(key, value)| Some(key.span()?.start..value.span()?.end))
        .ok_or_else(|| SettingsError::File(format!("cannot remove {}.{field}", path.join("."))))?;
    let start = text[..span.start].rfind('\n').map_or(0, |i| i + 1);
    let end = text[span.end..]
        .find('\n')
        .map_or(text.len(), |i| span.end + i + 1);
    Ok(format!("{}{}", &text[..start], &text[end..]))
}

/// What changed between two saved tables of one section (`section` names it in the
/// result), field by field in key order. Values of fields `secret` names are masked.
pub fn diff_table(
    section: &str,
    before: &Map<String, Value>,
    after: &Map<String, Value>,
    secret: impl Fn(&str) -> bool,
) -> Vec<SettingChange> {
    let mut fields: Vec<&String> = before.keys().chain(after.keys()).collect();
    fields.sort();
    fields.dedup();
    let mut changes = Vec::new();
    for field in fields {
        let (from, to) = (
            before.get(field).cloned().unwrap_or(Value::Null),
            after.get(field).cloned().unwrap_or(Value::Null),
        );
        if from == to {
            continue;
        }
        let mask = |v: Value| {
            if secret(field) && !v.is_null() {
                Value::String(MASK.into())
            } else {
                v
            }
        };
        changes.push(SettingChange {
            section: section.to_owned(),
            key: field.clone(),
            from: mask(from),
            to: mask(to),
        });
    }
    changes
}

/// A short, stable fingerprint of some saved values: changes whenever they do.
pub fn version_of(value: &Value) -> String {
    fingerprint(value)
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

fn extract_section<S: SettingsSection>(
    figment: &Figment,
) -> Result<(Value, Vec<String>), SettingsError> {
    let unreadable = |e: figment::Error| {
        let schema = section_schema::<S>();
        load_error(S::KEY, |field| is_secret(&schema, field), e)
    };
    let mut warnings = Vec::new();
    let retired = S::RETIRED
        .iter()
        .any(|old| figment.contains(&format!("{}.{old}", S::KEY)));
    let section: S = if retired {
        let mut all: Map<String, Value> = figment.extract_inner(S::KEY).map_err(unreadable)?;
        let mut set: Map<String, Value> = all
            .iter()
            .filter(|(field, _)| {
                figment
                    .find_metadata(&format!("{}.{field}", S::KEY))
                    .is_some_and(|m| m.name != DEFAULTS)
            })
            .map(|(field, value)| (field.clone(), value.clone()))
            .collect();
        warnings = S::upgrade(&mut set);
        for old in S::RETIRED {
            all.remove(*old);
            set.remove(*old);
        }
        all.extend(set);
        Figment::from(Serialized::default(S::KEY, Value::Object(all)))
            .extract_inner(S::KEY)
            .map_err(unreadable)?
    } else {
        figment.extract_inner(S::KEY).map_err(unreadable)?
    };
    section
        .validate()
        .map_err(|message| SettingsError::Invalid {
            section: S::KEY,
            message,
        })?;
    Ok((
        serde_json::to_value(section).expect("settings serialize"),
        warnings,
    ))
}

fn check_save_section<S: SettingsSection>(
    values: &Value,
    fields: &Map<String, Value>,
) -> Result<(), SettingsError> {
    let section: S =
        serde_json::from_value(values.clone()).expect("validated settings deserialize");
    section
        .check_save(fields)
        .map_err(|message| SettingsError::Invalid {
            section: S::KEY,
            message,
        })
}

fn section_schema<S: SettingsSection>() -> Value {
    let mut settings = SchemaSettings::draft2020_12();
    settings.inline_subschemas = true;
    let schema = settings.into_generator().into_root_schema_for::<S>();
    let mut value = serde_json::to_value(schema).expect("schema serializes");
    if let Value::Object(obj) = &mut value {
        obj.remove("$schema");
        obj.remove("title");
        obj.insert("x-category".into(), Value::String(S::CATEGORY.into()));
        obj.insert("x-area".into(), Value::String(S::AREA.as_str().into()));
        if let Some(Value::Object(props)) = obj.get_mut("properties") {
            for (field, prop) in props.iter_mut() {
                if let Value::Object(prop) = prop {
                    let env = format!(
                        "{ENV_PREFIX}{}{ENV_SEPARATOR}{}",
                        S::KEY.to_uppercase(),
                        field.to_uppercase()
                    );
                    prop.insert("x-env".into(), Value::String(env));
                    prop.entry("x-category")
                        .or_insert_with(|| Value::String(S::CATEGORY.into()));
                    if let Some(Value::String(docs)) = prop.get_mut("x-docs")
                        && !docs.contains("://")
                    {
                        *docs = format!("{DOCS_BASE}{docs}");
                    }
                    split_title(prop);
                    for key in ["title", "description"] {
                        if let Some(Value::String(text)) = prop.get_mut(key) {
                            *text = join_lines(text);
                        }
                    }
                }
            }
        }
    }
    value
}

/// A doc comment that starts with a short line, a blank line, then more text: the short
/// line is the field's title (its label in the dashboard), the rest its description.
fn split_title(prop: &mut Map<String, Value>) {
    if prop.contains_key("title") {
        return;
    }
    let Some(Value::String(doc)) = prop.get("description") else {
        return;
    };
    let Some((first, rest)) = doc.split_once("\n\n") else {
        return;
    };
    if first.contains('\n') || first.ends_with('.') || first.len() > 60 {
        return;
    }
    let (title, description) = (first.trim().to_owned(), rest.trim().to_owned());
    prop.insert("title".into(), Value::String(title));
    prop.insert("description".into(), Value::String(description));
}

/// Joins the lines of each paragraph of a doc comment (rustdoc wraps at ~90 columns).
fn join_lines(text: &str) -> String {
    text.split("\n\n")
        .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn is_secret(schema: &Value, field: &str) -> bool {
    field_flag(schema, field, "x-secret")
}

/// Whether a field of a section's schema takes text and nothing else (or no value).
fn is_text(schema: &Value, field: &str) -> bool {
    match &schema["properties"][field]["type"] {
        Value::String(one) => one == "string",
        Value::Array(types) => {
            types.contains(&json!("string"))
                && types
                    .iter()
                    .all(|t| matches!(t.as_str(), Some("string" | "null")))
        }
        _ => false,
    }
}

/// The settings of an already-layered figment as JSON, not validated.
fn file_values(figment: &Figment) -> Result<Value, SettingsError> {
    figment.extract().map_err(not_toml)
}

/// Refuses a save that would send a saved secret somewhere it wasn't entered for: one of the
/// settings its `x-secret-for` lists changes, and the save doesn't bring the secret too (left
/// out, or sent as [`MASK`]). Bringing it, the same or another, or clearing it is fine.
/// `before` and `after` are the section as the config file gives it, defaults included: what
/// an environment variable sets is no save ([`confirm_secrets_from_env`] covers a secret set
/// there).
fn keep_secret_in_place(
    section: &str,
    schema: &Value,
    fields: &Map<String, Value>,
    before: &Value,
    after: &Value,
) -> Result<(), SettingsError> {
    let properties = schema["properties"].as_object().into_iter().flatten();
    for (secret, property) in properties {
        let Some(places) = property["x-secret-for"].as_array() else {
            continue;
        };
        let saved = before[secret].as_str().is_some_and(|s| !s.is_empty());
        let brought = fields.get(secret).is_some_and(|v| v.as_str() != Some(MASK));
        let mut places = places.iter().filter_map(Value::as_str);
        if saved
            && !brought
            && let Some(changed) = places.find(|place| before[*place] != after[*place])
        {
            return Err(SettingsError::SecretRequired {
                section: section.to_owned(),
                changed: changed.to_owned(),
                secret: secret.clone(),
            });
        }
    }
    Ok(())
}

/// Refuses a save that would send a secret an environment variable sets somewhere it wasn't
/// set for: the save changes one of the settings its `x-secret-for` lists, as they are in
/// effect, and doesn't bring the secret as the variable sets it. A secret brought for that
/// only confirms: it is taken out of `fields`, so the file never gets it. A place the
/// environment sets too doesn't change with a save. `in_effect` is the section with the
/// environment on top.
fn confirm_secrets_from_env(
    section: &str,
    entry: &Entry,
    env: &[String],
    in_effect: &Value,
    fields: &mut Map<String, Value>,
) -> Result<(), SettingsError> {
    let from_env = |field: &str| env.iter().any(|set| *set == format!("{section}.{field}"));
    let properties = entry.schema["properties"].as_object().into_iter().flatten();
    for (secret, property) in properties {
        let Some(places) = property["x-secret-for"].as_array() else {
            continue;
        };
        let Some(set) = in_effect[secret].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if !from_env(secret) {
            continue;
        }
        let changed = places.iter().filter_map(Value::as_str).find(|place| {
            // `null` puts the default back.
            let new = fields.get(*place).map(|new| match new {
                Value::Null => &entry.default[*place],
                new => new,
            });
            !from_env(place) && new.is_some_and(|new| *new != in_effect[*place])
        });
        let Some(changed) = changed else {
            continue;
        };
        let confirmed = fields.remove(secret).is_some_and(|typed| {
            typed
                .as_str()
                .is_some_and(|typed| constant_time_eq(typed, set))
        });
        if !confirmed {
            return Err(SettingsError::SecretFromEnvironment {
                section: section.to_owned(),
                changed: changed.to_owned(),
                secret: secret.clone(),
            });
        }
    }
    Ok(())
}

/// Whether a field of a section's schema carries `extension = true`.
fn field_flag(schema: &Value, field: &str, extension: &str) -> bool {
    schema
        .get("properties")
        .and_then(|p| p.get(field))
        .and_then(|p| p.get(extension))
        == Some(&Value::Bool(true))
}

/// A short, stable fingerprint of a JSON value (for optimistic concurrency checks).
fn fingerprint(value: &Value) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    value.to_string().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Replaces `path` with `text` in one step, so a crash never leaves half a file. The file
/// can hold secrets (passwords, API keys): on Unix a new file is only readable by its
/// owner, and a rewrite keeps the mode the file had.
fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{n}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    let result = write_like(&tmp, text, path).and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Writes a new file `tmp` with the mode of `like`, or 0600 when that doesn't exist.
#[cfg(unix)]
fn write_like(tmp: &Path, text: &str, like: &Path) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mode = match std::fs::metadata(like) {
        Ok(meta) => meta.permissions().mode() & 0o7777,
        Err(_) => 0o600,
    };
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(tmp)?;
    file.write_all(text.as_bytes())?;
    // Explicitly, because the umask doesn't apply here and may have narrowed the mode above.
    file.set_permissions(std::fs::Permissions::from_mode(mode))?;
    file.sync_all()
}

#[cfg(not(unix))]
fn write_like(tmp: &Path, text: &str, _like: &Path) -> std::io::Result<()> {
    std::fs::write(tmp, text)
}

#[cfg(test)]
// figment's `Jail` closures return `figment::Error`, which is large; fine in tests.
#[allow(clippy::result_large_err)]
mod tests {
    use super::*;
    use figment::Jail;
    use serde::Deserialize;

    /// A whole file out and in again, as an admin does it.
    impl SettingsRegistry {
        fn export_toml(
            &self,
            config_file: &Path,
            secret: &dyn Fn(&str, &str) -> bool,
        ) -> Result<String, SettingsError> {
            self.export(config_file, &|_| true, secret)
        }

        fn import_toml(&self, config_file: &Path, text: &str) -> Result<Loaded, SettingsError> {
            let sections = self.read_import(text)?;
            self.import(config_file, &sections, &|_, _| false, &|_, _| Ok(()))
        }
    }

    #[test]
    fn table_diffs_skip_equal_fields_and_mask_secrets() {
        let table = |v: Value| v.as_object().unwrap().clone();
        let before = table(serde_json::json!({"a": 1, "same": true, "token": "old"}));
        let after = table(serde_json::json!({"b": 2, "same": true, "token": "new"}));
        let changes = diff_table("plugin.demo", &before, &after, |f| f == "token");
        let change = |key: &str, from: Value, to: Value| SettingChange {
            section: "plugin.demo".into(),
            key: key.into(),
            from,
            to,
        };
        assert_eq!(
            changes,
            [
                change("a", 1.into(), Value::Null),
                change("b", Value::Null, 2.into()),
                change("token", MASK.into(), MASK.into()),
            ]
        );
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(default, deny_unknown_fields)]
    struct Demo {
        /// Port to listen on.
        #[schemars(extend("x-restart" = true))]
        port: u16,
        /// Friendly name.
        #[schemars(extend("x-rescan" = true))]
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
        const AREA: SettingsArea = SettingsArea::Server;

        fn validate(&self) -> Result<(), String> {
            if self.port == 0 {
                return Err("port must not be 0".into());
            }
            if self.name == "needs 9000" && self.port != 9000 {
                return Err("name needs port 9000".into());
            }
            Ok(())
        }

        fn check_save(&self, fields: &Map<String, Value>) -> Result<(), String> {
            if fields.contains_key("name") && self.name == "taken" {
                return Err("name is taken".into());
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
    fn only_restart_settings_wait_for_a_restart() {
        let running = serde_json::json!({"demo": {"port": 8420, "name": "demo"}});
        let renamed = serde_json::json!({"demo": {"port": 8420, "name": "new"}});
        let moved = serde_json::json!({"demo": {"port": 9000, "name": "demo"}});
        let registry = registry();
        assert!(!registry.restart_pending(&running, &running));
        assert!(
            !registry.restart_pending(&renamed, &running),
            "applies when saved"
        );
        assert!(registry.restart_pending(&moved, &running));
    }

    /// A save-only check refuses what is being saved or imported, and leaves loading and
    /// saves of other fields alone.
    #[test]
    fn save_checks_run_only_for_what_is_saved() {
        Jail::expect_with(|jail| {
            let path = jail.directory().join("truckbed.toml");
            let reg = registry();
            let set = |v: Value| v.as_object().unwrap().clone();
            let error = reg
                .save_section(&path, "demo", &set(json!({"name": "taken"})))
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                "invalid settings in [demo]: name is taken"
            );
            let import = "[demo]\nport = 9000\nname = \"taken\"\n";
            assert!(reg.import_toml(&path, import).is_err());
            assert!(!path.exists(), "a refused save writes nothing");

            jail.create_file("truckbed.toml", import)?;
            let demo: Demo = reg.load(Some(&path)).unwrap().settings.get();
            assert_eq!(demo.name, "taken", "loading doesn't run the check");
            let saved = reg
                .save_section(&path, "demo", &set(json!({"port": 9001})))
                .unwrap();
            assert_eq!(saved.settings.get::<Demo>().port, 9001);
            reg.save_section(&path, "demo", &set(json!({"name": null})))
                .unwrap();
            Ok(())
        });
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
                "truckbed.toml",
                "[demo]\nport = 9000\nname = \"from-file\"\n",
            )?;
            jail.set_env("TRUCKBED__DEMO__NAME", "from-env");
            let path = jail.directory().join("truckbed.toml");
            let demo: Demo = registry().load(Some(&path)).unwrap().settings.get();
            assert_eq!(demo.port, 9000, "file overrides default");
            assert_eq!(demo.name, "from-env", "env overrides file");
            Ok(())
        });
    }

    #[test]
    fn partial_section_keeps_other_defaults() {
        Jail::expect_with(|jail| {
            jail.create_file("truckbed.toml", "[demo]\nname = \"x\"\n")?;
            let path = jail.directory().join("truckbed.toml");
            let demo: Demo = registry().load(Some(&path)).unwrap().settings.get();
            assert_eq!(demo.port, 8420);
            Ok(())
        });
    }

    /// A section whose `both` was split into `low` and `high`.
    #[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(default, deny_unknown_fields)]
    struct Split {
        low: u32,
        high: u32,
    }

    impl Default for Split {
        fn default() -> Self {
            Self { low: 4, high: 4 }
        }
    }

    impl SettingsSection for Split {
        const KEY: &'static str = "split";
        const TITLE: &'static str = "Split";
        const AREA: SettingsArea = SettingsArea::Server;
        const RETIRED: &'static [&'static str] = &["both"];

        fn upgrade(values: &mut Map<String, Value>) -> Vec<String> {
            let Some(both) = values.get("both").cloned() else {
                return Vec::new();
            };
            for key in ["low", "high"] {
                values.entry(key).or_insert_with(|| both.clone());
            }
            vec!["split.both is now split.low and split.high".into()]
        }
    }

    #[test]
    fn a_retired_key_loads_and_is_dropped_at_the_next_save() {
        let registry = {
            let mut registry = SettingsRegistry::new();
            registry.register::<Demo>().register::<Split>();
            registry
        };
        Jail::expect_with(|jail| {
            let path = jail.directory().join("truckbed.toml");
            jail.create_file("truckbed.toml", "[split]\nboth = 2\n")?;
            let loaded = registry.load(Some(&path)).unwrap();
            assert_eq!(loaded.settings.get::<Split>(), Split { low: 2, high: 2 });
            assert_eq!(
                loaded.warnings,
                ["split.both is now split.low and split.high"]
            );

            // A key that is set wins over the retired one, even when it's the default.
            jail.create_file("truckbed.toml", "[split]\nboth = 2\nhigh = 4\n")?;
            let split: Split = registry.load(Some(&path)).unwrap().settings.get();
            assert_eq!(split, Split { low: 2, high: 4 });

            // The environment can still set it.
            jail.create_file("truckbed.toml", "")?;
            jail.set_env("TRUCKBED__SPLIT__BOTH", "3");
            let split: Split = registry.load(Some(&path)).unwrap().settings.get();
            assert_eq!(split, Split { low: 3, high: 3 });
            jail.clear_env();

            // Saving another section leaves it alone.
            jail.create_file("truckbed.toml", "# mine\n[split]\nboth = 2\n")?;
            registry
                .save_section(&path, "demo", json!({ "name": "x" }).as_object().unwrap())
                .unwrap();
            assert!(std::fs::read_to_string(&path).unwrap().contains("both = 2"));

            // Saving the section writes what it meant and drops it.
            let loaded = registry
                .save_section(&path, "split", json!({ "low": 5 }).as_object().unwrap())
                .unwrap();
            assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
            assert_eq!(loaded.settings.get::<Split>(), Split { low: 5, high: 2 });
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(!text.contains("both"), "{text}");
            assert!(text.contains("# mine"), "{text}");
            let split: Split = registry.load(Some(&path)).unwrap().settings.get();
            assert_eq!(split, Split { low: 5, high: 2 });
            Ok(())
        });
    }

    #[test]
    fn unknown_keys_are_left_out_and_listed_with_their_place() {
        Jail::expect_with(|jail| {
            let path = jail.directory().join("truckbed.toml");
            let unknown = |key: &str, place: &str| UnknownKey {
                key: key.into(),
                place: place.into(),
            };
            let file = path.display().to_string();
            for text in [
                "[demo]\nport = 9000\nprot = 1\n",
                "demo = { prot = 1, port = 9000 }\n",
                "demo.prot = 1\ndemo.port = 9000\n",
                "[demo]\nport = 9000\n[demo.prot]\nx = 1\n",
            ] {
                std::fs::write(&path, text).unwrap();
                let loaded = registry().load(Some(&path)).unwrap();
                assert_eq!(loaded.settings.get::<Demo>().port, 9000, "{text}");
                assert_eq!(loaded.unknown, [unknown("demo.prot", &file)], "{text}");
                assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
            }

            // The same key in both places is listed for both.
            jail.set_env("TRUCKBED__DEMO__PROT", "1");
            jail.set_env("TRUCKBED__DEMO__NAME", "env");
            jail.set_env("TRUCKBED__NOPE__X", "1");
            let loaded = registry().load(Some(&path)).unwrap();
            assert_eq!(loaded.settings.get::<Demo>().name, "env");
            assert_eq!(
                loaded.unknown,
                [
                    unknown("demo.prot", &file),
                    unknown("demo.prot", "TRUCKBED__DEMO__PROT")
                ]
            );
            assert_eq!(registry().env_overrides(), ["demo.name"]);

            // A value the setting can't take still is an error.
            std::fs::write(&path, "[demo]\nprot = 1\nport = \"high\"\n").unwrap();
            let error = registry().load(Some(&path)).unwrap_err().to_string();
            assert!(error.contains("demo.port"), "{error}");
            Ok(())
        });
    }

    #[test]
    fn a_save_drops_the_unknown_keys_of_its_section_only() {
        Jail::expect_with(|jail| {
            let path = jail.directory().join("truckbed.toml");
            let reg = both();
            let set = |v: Value| v.as_object().unwrap().clone();
            let read = || std::fs::read_to_string(&path).unwrap();
            // The environment's own don't keep a section from being saved.
            jail.set_env("TRUCKBED__DEMO__OLD", "1");
            for (before, after) in [
                (
                    "[demo]\n# old\nprot = 1 # one\nport = 1\n\n[extras]\nsped = 3\n",
                    "[demo]\n# old\nport = 2\n\n[extras]\nsped = 3\n",
                ),
                (
                    "demo = { prot = 1, port = 1 } # inline\nextras.sped = 3\n",
                    "demo = { port = 2 } # inline\nextras.sped = 3\n",
                ),
                ("demo.prot = [\n  1,\n]\ndemo.port = 1\n", "demo.port = 2\n"),
            ] {
                std::fs::write(&path, before).unwrap();
                let saved = reg.save_section(&path, "demo", &set(json!({"port": 2})));
                assert_eq!(saved.unwrap().settings.get::<Demo>().port, 2);
                assert_eq!(read(), after);
            }

            // One the save brings is refused, whether or not the file or environment has it.
            let text = "[demo]\nprot = 1\n";
            std::fs::write(&path, text).unwrap();
            for key in ["prot", "old", "new"] {
                let import = format!("[demo]\nport = 3\n{key} = 1\n");
                for error in [
                    reg.save_section(&path, "demo", &set(json!({"port": 3, key: 1}))),
                    reg.import_toml(&path, &import),
                ] {
                    let error = error.unwrap_err().to_string();
                    assert!(
                        error.contains(&format!("unknown field: found `{key}`")),
                        "{error}"
                    );
                    assert_eq!(read(), text);
                }
            }

            // An export leaves them out, so it can be imported.
            std::fs::write(&path, "[demo]\nprot = 1\nport = 3\n").unwrap();
            let exported = reg.export_toml(&path, &|_, _| false).unwrap();
            assert_eq!(exported, "[demo]\nport = 3\n");
            Ok(())
        });
    }

    /// The file still has to load without the environment when an unknown key is in it.
    #[test]
    fn an_unknown_key_hides_no_need_for_the_environment() {
        Jail::expect_with(|jail| {
            let path = jail.directory().join("truckbed.toml");
            jail.set_env("TRUCKBED__DEMO__PORT", "9000");
            std::fs::write(&path, "[demo]\nprot = 1\n").unwrap();
            let needs = json!({"name": "needs 9000"}).as_object().unwrap().clone();
            let saved = registry().save_section(&path, "demo", &needs);
            assert!(matches!(saved, Err(SettingsError::NeedsEnvironment(_))));
            Ok(())
        });
    }

    #[test]
    fn validation_errors_name_the_section() {
        Jail::expect_with(|jail| {
            jail.set_env("TRUCKBED__DEMO__PORT", "0");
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
            jail.create_file("truckbed.toml", "[nope]\nx = 1\n")?;
            let path = jail.directory().join("truckbed.toml");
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
        assert_eq!(port["x-env"], "TRUCKBED__DEMO__PORT");
        assert_eq!(schema["properties"]["demo"]["title"], "Demo");
    }

    #[test]
    fn save_section_validates_and_keeps_the_rest_of_the_file() {
        // Jail: env vars set by other tests (TRUCKBED__DEMO__*) must not leak in.
        Jail::expect_with(|_| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("truckbed.toml");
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

    /// A section may be written as a table, an inline table or dotted keys. A save changes
    /// the fields it was given and not one other byte.
    #[test]
    fn a_save_changes_only_its_own_fields() {
        Jail::expect_with(|_| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("truckbed.toml");
            let mut reg = both();
            reg.reserve("plugin");
            let set = |v: Value| v.as_object().unwrap().clone();
            let saved = |text: &str, section: &str, fields: Value| {
                std::fs::write(&path, text).unwrap();
                reg.save_section(&path, section, &set(fields))
                    .unwrap_or_else(|e| panic!("{text}: {e}"));
                std::fs::read_to_string(&path).unwrap()
            };

            // Each `{}` is what the save changes.
            let file = |demo: &str, speed: &str| {
                format!(
                    "# Mine. Don't touch.\n\
                     demo = {{ port = 9000, name = {demo} }} # inline\n\
                     extras.listen   =   'there'   # dotted\n\
                     extras.speed = {speed} # fast enough\n\n\
                     # [other]\n\
                     # off = true\n\n\
                     [plugin]\n\
                     hook = {{ url = \"https://x\", count = 3 }}\n\n\
                     [other]   # not TruckBed's\n\
                     x = [ 1,2 ]\n\
                     # The end.\n"
                )
            };
            let before = file("\"Home\"", "2");
            assert_eq!(
                saved(&before, "demo", json!({"name": "Den"})),
                file("\"Den\"", "2")
            );
            assert_eq!(
                saved(&before, "extras", json!({"speed": 7})),
                file("\"Home\"", "7")
            );

            // Fields are added to and removed from an inline table as well.
            let inline = "demo = { port = 9000 }\n# end\n";
            assert_eq!(
                saved(inline, "demo", json!({"name": "Den"})),
                "demo = { port = 9000, name = \"Den\" }\n# end\n"
            );
            assert_eq!(
                saved(
                    "demo = { port = 9000, name = \"Den\" }\n",
                    "demo",
                    json!({"name": null})
                ),
                "demo = { port = 9000 }\n"
            );

            // A field that goes back to its default leaves the comments above it.
            let notes =
                "[demo]\n# port = 1\nport = 2\n\n# about the name\nname = \"x\"\n\n[other]\n";
            assert_eq!(
                saved(notes, "demo", json!({"port": null})),
                "[demo]\n# port = 1\n\n# about the name\nname = \"x\"\n\n[other]\n"
            );
            assert_eq!(
                saved(notes, "demo", json!({"name": null})),
                "[demo]\n# port = 1\nport = 2\n\n# about the name\n\n[other]\n"
            );

            // A plugin's table.
            std::fs::write(&path, &before).unwrap();
            let hook = reg
                .save_table(
                    &path,
                    "plugin",
                    "hook",
                    &set(json!({"count": 4})),
                    &[],
                    |_| Ok(()),
                )
                .unwrap();
            assert_eq!(Value::Object(hook), json!({"url": "https://x", "count": 4}));
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                before.replace("count = 3", "count = 4")
            );
            Ok(())
        });
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(default, deny_unknown_fields)]
    struct Extras {
        /// Speed
        ///
        /// How fast it goes. Wrapped
        /// over two lines.
        #[schemars(extend("x-advanced" = true, "x-docs" = "settings.md#speed"))]
        speed: u32,
        /// Where it listens.
        #[schemars(extend("x-category" = "networking"))]
        listen: String,
        /// A key.
        #[schemars(extend("x-secret" = true))]
        key: Option<String>,
    }

    impl Default for Extras {
        fn default() -> Self {
            Self {
                speed: 1,
                listen: "here".into(),
                key: None,
            }
        }
    }

    impl SettingsSection for Extras {
        const KEY: &'static str = "extras";
        const TITLE: &'static str = "Extras";
        const AREA: SettingsArea = SettingsArea::Transcoding;
        const CATEGORY: &'static str = "transcoding";
    }

    fn both() -> SettingsRegistry {
        let mut registry = registry();
        registry.register::<Extras>();
        registry
    }

    /// Environment values are text. A text setting takes them as they are, whatever they
    /// look like; the other types are read from them.
    #[test]
    fn a_text_setting_takes_any_environment_value() {
        Jail::expect_with(|jail| {
            jail.create_file("truckbed.toml", "[demo]\nname = \"file\"\nport = 1\n")?;
            let path = jail.directory().join("truckbed.toml");
            jail.set_env("TRUCKBED__DEMO__PORT", "9000");
            for (value, name) in [
                ("1984", "1984"),
                ("007", "007"),
                ("1.50", "1.50"),
                ("-3", "-3"),
                ("true", "true"),
                ("[a, b]", "[a, b]"),
                ("{a=1}", "{a=1}"),
                (" 12 ", "12"),
                ("plain, text", "plain, text"),
                // Double quotes around the whole value are taken off.
                ("\"1984\"", "1984"),
            ] {
                jail.set_env("TRUCKBED__DEMO__NAME", value);
                jail.set_env("TRUCKBED__EXTRAS__KEY", value);
                let loaded = both()
                    .load(Some(&path))
                    .unwrap_or_else(|e| panic!("{value}: {e}"));
                assert_eq!(loaded.settings.get::<Demo>().name, name, "{value}");
                assert_eq!(loaded.settings.get::<Demo>().port, 9000);
                assert_eq!(
                    loaded.settings.get::<Extras>().key.as_deref(),
                    Some(name),
                    "{value}"
                );
                // A save validates the same values.
                let speed = json!({"speed": 2}).as_object().unwrap().clone();
                let saved = both().save_section(&path, "extras", &speed).unwrap();
                assert_eq!(saved.settings.get::<Demo>().name, name, "{value}");
            }
            Ok(())
        });
    }

    /// The file has to load once an environment variable is gone. One that already doesn't
    /// load without its environment can still be saved.
    #[test]
    fn a_save_leaves_a_file_that_loads_without_the_environment() {
        Jail::expect_with(|jail| {
            let path = jail.directory().join("truckbed.toml");
            let reg = both();
            let set = |v: Value| v.as_object().unwrap().clone();
            jail.set_env("TRUCKBED__DEMO__PORT", "9000");
            let needs = set(json!({"name": "needs 9000"}));
            let import = "[demo]\nname = \"needs 9000\"\n";
            for error in [
                reg.save_section(&path, "demo", &needs).unwrap_err(),
                reg.import_toml(&path, import).unwrap_err(),
            ] {
                let error = error.to_string();
                assert!(
                    error.contains("environment") && error.contains("name needs port 9000"),
                    "{error}"
                );
                assert!(!path.exists(), "a refused save writes nothing");
            }

            // Written by hand: it loads here, and saves go on working.
            jail.create_file("truckbed.toml", import)?;
            reg.load(Some(&path)).unwrap();
            for (section, fields) in [
                ("extras", json!({"speed": 3})),
                ("demo", json!({"name": "needs 9000"})),
                ("demo", json!({"name": "free"})),
            ] {
                reg.save_section(&path, section, &set(fields)).unwrap();
            }
            assert!(reg.save_section(&path, "demo", &needs).is_err());
            Ok(())
        });
    }

    #[test]
    fn errors_name_a_secret_and_never_print_it() {
        Jail::expect_with(|jail| {
            let path = jail.directory().join("truckbed.toml");
            for (file, needles) in [
                (
                    "[extras]\nkey = 12345678\n",
                    ["extras.key", "expected a string"],
                ),
                (
                    "[extras]\nkey = [12345678]\n",
                    ["extras.key", "expected a string"],
                ),
                ("[extras]\nkey = \"12345678\n", ["line 2", "column"]),
                (
                    "extras = { key = \"12345678\" oops }\n",
                    ["line 1", "column"],
                ),
            ] {
                std::fs::write(&path, file).unwrap();
                let speed = json!({"speed": 2}).as_object().unwrap().clone();
                for error in [
                    both().load(Some(&path)).unwrap_err(),
                    both().save_section(&path, "extras", &speed).unwrap_err(),
                    both()
                        .import_toml(&jail.directory().join("new.toml"), file)
                        .unwrap_err(),
                ] {
                    let error = format!("{error} {error:?}");
                    assert!(!error.contains("12345678"), "{file}: {error}");
                    for needle in needles {
                        assert!(error.contains(needle), "{file}: no {needle} in {error}");
                    }
                }
            }
            // Other settings still say what was found.
            std::fs::write(&path, "[demo]\nport = \"high\"\n").unwrap();
            let error = both().load(Some(&path)).unwrap_err().to_string();
            assert!(
                error.contains("high") && error.contains("demo.port"),
                "{error}"
            );
            Ok(())
        });
    }

    #[test]
    fn schema_has_categories_docs_links_and_joined_text() {
        let schema = both().json_schema();
        let extras = &schema["properties"]["extras"];
        assert_eq!(extras["x-category"], "transcoding");
        assert_eq!(extras["x-area"], "transcoding");
        assert_eq!(schema["properties"]["demo"]["x-area"], "server");
        assert_eq!(both().area("demo"), Some(SettingsArea::Server));
        assert_eq!(both().area("nope"), None);
        let speed = &extras["properties"]["speed"];
        assert_eq!(speed["x-category"], "transcoding", "inherited");
        assert_eq!(speed["x-advanced"], true);
        assert_eq!(speed["x-docs"], format!("{DOCS_BASE}settings.md#speed"));
        assert_eq!(speed["title"], "Speed");
        assert_eq!(
            speed["description"],
            "How fast it goes. Wrapped over two lines."
        );
        assert_eq!(extras["properties"]["listen"]["x-category"], "networking");
        assert_eq!(schema["properties"]["demo"]["x-category"], "general");
    }

    #[test]
    fn versions_diff_export_and_import() {
        Jail::expect_with(|jail| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("truckbed.toml");
            let reg = both();
            let before = reg.load(Some(&path)).unwrap().settings;
            let v1 = reg.versions(&before);

            // Two sections in one save; a bad value in either means nothing is written.
            let mut changes = BTreeMap::new();
            changes.insert(
                "demo".to_owned(),
                json!({"port": 0}).as_object().unwrap().clone(),
            );
            changes.insert(
                "extras".to_owned(),
                json!({"speed": 5}).as_object().unwrap().clone(),
            );
            assert!(reg.save_sections(&path, &changes).is_err());
            assert!(!path.exists());
            changes.insert(
                "demo".to_owned(),
                json!({"port": 9000}).as_object().unwrap().clone(),
            );
            changes.insert(
                "extras".to_owned(),
                json!({"speed": 5, "key": "s3cret"})
                    .as_object()
                    .unwrap()
                    .clone(),
            );
            let after = reg.save_sections(&path, &changes).unwrap().settings;

            let v2 = reg.versions(&after);
            assert_ne!(v1["demo"], v2["demo"]);
            assert_eq!(
                reg.versions(&reg.load(Some(&path)).unwrap().settings),
                v2,
                "stable"
            );

            let diff = reg.diff(&before, &after);
            let keys: Vec<_> = diff
                .iter()
                .map(|c| format!("{}.{}", c.section, c.key))
                .collect();
            assert_eq!(keys, ["demo.port", "extras.key", "extras.speed"]);
            assert_eq!(diff[1].to, MASK, "secrets are masked");
            assert_eq!(diff[1].from, Value::Null);
            assert!(
                !reg.needs_metadata_refresh(&diff),
                "no x-rescan setting changed"
            );
            let renamed = SettingChange {
                section: "demo".into(),
                key: "name".into(),
                from: Value::Null,
                to: json!("x"),
            };
            assert!(reg.needs_metadata_refresh(&[renamed]));

            let exported = reg.export_toml(&path, &|_, _| false).unwrap();
            assert!(exported.contains("port = 9000"), "{exported}");
            assert!(
                !exported.contains("s3cret") && !exported.contains("key ="),
                "{exported}"
            );
            assert!(
                !exported.contains("name ="),
                "defaults stay out: {exported}"
            );

            // Import into a fresh file: same values, minus the secret.
            let other = dir.path().join("other.toml");
            let imported = reg.import_toml(&other, &exported).unwrap().settings;
            assert_eq!(imported.get::<Demo>().port, 9000);
            assert_eq!(imported.get::<Extras>().speed, 5);
            assert_eq!(imported.get::<Extras>().key, None);
            assert!(reg.import_toml(&other, "[nope]\nx = 1\n").is_err());
            assert!(reg.import_toml(&other, "not toml [").is_err());

            // Settings from environment variables neither leave nor enter the file.
            jail.set_env("TRUCKBED__DEMO__PORT", "7000");
            let exported = reg.export_toml(&path, &|_, _| false).unwrap();
            assert!(!exported.contains("port"), "{exported}");
            let third = dir.path().join("third.toml");
            reg.import_toml(&third, "[demo]\nport = 9100\nname = \"x\"\n")
                .unwrap();
            let written = std::fs::read_to_string(&third).unwrap();
            assert!(
                !written.contains("port") && written.contains("name"),
                "{written}"
            );
            Ok(())
        });
    }

    #[test]
    fn reserved_tables_are_stored_exported_and_imported() {
        Jail::expect_with(|jail| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("truckbed.toml");
            let mut reg = registry();
            reg.reserve("plugin");
            let set = |v: Value| v.as_object().unwrap().clone();

            assert!(reg.table(Some(&path), "plugin", "hook").unwrap().is_empty());
            let secrets = vec!["token".to_owned()];
            let saved = reg
                .save_table(
                    &path,
                    "plugin",
                    "hook",
                    &set(json!({"url": "https://x", "token": "t0p", "count": 3})),
                    &secrets,
                    |t| {
                        (t.get("count") != Some(&json!(99)))
                            .then_some(())
                            .ok_or("too many".into())
                    },
                )
                .unwrap();
            assert_eq!(saved["url"], "https://x");
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(
                text.contains("[plugin.hook]") && !text.contains("[plugin]\n"),
                "{text}"
            );
            // No warning for the reserved table; registered sections still load.
            let loaded = reg.load(Some(&path)).unwrap();
            assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);

            // The check sees the result and can refuse it; masked secrets keep their value.
            let err = reg
                .save_table(
                    &path,
                    "plugin",
                    "hook",
                    &set(json!({"count": 99})),
                    &secrets,
                    |t| {
                        (t.get("count") != Some(&json!(99)))
                            .then_some(())
                            .ok_or("too many".into())
                    },
                )
                .unwrap_err();
            assert!(err.to_string().contains("[plugin.hook]: too many"), "{err}");
            let saved = reg
                .save_table(
                    &path,
                    "plugin",
                    "hook",
                    &set(json!({"token": MASK, "count": null, "mode": "slow"})),
                    &secrets,
                    |_| Ok(()),
                )
                .unwrap();
            assert_eq!(saved.get("token"), Some(&json!("t0p")));
            assert_eq!(saved.get("count"), None);
            assert!(matches!(
                reg.save_table(&path, "demo", "x", &Map::new(), &[], |_| Ok(())),
                Err(SettingsError::UnknownSection(_))
            ));

            // Environment variables: TRUCKBED__PLUGIN__HOOK__URL.
            jail.set_env("TRUCKBED__PLUGIN__HOOK__URL", "https://env");
            assert_eq!(
                reg.table(Some(&path), "plugin", "hook").unwrap()["url"],
                "https://env"
            );
            assert!(reg.env_overrides().contains(&"plugin.hook.url".to_owned()));

            // Export leaves out secrets and env-set values; import writes the rest back.
            let exported = reg
                .export_toml(&path, &|name, field| name == "hook" && field == "token")
                .unwrap();
            assert!(
                exported.contains("[plugin.hook]\nmode = \"slow\""),
                "{exported}"
            );
            assert!(
                !exported.contains("t0p") && !exported.contains("url"),
                "{exported}"
            );
            let other = dir.path().join("other.toml");
            reg.import_toml(
                &other,
                "[plugin.hook]\nurl = \"https://y\"\nmode = \"fast\"\n",
            )
            .unwrap();
            let written = std::fs::read_to_string(&other).unwrap();
            assert!(
                written.contains("mode = \"fast\"") && !written.contains("url"),
                "{written}"
            );

            // An import's tables are checked by their owner too: a refusal keeps the whole
            // file as it was, and a masked secret keeps its value.
            let before = std::fs::read_to_string(&path).unwrap();
            let secret = |name: &str, field: &str| name == "hook" && field == "token";
            let check = |name: &str, table: &Map<String, Value>| {
                assert_eq!((name, &table["url"]), ("hook", &json!("https://env")));
                let refused = table.get("count") == Some(&json!(99));
                (!refused).then_some(()).ok_or("too many".to_owned())
            };
            let import = |text: &str| {
                let sections = reg.read_import(text).unwrap();
                reg.import(&path, &sections, &secret, &check)
            };
            let err = import("[demo]\nport = 9400\n[plugin.hook]\ncount = 99\n").unwrap_err();
            assert!(err.to_string().contains("[plugin.hook]: too many"), "{err}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
            import("[plugin.hook]\ncount = 3\ntoken = \"********\"\n").unwrap();
            let table = reg.table(Some(&path), "plugin", "hook").unwrap();
            assert_eq!(table["token"], "t0p");
            assert_eq!(table["count"], 3);
            // A save of sections doesn't take them: nothing would check them.
            let mut sections = BTreeMap::new();
            sections.insert("plugin".to_owned(), set(json!({"hook": {"count": 99}})));
            assert!(matches!(
                reg.save_sections(&path, &sections),
                Err(SettingsError::UnknownSection(_))
            ));
            Ok(())
        });
    }

    #[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
    #[serde(default, deny_unknown_fields)]
    struct Mail {
        host: Option<String>,
        note: Option<String>,
        #[schemars(extend("x-secret" = true, "x-secret-for" = ["host"]))]
        password: Option<String>,
    }

    impl SettingsSection for Mail {
        const KEY: &'static str = "mail";
        const TITLE: &'static str = "Mail";
        const AREA: SettingsArea = SettingsArea::Email;
    }

    /// A saved secret stays with the place it was entered for. A place the environment sets
    /// doesn't change with a save, so a save of it asks for nothing.
    #[test]
    fn a_saved_secret_is_asked_for_again_when_its_place_changes() {
        Jail::expect_with(|jail| {
            let mut reg = SettingsRegistry::new();
            reg.register::<Mail>();
            let path = jail.directory().join("truckbed.toml");
            let save = |values: Value| reg.save_section(&path, "mail", values.as_object().unwrap());
            save(json!({"host": "a", "password": "s3cret"})).unwrap();
            let err = save(json!({"host": "b"})).unwrap_err();
            let message = err.to_string();
            assert!(matches!(err, SettingsError::SecretRequired { .. }));
            assert!(message.contains("host changed"), "{message}");
            assert!(!message.contains("s3cret"), "{message}");

            // The environment moves the host: other settings still save.
            jail.set_env("TRUCKBED__MAIL__HOST", "env");
            let loaded = save(json!({"note": "x"})).unwrap();
            assert_eq!(loaded.settings.get::<Mail>().host.as_deref(), Some("env"));
            let sections = reg.read_import("[mail]\nhost = \"b\"\n").unwrap();
            reg.import(&path, &sections, &|_, _| false, &|_, _| Ok(()))
                .unwrap();
            assert!(
                std::fs::read_to_string(&path)
                    .unwrap()
                    .contains("host = \"a\"")
            );

            Ok(())
        });
    }

    /// A secret the environment sets stays with its place too: a save that moves the place
    /// has to bring the same secret, which is compared and never written.
    #[test]
    fn a_secret_from_the_environment_is_confirmed_when_its_place_changes() {
        Jail::expect_with(|jail| {
            let mut reg = SettingsRegistry::new();
            reg.register::<Mail>();
            let path = jail.directory().join("truckbed.toml");
            let save = |values: Value| reg.save_section(&path, "mail", values.as_object().unwrap());
            let file = || std::fs::read_to_string(&path).unwrap_or_default();
            save(json!({"host": "a"})).unwrap();
            jail.set_env("TRUCKBED__MAIL__PASSWORD", "from-env");

            // Not brought, masked, cleared or wrong: refused, and nothing is written.
            for fields in [
                json!({"host": "b"}),
                json!({"host": "b", "password": MASK}),
                json!({"host": "b", "password": null}),
                json!({"host": "b", "password": "guess"}),
                json!({"host": null}),
            ] {
                let err = save(fields.clone()).unwrap_err();
                let message = err.to_string();
                assert!(
                    matches!(err, SettingsError::SecretFromEnvironment { .. }),
                    "{fields}: {message}"
                );
                assert!(message.contains("host changed"), "{message}");
                assert!(!message.contains("from-env"), "{message}");
                assert!(file().contains("host = \"a\""), "{fields}: {}", file());
            }
            let sections = reg.read_import("[mail]\nhost = \"b\"\n").unwrap();
            let err = reg
                .import(&path, &sections, &|_, _| false, &|_, _| Ok(()))
                .unwrap_err();
            assert!(matches!(err, SettingsError::SecretFromEnvironment { .. }));

            // Other settings, and the host as it is, save without it.
            save(json!({"note": "x"})).unwrap();
            save(json!({"host": "a", "note": "y"})).unwrap();

            // Brought and the same: the place moves, and the file doesn't get the secret.
            let loaded = save(json!({"host": "b", "password": "from-env"})).unwrap();
            assert_eq!(loaded.settings.get::<Mail>().host.as_deref(), Some("b"));
            assert!(file().contains("host = \"b\""), "{}", file());
            assert!(!file().contains("from-env"), "{}", file());
            assert!(!file().contains("password"), "{}", file());

            // A place the environment sets too doesn't move with a save: nothing to confirm.
            jail.set_env("TRUCKBED__MAIL__HOST", "env-host");
            save(json!({"host": "c"})).unwrap();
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

    #[cfg(unix)]
    #[test]
    fn the_settings_file_is_private_and_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.toml");
        let reg = registry();
        let port = |n: u16| json!({ "port": n }).as_object().unwrap().clone();

        reg.save_section(&path, "demo", &port(9001)).unwrap();
        assert_eq!(mode(&path), 0o600, "a new file is only for its owner");

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        reg.save_section(&path, "demo", &port(9002)).unwrap();
        assert_eq!(mode(&path), 0o640, "a rewrite keeps the owner's choice");
        assert!(std::fs::read_to_string(&path).unwrap().contains("9002"));

        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["truckbed.toml"], "no temp file stays behind");
    }
}
