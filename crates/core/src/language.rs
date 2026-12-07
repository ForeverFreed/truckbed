//! Language codes, and the default audio and subtitle languages an account or a role sets
//! (`docs/decisions.md`, "Default audio and subtitle languages").
//!
//! Files tag their tracks with ISO 639-2 codes in either form (`ger` or `deu`), sometimes
//! with ISO 639-1 (`de`) or a region (`pt-BR`). TruckBed stores one form, ISO 639-2/B
//! (`ger`), and treats every form of a language as that one. The web UI keeps the same
//! table in `apps/ui/src/lib/languages.ts`; a test below holds the two equal.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub use crate::model::SubtitleMode;

/// Every ISO 639-1 language: `(639-1, 639-2/B, 639-2/T or "" when it is the B code, English name)`.
const TABLE: &[(&str, &str, &str, &str)] = &[
    ("aa", "aar", "", "afar"),
    ("ab", "abk", "", "abkhazian"),
    ("ae", "ave", "", "avestan"),
    ("af", "afr", "", "afrikaans"),
    ("ak", "aka", "", "akan"),
    ("am", "amh", "", "amharic"),
    ("an", "arg", "", "aragonese"),
    ("ar", "ara", "", "arabic"),
    ("as", "asm", "", "assamese"),
    ("av", "ava", "", "avaric"),
    ("ay", "aym", "", "aymara"),
    ("az", "aze", "", "azerbaijani"),
    ("ba", "bak", "", "bashkir"),
    ("be", "bel", "", "belarusian"),
    ("bg", "bul", "", "bulgarian"),
    ("bi", "bis", "", "bislama"),
    ("bm", "bam", "", "bambara"),
    ("bn", "ben", "", "bengali"),
    ("bo", "tib", "bod", "tibetan"),
    ("br", "bre", "", "breton"),
    ("bs", "bos", "", "bosnian"),
    ("ca", "cat", "", "catalan"),
    ("ce", "che", "", "chechen"),
    ("ch", "cha", "", "chamorro"),
    ("co", "cos", "", "corsican"),
    ("cr", "cre", "", "cree"),
    ("cs", "cze", "ces", "czech"),
    ("cu", "chu", "", "church slavic"),
    ("cv", "chv", "", "chuvash"),
    ("cy", "wel", "cym", "welsh"),
    ("da", "dan", "", "danish"),
    ("de", "ger", "deu", "german"),
    ("dv", "div", "", "divehi"),
    ("dz", "dzo", "", "dzongkha"),
    ("ee", "ewe", "", "ewe"),
    ("el", "gre", "ell", "greek"),
    ("en", "eng", "", "english"),
    ("eo", "epo", "", "esperanto"),
    ("es", "spa", "", "spanish"),
    ("et", "est", "", "estonian"),
    ("eu", "baq", "eus", "basque"),
    ("fa", "per", "fas", "persian"),
    ("ff", "ful", "", "fulah"),
    ("fi", "fin", "", "finnish"),
    ("fj", "fij", "", "fijian"),
    ("fo", "fao", "", "faroese"),
    ("fr", "fre", "fra", "french"),
    ("fy", "fry", "", "western frisian"),
    ("ga", "gle", "", "irish"),
    ("gd", "gla", "", "scottish gaelic"),
    ("gl", "glg", "", "galician"),
    ("gn", "grn", "", "guarani"),
    ("gu", "guj", "", "gujarati"),
    ("gv", "glv", "", "manx"),
    ("ha", "hau", "", "hausa"),
    ("he", "heb", "", "hebrew"),
    ("hi", "hin", "", "hindi"),
    ("ho", "hmo", "", "hiri motu"),
    ("hr", "hrv", "", "croatian"),
    ("ht", "hat", "", "haitian"),
    ("hu", "hun", "", "hungarian"),
    ("hy", "arm", "hye", "armenian"),
    ("hz", "her", "", "herero"),
    ("ia", "ina", "", "interlingua"),
    ("id", "ind", "", "indonesian"),
    ("ie", "ile", "", "interlingue"),
    ("ig", "ibo", "", "igbo"),
    ("ii", "iii", "", "sichuan yi"),
    ("ik", "ipk", "", "inupiaq"),
    ("io", "ido", "", "ido"),
    ("is", "ice", "isl", "icelandic"),
    ("it", "ita", "", "italian"),
    ("iu", "iku", "", "inuktitut"),
    ("ja", "jpn", "", "japanese"),
    ("jv", "jav", "", "javanese"),
    ("ka", "geo", "kat", "georgian"),
    ("kg", "kon", "", "kongo"),
    ("ki", "kik", "", "kikuyu"),
    ("kj", "kua", "", "kuanyama"),
    ("kk", "kaz", "", "kazakh"),
    ("kl", "kal", "", "kalaallisut"),
    ("km", "khm", "", "khmer"),
    ("kn", "kan", "", "kannada"),
    ("ko", "kor", "", "korean"),
    ("kr", "kau", "", "kanuri"),
    ("ks", "kas", "", "kashmiri"),
    ("ku", "kur", "", "kurdish"),
    ("kv", "kom", "", "komi"),
    ("kw", "cor", "", "cornish"),
    ("ky", "kir", "", "kirghiz"),
    ("la", "lat", "", "latin"),
    ("lb", "ltz", "", "luxembourgish"),
    ("lg", "lug", "", "ganda"),
    ("li", "lim", "", "limburgish"),
    ("ln", "lin", "", "lingala"),
    ("lo", "lao", "", "lao"),
    ("lt", "lit", "", "lithuanian"),
    ("lu", "lub", "", "luba-katanga"),
    ("lv", "lav", "", "latvian"),
    ("mg", "mlg", "", "malagasy"),
    ("mh", "mah", "", "marshallese"),
    ("mi", "mao", "mri", "maori"),
    ("mk", "mac", "mkd", "macedonian"),
    ("ml", "mal", "", "malayalam"),
    ("mn", "mon", "", "mongolian"),
    ("mr", "mar", "", "marathi"),
    ("ms", "may", "msa", "malay"),
    ("mt", "mlt", "", "maltese"),
    ("my", "bur", "mya", "burmese"),
    ("na", "nau", "", "nauru"),
    ("nb", "nob", "", "norwegian bokmal"),
    ("nd", "nde", "", "north ndebele"),
    ("ne", "nep", "", "nepali"),
    ("ng", "ndo", "", "ndonga"),
    ("nl", "dut", "nld", "dutch"),
    ("nn", "nno", "", "norwegian nynorsk"),
    ("no", "nor", "", "norwegian"),
    ("nr", "nbl", "", "south ndebele"),
    ("nv", "nav", "", "navajo"),
    ("ny", "nya", "", "chichewa"),
    ("oc", "oci", "", "occitan"),
    ("oj", "oji", "", "ojibwa"),
    ("om", "orm", "", "oromo"),
    ("or", "ori", "", "oriya"),
    ("os", "oss", "", "ossetian"),
    ("pa", "pan", "", "punjabi"),
    ("pi", "pli", "", "pali"),
    ("pl", "pol", "", "polish"),
    ("ps", "pus", "", "pashto"),
    ("pt", "por", "", "portuguese"),
    ("qu", "que", "", "quechua"),
    ("rm", "roh", "", "romansh"),
    ("rn", "run", "", "rundi"),
    ("ro", "rum", "ron", "romanian"),
    ("ru", "rus", "", "russian"),
    ("rw", "kin", "", "kinyarwanda"),
    ("sa", "san", "", "sanskrit"),
    ("sc", "srd", "", "sardinian"),
    ("sd", "snd", "", "sindhi"),
    ("se", "sme", "", "northern sami"),
    ("sg", "sag", "", "sango"),
    ("si", "sin", "", "sinhala"),
    ("sk", "slo", "slk", "slovak"),
    ("sl", "slv", "", "slovenian"),
    ("sm", "smo", "", "samoan"),
    ("sn", "sna", "", "shona"),
    ("so", "som", "", "somali"),
    ("sq", "alb", "sqi", "albanian"),
    ("sr", "srp", "", "serbian"),
    ("ss", "ssw", "", "swati"),
    ("st", "sot", "", "southern sotho"),
    ("su", "sun", "", "sundanese"),
    ("sv", "swe", "", "swedish"),
    ("sw", "swa", "", "swahili"),
    ("ta", "tam", "", "tamil"),
    ("te", "tel", "", "telugu"),
    ("tg", "tgk", "", "tajik"),
    ("th", "tha", "", "thai"),
    ("ti", "tir", "", "tigrinya"),
    ("tk", "tuk", "", "turkmen"),
    ("tl", "tgl", "", "tagalog"),
    ("tn", "tsn", "", "tswana"),
    ("to", "ton", "", "tonga"),
    ("tr", "tur", "", "turkish"),
    ("ts", "tso", "", "tsonga"),
    ("tt", "tat", "", "tatar"),
    ("tw", "twi", "", "twi"),
    ("ty", "tah", "", "tahitian"),
    ("ug", "uig", "", "uyghur"),
    ("uk", "ukr", "", "ukrainian"),
    ("ur", "urd", "", "urdu"),
    ("uz", "uzb", "", "uzbek"),
    ("ve", "ven", "", "venda"),
    ("vi", "vie", "", "vietnamese"),
    ("vo", "vol", "", "volapuk"),
    ("wa", "wln", "", "walloon"),
    ("wo", "wol", "", "wolof"),
    ("xh", "xho", "", "xhosa"),
    ("yi", "yid", "", "yiddish"),
    ("yo", "yor", "", "yoruba"),
    ("za", "zha", "", "zhuang"),
    ("zh", "chi", "zho", "chinese"),
    ("zu", "zul", "", "zulu"),
];

/// The stored form (ISO 639-2/B, `ger`) of a language code in any of its forms: ISO 639-1
/// (`de`), either ISO 639-2 form (`ger`, `deu`), any case, with or without a region or
/// script after `-` or `_` (`de-AT`). `None` when it names no language in the table.
pub fn canonical(code: &str) -> Option<&'static str> {
    let base = code.split(['-', '_']).next().unwrap_or_default();
    if !(2..=3).contains(&base.len()) {
        return None;
    }
    let base = base.to_ascii_lowercase();
    TABLE
        .iter()
        .find(|(one, b, t, _)| base == *one || base == *b || (!t.is_empty() && base == *t))
        .map(|(_, b, _, _)| *b)
}

/// The stored form of a language from its English name (`German`), any case.
pub fn by_english_name(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    TABLE
        .iter()
        .find(|(_, _, _, english)| *english == lower)
        .map(|(_, b, _, _)| *b)
}

/// Default audio and subtitle languages: an account's own, a role's, or what applies to
/// the signed-in account. Each field is `null` when unset.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct LanguageDefaults {
    /// The audio language to pick, as an ISO 639 code (stored as ISO 639-2/B: `eng`, `ger`).
    pub audio_language: Option<String>,
    /// The subtitle language to pick, in the same form.
    pub subtitle_language: Option<String>,
    /// When subtitles show.
    pub subtitle_mode: Option<SubtitleMode>,
}

impl LanguageDefaults {
    /// Each field that is set here, else `fallback`'s.
    pub fn or(&self, fallback: &LanguageDefaults) -> LanguageDefaults {
        LanguageDefaults {
            audio_language: self
                .audio_language
                .clone()
                .or_else(|| fallback.audio_language.clone()),
            subtitle_language: self
                .subtitle_language
                .clone()
                .or_else(|| fallback.subtitle_language.clone()),
            subtitle_mode: self.subtitle_mode.or(fallback.subtitle_mode),
        }
    }

    /// The same defaults with each language in its stored form, or a message naming the
    /// value that is no language code.
    pub fn canonical(&self) -> Result<LanguageDefaults, String> {
        let code = |value: &Option<String>| -> Result<Option<String>, String> {
            match value {
                None => Ok(None),
                Some(v) => canonical(v)
                    .map(|c| Some(c.to_owned()))
                    .ok_or_else(|| format!("`{v}` is not a language code")),
            }
        };
        Ok(LanguageDefaults {
            audio_language: code(&self.audio_language)?,
            subtitle_language: code(&self.subtitle_language)?,
            subtitle_mode: self.subtitle_mode,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_of_a_language_is_one_code() {
        let cases = [
            ("de", Some("ger")),
            ("ger", Some("ger")),
            ("deu", Some("ger")),
            ("DEU", Some("ger")),
            ("De-AT", Some("ger")),
            ("fr", Some("fre")),
            ("fra", Some("fre")),
            ("fre", Some("fre")),
            ("zh", Some("chi")),
            ("zho", Some("chi")),
            ("zh-Hans", Some("chi")),
            ("nl", Some("dut")),
            ("nld", Some("dut")),
            ("pt-BR", Some("por")),
            ("pt_br", Some("por")),
            ("en", Some("eng")),
            ("ENG", Some("eng")),
            ("isl", Some("ice")),
            ("nb", Some("nob")),
            ("no", Some("nor")),
            // Not a language code.
            ("und", None),
            ("xx", None),
            ("english", None),
            ("e", None),
            ("", None),
            ("-BR", None),
            ("de AT", None),
        ];
        for (input, expected) in cases {
            assert_eq!(canonical(input), expected, "{input:?}");
        }
    }

    #[test]
    fn the_table_has_each_code_once() {
        let mut seen = std::collections::HashSet::new();
        for (one, b, t, name) in TABLE {
            assert_eq!(one.len(), 2, "{one}");
            assert_eq!(b.len(), 3, "{b}");
            assert!(t.is_empty() || t.len() == 3, "{t}");
            assert_ne!(b, t, "a T code equal to the B code is left empty");
            assert_eq!(*name, name.to_lowercase());
            for code in [one, b, t].into_iter().filter(|c| !c.is_empty()) {
                assert!(seen.insert(*code), "{code} twice");
                assert_eq!(canonical(code), Some(*b), "{code}");
            }
        }
    }

    #[test]
    fn english_names() {
        assert_eq!(by_english_name("German"), Some("ger"));
        assert_eq!(by_english_name("FRENCH"), Some("fre"));
        assert_eq!(by_english_name("Klingon"), None);
    }

    #[test]
    fn defaults_validate_and_fall_back_per_field() {
        let own = LanguageDefaults {
            audio_language: Some("de".into()),
            subtitle_language: None,
            subtitle_mode: Some(SubtitleMode::Off),
        };
        assert_eq!(
            own.canonical().unwrap().audio_language.as_deref(),
            Some("ger")
        );
        let bad = LanguageDefaults {
            subtitle_language: Some("german".into()),
            ..LanguageDefaults::default()
        };
        assert!(bad.canonical().unwrap_err().contains("german"));

        let role = LanguageDefaults {
            audio_language: Some("eng".into()),
            subtitle_language: Some("spa".into()),
            subtitle_mode: Some(SubtitleMode::Always),
        };
        assert_eq!(
            own.or(&role),
            LanguageDefaults {
                audio_language: Some("de".into()),
                subtitle_language: Some("spa".into()),
                subtitle_mode: Some(SubtitleMode::Off),
            }
        );
        assert_eq!(LanguageDefaults::default().or(&role), role);
    }

    /// The web UI matches tracks with its own copy of the table.
    #[test]
    fn the_web_ui_has_the_same_table() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../apps/ui/src/lib/languages.ts"
        );
        let source = std::fs::read_to_string(path).expect("apps/ui/src/lib/languages.ts");
        let ui: Vec<(String, String, String)> = source
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("[\""))
            .map(|line| {
                let codes: Vec<String> = line
                    .trim_start_matches('[')
                    .trim_end_matches(',')
                    .trim_end_matches(']')
                    .split(',')
                    .map(|c| c.trim().trim_matches('"').to_owned())
                    .collect();
                assert!(
                    codes.len() == 2 || codes.len() == 3,
                    "an entry of the UI's table: {line}"
                );
                let t = codes.get(2).cloned().unwrap_or_default();
                (codes[0].clone(), codes[1].clone(), t)
            })
            .collect();
        let server: Vec<(String, String, String)> = TABLE
            .iter()
            .map(|(one, b, t, _)| ((*one).to_owned(), (*b).to_owned(), (*t).to_owned()))
            .collect();
        assert_eq!(ui, server);
    }
}
