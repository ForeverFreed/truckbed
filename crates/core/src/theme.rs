//! Themes: the built-in ones, custom themes' colors, and which theme someone sees.
//!
//! A theme is named by a [`ThemeId`]. The built-in themes' colors live in the web UI; the
//! server knows their names, whether each is dark or light, and which are animated. A
//! custom theme is a set of colors ([`ThemeColors`]) kept by the server.

use std::str::FromStr;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::model::{BuiltinTheme, ColorScheme};

impl BuiltinTheme {
    /// The theme a server starts with, and the one a missing dark theme falls back to.
    pub const DEFAULT: Self = Self::Dark;
    /// The theme a missing light theme falls back to.
    pub const DEFAULT_LIGHT: Self = Self::Light;

    /// The English name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "TruckBed Dark",
            Self::Light => "Light",
            Self::Graphite => "Graphite",
            Self::Midnight => "Midnight",
            Self::Paper => "Paper",
            Self::Fjord => "Fjord",
            Self::Forest => "Forest",
            Self::Amber => "Amber",
            Self::Aurora => "Aurora",
            Self::Ember => "Ember",
            Self::Starfield => "Starfield",
        }
    }

    pub fn scheme(self) -> ColorScheme {
        match self {
            Self::Light | Self::Paper => ColorScheme::Light,
            Self::Dark
            | Self::Graphite
            | Self::Midnight
            | Self::Fjord
            | Self::Forest
            | Self::Amber
            | Self::Aurora
            | Self::Ember
            | Self::Starfield => ColorScheme::Dark,
        }
    }

    /// The background behind the page moves. On TVs and with reduced motion it stays still.
    pub fn animated(self) -> bool {
        matches!(self, Self::Aurora | Self::Ember | Self::Starfield)
    }
}

/// Names a theme: a built-in theme by its name (`dark`, `aurora`), a custom theme as
/// `custom-<id>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ThemeId {
    Builtin(BuiltinTheme),
    Custom(i64),
}

impl ThemeId {
    pub const DEFAULT: Self = Self::Builtin(BuiltinTheme::DEFAULT);
    pub const DEFAULT_LIGHT: Self = Self::Builtin(BuiltinTheme::DEFAULT_LIGHT);
}

const CUSTOM_PREFIX: &str = "custom-";

impl std::fmt::Display for ThemeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Builtin(theme) => f.write_str(theme.as_str()),
            Self::Custom(id) => write!(f, "{CUSTOM_PREFIX}{id}"),
        }
    }
}

impl FromStr for ThemeId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Ok(theme) = s.parse::<BuiltinTheme>() {
            return Ok(Self::Builtin(theme));
        }
        s.strip_prefix(CUSTOM_PREFIX)
            // Digits only: `i64`'s parser would also take a sign.
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|id| id.parse().ok())
            .map(Self::Custom)
            .ok_or_else(|| format!("`{s}` names no theme"))
    }
}

impl TryFrom<String> for ThemeId {
    type Error = String;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<ThemeId> for String {
    fn from(id: ThemeId) -> Self {
        id.to_string()
    }
}

impl From<BuiltinTheme> for ThemeId {
    fn from(theme: BuiltinTheme) -> Self {
        Self::Builtin(theme)
    }
}

/// The theme a server or a person uses: one theme, or a dark and a light one that follow the
/// device's light or dark setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct ThemeChoice {
    /// Follow the device: `darkTheme` while it is set to dark, `lightTheme` while it is set
    /// to light. When `false`, `theme` is used whatever the device says.
    pub match_device: bool,
    /// The theme when `matchDevice` is `false`.
    #[schema(value_type = String)]
    pub theme: ThemeId,
    /// A dark theme, for `matchDevice`.
    #[schema(value_type = String)]
    pub dark_theme: ThemeId,
    /// A light theme, for `matchDevice`.
    #[schema(value_type = String)]
    pub light_theme: ThemeId,
}

impl Default for ThemeChoice {
    fn default() -> Self {
        Self {
            match_device: false,
            theme: ThemeId::DEFAULT,
            dark_theme: ThemeId::DEFAULT,
            light_theme: ThemeId::DEFAULT_LIGHT,
        }
    }
}

impl ThemeChoice {
    /// The themes the choice can show: both of the pair with `match_device`, else the one.
    pub fn shown(&self) -> Vec<ThemeId> {
        if self.match_device {
            vec![self.dark_theme, self.light_theme]
        } else {
            vec![self.theme]
        }
    }

    /// Why the choice can't be used as it is, if it can't: a theme it shows doesn't exist
    /// or isn't allowed, or one of the pair is on the wrong side. `scheme_of` answers
    /// `None` for a theme that doesn't exist.
    pub fn problem(
        &self,
        scheme_of: impl Fn(ThemeId) -> Option<ColorScheme>,
        allowed: impl Fn(ThemeId) -> bool,
    ) -> Option<String> {
        for id in self.shown() {
            if scheme_of(id).is_none() {
                return Some(format!("there is no theme `{id}`"));
            }
            if !allowed(id) {
                return Some(format!("the theme `{id}` isn't one you may pick"));
            }
        }
        if self.match_device {
            if scheme_of(self.dark_theme) != Some(ColorScheme::Dark) {
                return Some(format!("`{}` isn't a dark theme", self.dark_theme));
            }
            if scheme_of(self.light_theme) != Some(ColorScheme::Light) {
                return Some(format!("`{}` isn't a light theme", self.light_theme));
            }
        }
        None
    }

    /// The choice with every theme it names existing and on its side: a missing `theme` or
    /// dark theme becomes the default theme, a missing light theme the default light one.
    /// Themes go away (a custom theme is deleted, or recoloured from dark to light) after a
    /// choice was saved.
    pub fn settled(&self, scheme_of: impl Fn(ThemeId) -> Option<ColorScheme>) -> Self {
        Self {
            match_device: self.match_device,
            theme: if scheme_of(self.theme).is_some() {
                self.theme
            } else {
                ThemeId::DEFAULT
            },
            dark_theme: if scheme_of(self.dark_theme) == Some(ColorScheme::Dark) {
                self.dark_theme
            } else {
                ThemeId::DEFAULT
            },
            light_theme: if scheme_of(self.light_theme) == Some(ColorScheme::Light) {
                self.light_theme
            } else {
                ThemeId::DEFAULT_LIGHT
            },
        }
    }
}

/// What a role lets its accounts do about themes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemePolicy {
    /// Its accounts choose their own theme. When `false` they see the server's.
    pub choose: bool,
    /// They may pick any theme, including ones added later.
    pub all: bool,
    /// The themes they may pick; only meaningful when `all` is false.
    pub ids: Vec<ThemeId>,
}

impl Default for ThemePolicy {
    /// Any theme: what a new role gets.
    fn default() -> Self {
        Self {
            choose: true,
            all: true,
            ids: Vec::new(),
        }
    }
}

impl ThemePolicy {
    /// An account in the role may pick this theme.
    pub fn allows(&self, id: ThemeId) -> bool {
        self.choose && (self.all || self.ids.contains(&id))
    }
}

/// A custom theme's colors, each `#rrggbb`. They are the color tokens of the web UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeColors {
    /// The page background.
    pub bg: String,
    /// Cards, the sidebar and panels.
    pub surface1: String,
    /// Menus, dialogs, inputs and hovered rows.
    pub surface2: String,
    /// Pressed and selected fills.
    pub surface3: String,
    /// Lines between and around things.
    pub border: String,
    /// Main text.
    pub text1: String,
    /// Secondary text.
    pub text2: String,
    /// Hints and disabled text.
    pub text3: String,
    /// The accent as a fill: primary buttons, progress, switches, selection.
    pub accent: String,
    /// The accent while hovered.
    pub accent_hover: String,
    /// Text and icons on the accent.
    pub on_accent: String,
    /// The accent as text, icons and focus rings.
    pub accent_text: String,
    pub success: String,
    pub warning: String,
    /// Destructive actions and errors, as a fill or an icon.
    pub danger: String,
    /// Error text.
    pub danger_text: String,
    pub info: String,
}

/// The least contrast between a custom theme's main text and what it sits on. Below it the
/// UI can't be read well enough to change the theme back.
pub const MIN_TEXT_CONTRAST: f64 = 3.0;

impl ThemeColors {
    /// Every color with its field name, in declaration order.
    pub fn fields(&self) -> [(&'static str, &str); 17] {
        [
            ("bg", &self.bg),
            ("surface1", &self.surface1),
            ("surface2", &self.surface2),
            ("surface3", &self.surface3),
            ("border", &self.border),
            ("text1", &self.text1),
            ("text2", &self.text2),
            ("text3", &self.text3),
            ("accent", &self.accent),
            ("accentHover", &self.accent_hover),
            ("onAccent", &self.on_accent),
            ("accentText", &self.accent_text),
            ("success", &self.success),
            ("warning", &self.warning),
            ("danger", &self.danger),
            ("dangerText", &self.danger_text),
            ("info", &self.info),
        ]
    }

    /// Every color is `#rrggbb`, and the main text can be read on the background and on
    /// every surface ([`MIN_TEXT_CONTRAST`]).
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in self.fields() {
            if Rgb::parse(value).is_none() {
                return Err(format!(
                    "`{name}` must be a color written as #rrggbb, not `{value}`"
                ));
            }
        }
        for (name, ground) in &self.fields()[..4] {
            let ratio = contrast(&self.text1, ground).unwrap_or(0.0);
            if ratio < MIN_TEXT_CONTRAST {
                return Err(format!(
                    "the main text can't be read on `{name}`: their contrast is {ratio:.1}:1 and must be at least {MIN_TEXT_CONTRAST}:1"
                ));
            }
        }
        Ok(())
    }

    /// The colors with their letters in lower case, as they are stored.
    pub fn normalized(mut self) -> Self {
        for value in [
            &mut self.bg,
            &mut self.surface1,
            &mut self.surface2,
            &mut self.surface3,
            &mut self.border,
            &mut self.text1,
            &mut self.text2,
            &mut self.text3,
            &mut self.accent,
            &mut self.accent_hover,
            &mut self.on_accent,
            &mut self.accent_text,
            &mut self.success,
            &mut self.warning,
            &mut self.danger,
            &mut self.danger_text,
            &mut self.info,
        ] {
            value.make_ascii_lowercase();
        }
        self
    }

    /// Light when black text reads better on the background than white text does.
    pub fn scheme(&self) -> ColorScheme {
        match Rgb::parse(&self.bg) {
            Some(bg) if bg.luminance() > LUMINANCE_MIDPOINT => ColorScheme::Light,
            _ => ColorScheme::Dark,
        }
    }
}

/// The luminance at which black and white contrast equally with a color.
const LUMINANCE_MIDPOINT: f64 = 0.179;

/// An sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Parses `#rrggbb`.
    pub fn parse(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Self(part(0)?, part(2)?, part(4)?))
    }

    /// Relative luminance, as WCAG 2 defines it: 0 for black, 1 for white.
    pub fn luminance(self) -> f64 {
        let channel = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(self.0) + 0.7152 * channel(self.1) + 0.0722 * channel(self.2)
    }
}

/// The WCAG 2 contrast ratio of two `#rrggbb` colors, 1 to 21; `None` when either isn't one.
pub fn contrast(a: &str, b: &str) -> Option<f64> {
    let (a, b) = (Rgb::parse(a)?.luminance(), Rgb::parse(b)?.luminance());
    let (lighter, darker) = if a > b { (a, b) } else { (b, a) };
    Some((lighter + 0.05) / (darker + 0.05))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default theme's colors, as a custom theme would carry them.
    pub(crate) fn dark() -> ThemeColors {
        ThemeColors {
            bg: "#0e0f11".into(),
            surface1: "#16181b".into(),
            surface2: "#1e2024".into(),
            surface3: "#272a2f".into(),
            border: "#2e3137".into(),
            text1: "#ecedee".into(),
            text2: "#a1a4aa".into(),
            text3: "#6b6f76".into(),
            accent: "#d40000".into(),
            accent_hover: "#e01b1b".into(),
            on_accent: "#ffffff".into(),
            accent_text: "#ecedee".into(),
            success: "#4caf7a".into(),
            warning: "#d9a441".into(),
            danger: "#e05a4f".into(),
            danger_text: "#ec6e64".into(),
            info: "#5b9bd5".into(),
        }
    }

    #[test]
    fn theme_ids_round_trip_as_strings() {
        for theme in BuiltinTheme::ALL {
            let id = ThemeId::Builtin(*theme);
            assert_eq!(id.to_string(), theme.as_str());
            assert_eq!(theme.as_str().parse::<ThemeId>().unwrap(), id);
        }
        assert_eq!("custom-12".parse::<ThemeId>().unwrap(), ThemeId::Custom(12));
        assert_eq!(ThemeId::Custom(12).to_string(), "custom-12");
        assert_eq!(
            serde_json::to_value(ThemeId::Custom(3)).unwrap(),
            serde_json::json!("custom-3")
        );
        assert_eq!(
            serde_json::from_value::<ThemeId>(serde_json::json!("fjord")).unwrap(),
            ThemeId::Builtin(BuiltinTheme::Fjord)
        );
        for bad in [
            "",
            "custom-",
            "custom--1",
            "custom-+1",
            "custom-x",
            "Dark",
            "neon",
        ] {
            assert!(bad.parse::<ThemeId>().is_err(), "{bad}");
            assert!(serde_json::from_value::<ThemeId>(serde_json::json!(bad)).is_err());
        }
    }

    #[test]
    fn there_are_eleven_built_in_themes_with_dark_and_light_and_animated_ones() {
        assert_eq!(BuiltinTheme::ALL.len(), 11);
        assert_eq!(BuiltinTheme::DEFAULT.scheme(), ColorScheme::Dark);
        assert_eq!(BuiltinTheme::DEFAULT_LIGHT.scheme(), ColorScheme::Light);
        let animated = BuiltinTheme::ALL.iter().filter(|t| t.animated()).count();
        assert_eq!(animated, 3);
        let mut names: Vec<_> = BuiltinTheme::ALL.iter().map(|t| t.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 11, "every theme has its own name");
    }

    #[test]
    fn contrast_matches_wcag() {
        assert!((contrast("#000000", "#ffffff").unwrap() - 21.0).abs() < 1e-9);
        assert!((contrast("#ffffff", "#ffffff").unwrap() - 1.0).abs() < 1e-9);
        // WCAG's own example: #767676 on white is the lightest gray that passes 4.5:1.
        let gray = contrast("#767676", "#FFFFFF").unwrap();
        assert!((4.5..4.6).contains(&gray), "{gray}");
        assert_eq!(contrast("#fff", "#000000"), None);
        assert_eq!(contrast("red", "#000000"), None);
    }

    #[test]
    fn colours_are_validated() {
        assert_eq!(dark().validate(), Ok(()));
        assert_eq!(dark().scheme(), ColorScheme::Dark);

        let short = ThemeColors {
            accent: "#fa0".into(),
            ..dark()
        };
        assert!(short.validate().unwrap_err().contains("`accent`"));
        let named = ThemeColors {
            info: "blue".into(),
            ..dark()
        };
        assert!(named.validate().unwrap_err().contains("`info`"));
        let accent_text = ThemeColors {
            accent_text: "white".into(),
            ..dark()
        };
        let problem = accent_text.validate().unwrap_err();
        assert!(problem.contains("`accentText`"), "{problem}");

        let unreadable = ThemeColors {
            text1: "#333333".into(),
            ..dark()
        };
        assert!(unreadable.validate().unwrap_err().contains("can't be read"));
        // Readable on the background but not on a surface.
        let surface = ThemeColors {
            surface3: "#d0d0d0".into(),
            ..dark()
        };
        assert!(surface.validate().unwrap_err().contains("`surface3`"));

        let light = ThemeColors {
            bg: "#FAFAFA".into(),
            surface1: "#ffffff".into(),
            surface2: "#f0f0f0".into(),
            surface3: "#e4e4e4".into(),
            text1: "#1A1A1A".into(),
            accent_text: "#9A5B00".into(),
            ..dark()
        };
        assert_eq!(light.validate(), Ok(()));
        assert_eq!(light.scheme(), ColorScheme::Light);
        let stored = light.normalized();
        assert_eq!(stored.bg, "#fafafa");
        assert_eq!(stored.text1, "#1a1a1a");
        assert_eq!(stored.accent_text, "#9a5b00");
    }

    #[test]
    fn the_field_list_names_every_colour() {
        let json = serde_json::to_value(dark()).unwrap();
        let keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut fields: Vec<&str> = dark().fields().iter().map(|(name, _)| *name).collect();
        fields.sort_unstable();
        assert_eq!(keys, fields, "serde_json's map is sorted by key");
        for (name, value) in dark().fields() {
            assert_eq!(json[name], value);
            let mut without = json.clone();
            without.as_object_mut().unwrap().remove(name);
            assert!(
                serde_json::from_value::<ThemeColors>(without).is_err(),
                "`{name}` is required"
            );
        }
    }

    fn scheme_of(id: ThemeId) -> Option<ColorScheme> {
        match id {
            ThemeId::Builtin(theme) => Some(theme.scheme()),
            ThemeId::Custom(1) => Some(ColorScheme::Light),
            ThemeId::Custom(_) => None,
        }
    }

    #[test]
    fn a_choice_names_existing_themes_on_their_side() {
        let any = |_| true;
        let one = ThemeChoice {
            theme: ThemeId::Custom(1),
            ..ThemeChoice::default()
        };
        assert_eq!(one.shown(), [ThemeId::Custom(1)]);
        assert_eq!(one.problem(scheme_of, any), None);
        assert!(
            one.problem(scheme_of, |id| id != ThemeId::Custom(1))
                .unwrap()
                .contains("may pick")
        );

        let gone = ThemeChoice {
            theme: ThemeId::Custom(9),
            ..ThemeChoice::default()
        };
        assert!(gone.problem(scheme_of, any).unwrap().contains("no theme"));
        assert_eq!(gone.settled(scheme_of), ThemeChoice::default());

        // Only the themes a choice shows are checked: the pair is unused here.
        let unused_pair = ThemeChoice {
            dark_theme: ThemeId::Custom(9),
            light_theme: ThemeId::Custom(9),
            ..ThemeChoice::default()
        };
        assert_eq!(unused_pair.problem(scheme_of, any), None);
        assert_eq!(unused_pair.settled(scheme_of), ThemeChoice::default());

        let pair = ThemeChoice {
            match_device: true,
            theme: ThemeId::DEFAULT,
            dark_theme: BuiltinTheme::Aurora.into(),
            light_theme: ThemeId::Custom(1),
        };
        assert_eq!(
            pair.shown(),
            [BuiltinTheme::Aurora.into(), ThemeId::Custom(1)]
        );
        assert_eq!(pair.problem(scheme_of, any), None);
        assert_eq!(pair.settled(scheme_of), pair);

        let swapped = ThemeChoice {
            dark_theme: pair.light_theme,
            light_theme: pair.dark_theme,
            ..pair
        };
        assert!(
            swapped
                .problem(scheme_of, any)
                .unwrap()
                .contains("isn't a dark theme")
        );
        assert_eq!(
            swapped.settled(scheme_of),
            ThemeChoice {
                match_device: true,
                ..ThemeChoice::default()
            }
        );
    }

    #[test]
    fn a_policy_allows_all_or_its_list() {
        let all = ThemePolicy::default();
        assert!(all.allows(ThemeId::Custom(5)));
        let some = ThemePolicy {
            choose: true,
            all: false,
            ids: vec![BuiltinTheme::Light.into()],
        };
        assert!(some.allows(BuiltinTheme::Light.into()));
        assert!(!some.allows(ThemeId::DEFAULT));
        let none = ThemePolicy {
            choose: false,
            ..ThemePolicy::default()
        };
        assert!(!none.allows(ThemeId::DEFAULT));
    }

    #[test]
    fn a_choice_reads_missing_fields_as_defaults() {
        let choice: ThemeChoice =
            serde_json::from_value(serde_json::json!({"theme": "paper"})).unwrap();
        assert_eq!(
            choice,
            ThemeChoice {
                theme: BuiltinTheme::Paper.into(),
                ..ThemeChoice::default()
            }
        );
        assert_eq!(
            serde_json::to_value(ThemeChoice::default()).unwrap(),
            serde_json::json!({
                "matchDevice": false, "theme": "dark", "darkTheme": "dark", "lightTheme": "light",
            })
        );
    }
}
