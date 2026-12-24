use crate::settings::Secret;
use crate::settings::languages::LanguageHint;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Default, Deserialize, Serialize, Clone, PartialEq, Eq, Hash)]
#[serde(default)]
pub struct SettingsProvider {
    pub(crate) active_type: ProviderType,
    pub(crate) soniox: SonioxSettings,
    pub(crate) vosk: VoskSettings,
    pub(crate) voxtral: VoxtralSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, Hash)]
pub enum ProviderType {
    #[default]
    Soniox,
    Vosk,
    Voxtral,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(default)]
pub struct SonioxSettings {
    pub(crate) language_hints: Vec<LanguageHint>,
    pub(crate) context: String,
    pub(crate) api_key: Secret<String>,
    pub(crate) target_language: LanguageHint,
    pub(crate) enable_translate: bool,
    pub(crate) enable_speakers: bool,
    /// Keep the API key in omni.toml instead of the system keychain, so the
    /// config works on any computer the folder is copied to.
    pub(crate) store_key_in_file: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(default)]
pub struct VoskSettings {
    pub(crate) model_path: PathBuf,
    pub(crate) library_path: PathBuf,
    /// As in `VoxtralSettings`.
    pub(crate) download_dir: PathBuf,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(default)]
pub struct VoxtralSettings {
    pub(crate) model_path: PathBuf,
    pub(crate) library_path: PathBuf,
    /// Where the model and the library are downloaded to. Empty for the
    /// `models` folder next to the config.
    pub(crate) download_dir: PathBuf,
    pub(crate) delay: VoxtralDelay,
}

/// How much sound after a word the model hears before writing it down. More of
/// it means fewer mistakes and later subtitles.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "snake_case")]
pub enum VoxtralDelay {
    #[default]
    Fast,
    Balanced,
    Accurate,
}

impl VoxtralDelay {
    pub(crate) const ALL: [Self; 3] = [Self::Fast, Self::Balanced, Self::Accurate];

    /// In steps of 80 ms. The model was trained for 1 to 15 of them and for 30.
    pub(crate) fn tokens(self) -> i32 {
        match self {
            Self::Fast => 6,
            Self::Balanced => 12,
            Self::Accurate => 30,
        }
    }
}

impl std::fmt::Display for VoxtralDelay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Fast => "Fast, about 1 s behind",
            Self::Balanced => "Balanced, about 1.5 s behind",
            Self::Accurate => "Accurate, about 3 s behind",
        })
    }
}

impl Default for SonioxSettings {
    fn default() -> Self {
        Self {
            language_hints: vec![LanguageHint::default()],
            context: String::new(),
            api_key: Secret(String::new()),
            target_language: LanguageHint::default(),
            enable_translate: false,
            enable_speakers: true,
            store_key_in_file: false,
        }
    }
}
