//! Which speech model turns audio into text, and the language it is
//! told the speaker uses. Plain data, with no models attached: the
//! settings keep these without the `stt` feature.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A local speech model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SpeechModel {
    /// Parakeet TDT 0.6B v3: fast, and works the language out for
    /// itself. It can't be told one.
    #[default]
    Parakeet,
    /// Canary 1B v2: larger and slower, and told the spoken language,
    /// which it then holds to.
    Canary,
}

impl SpeechModel {
    /// Every model, in the order a list shows them.
    pub const ALL: [Self; 2] = [Self::Parakeet, Self::Canary];

    /// Its short name: "Parakeet".
    pub fn label(self) -> &'static str {
        match self {
            Self::Parakeet => "Parakeet",
            Self::Canary => "Canary",
        }
    }

    /// Its full name: "Parakeet TDT 0.6B v3".
    pub fn name(self) -> &'static str {
        match self {
            Self::Parakeet => "Parakeet TDT 0.6B v3",
            Self::Canary => "Canary 1B v2",
        }
    }

    /// What its download takes, as the app quotes it: "670 MB".
    pub fn download_size(self) -> &'static str {
        match self {
            Self::Parakeet => "670 MB",
            Self::Canary => "1 GB",
        }
    }

    /// Whether it must be told the spoken language. Parakeet can't be;
    /// Canary must be.
    pub fn takes_language(self) -> bool {
        match self {
            Self::Parakeet => false,
            Self::Canary => true,
        }
    }
}

impl fmt::Display for SpeechModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A language both speech models know: the 25 European languages they
/// were trained on. Written as its ISO 639-1 code ("es") in the
/// settings file and by [`Display`](fmt::Display).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Language {
    /// Bulgarian.
    Bg,
    /// Croatian.
    Hr,
    /// Czech.
    Cs,
    /// Danish.
    Da,
    /// Dutch.
    Nl,
    /// English.
    #[default]
    En,
    /// Estonian.
    Et,
    /// Finnish.
    Fi,
    /// French.
    Fr,
    /// German.
    De,
    /// Greek.
    El,
    /// Hungarian.
    Hu,
    /// Italian.
    It,
    /// Latvian.
    Lv,
    /// Lithuanian.
    Lt,
    /// Maltese.
    Mt,
    /// Polish.
    Pl,
    /// Portuguese.
    Pt,
    /// Romanian.
    Ro,
    /// Russian.
    Ru,
    /// Slovak.
    Sk,
    /// Slovenian.
    Sl,
    /// Spanish.
    Es,
    /// Swedish.
    Sv,
    /// Ukrainian.
    Uk,
}

impl Language {
    /// Every language, in alphabetical order of its English name.
    pub const ALL: [Self; 25] = [
        Self::Bg,
        Self::Hr,
        Self::Cs,
        Self::Da,
        Self::Nl,
        Self::En,
        Self::Et,
        Self::Fi,
        Self::Fr,
        Self::De,
        Self::El,
        Self::Hu,
        Self::It,
        Self::Lv,
        Self::Lt,
        Self::Mt,
        Self::Pl,
        Self::Pt,
        Self::Ro,
        Self::Ru,
        Self::Sk,
        Self::Sl,
        Self::Es,
        Self::Sv,
        Self::Uk,
    ];

    /// Its ISO 639-1 code: "es".
    pub fn code(self) -> &'static str {
        match self {
            Self::Bg => "bg",
            Self::Hr => "hr",
            Self::Cs => "cs",
            Self::Da => "da",
            Self::Nl => "nl",
            Self::En => "en",
            Self::Et => "et",
            Self::Fi => "fi",
            Self::Fr => "fr",
            Self::De => "de",
            Self::El => "el",
            Self::Hu => "hu",
            Self::It => "it",
            Self::Lv => "lv",
            Self::Lt => "lt",
            Self::Mt => "mt",
            Self::Pl => "pl",
            Self::Pt => "pt",
            Self::Ro => "ro",
            Self::Ru => "ru",
            Self::Sk => "sk",
            Self::Sl => "sl",
            Self::Es => "es",
            Self::Sv => "sv",
            Self::Uk => "uk",
        }
    }

    /// Its name in English: "Spanish".
    pub fn name(self) -> &'static str {
        match self {
            Self::Bg => "Bulgarian",
            Self::Hr => "Croatian",
            Self::Cs => "Czech",
            Self::Da => "Danish",
            Self::Nl => "Dutch",
            Self::En => "English",
            Self::Et => "Estonian",
            Self::Fi => "Finnish",
            Self::Fr => "French",
            Self::De => "German",
            Self::El => "Greek",
            Self::Hu => "Hungarian",
            Self::It => "Italian",
            Self::Lv => "Latvian",
            Self::Lt => "Lithuanian",
            Self::Mt => "Maltese",
            Self::Pl => "Polish",
            Self::Pt => "Portuguese",
            Self::Ro => "Romanian",
            Self::Ru => "Russian",
            Self::Sk => "Slovak",
            Self::Sl => "Slovenian",
            Self::Es => "Spanish",
            Self::Sv => "Swedish",
            Self::Uk => "Ukrainian",
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// A code the speech models don't know.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not one of the 25 languages the speech models know")]
pub struct UnknownLanguage(pub String);

impl FromStr for Language {
    type Err = UnknownLanguage;

    /// Parses an ISO 639-1 code, in any case: "es", "ES".
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let code = s.trim();
        Self::ALL
            .into_iter()
            .find(|l| l.code().eq_ignore_ascii_case(code))
            .ok_or_else(|| UnknownLanguage(s.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_reads_back_from_its_code() {
        for lang in Language::ALL {
            assert_eq!(lang.code().parse::<Language>(), Ok(lang), "{}", lang.name());
        }
    }

    #[test]
    fn a_code_is_read_in_any_case() {
        assert_eq!("ES".parse::<Language>(), Ok(Language::Es));
    }

    #[test]
    fn a_language_name_is_not_a_code() {
        assert!("Spanish".parse::<Language>().is_err());
    }

    #[test]
    fn the_list_is_in_alphabetical_order_of_english_names() {
        let names: Vec<_> = Language::ALL.iter().map(|l| l.name()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);
    }

    #[test]
    fn the_settings_file_spells_choices_in_lowercase() {
        #[derive(Serialize)]
        struct Saved {
            model: SpeechModel,
            language: Language,
        }
        let saved = Saved {
            model: SpeechModel::Canary,
            language: Language::Es,
        };
        assert_eq!(
            toml::to_string(&saved).unwrap(),
            "model = \"canary\"\nlanguage = \"es\"\n"
        );
    }

    #[test]
    fn only_canary_takes_a_language() {
        let takes: Vec<_> = SpeechModel::ALL
            .into_iter()
            .filter(|m| m.takes_language())
            .collect();
        assert_eq!(takes, [SpeechModel::Canary]);
    }
}
