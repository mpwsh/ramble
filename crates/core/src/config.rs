//! Settings, kept as TOML in the user's config folder
//! (`%APPDATA%\ramble\config.toml`, `~/Library/Application Support/ramble/config.toml`).
//!
//! API keys live here in plain text, readable only by the user's own
//! account. If a key field is empty, the provider's environment
//! variable is used instead (`ANTHROPIC_API_KEY`, `GEMINI_API_KEY`,
//! `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Error;

/// Which LLM service writes the summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    /// Claude, through the Messages API.
    #[default]
    Anthropic,
    /// Gemini, through the Gemini API.
    Google,
    /// GPT, through Chat Completions.
    #[serde(rename = "openai")]
    OpenAi,
    /// DeepSeek, through its OpenAI-style Chat Completions.
    DeepSeek,
    /// A model on this computer, served OpenAI-style by Ollama,
    /// LM Studio or llama.cpp. No key, nothing leaves the machine.
    Local,
}

impl Provider {
    /// Every provider, in the order the settings list them.
    pub const ALL: [Provider; 5] = [
        Provider::Anthropic,
        Provider::Google,
        Provider::OpenAi,
        Provider::DeepSeek,
        Provider::Local,
    ];

    /// The name the settings show.
    pub fn label(self) -> &'static str {
        match self {
            Provider::Anthropic => "Anthropic Claude",
            Provider::Google => "Google Gemini",
            Provider::OpenAi => "OpenAI",
            Provider::DeepSeek => "DeepSeek",
            Provider::Local => "On this computer (Ollama, LM Studio)",
        }
    }

    /// The model used until one is picked: fast and cheap, which is
    /// plenty for summaries.
    pub fn default_model(self) -> &'static str {
        match self {
            Provider::Anthropic => "claude-haiku-5-5",
            Provider::Google => "gemini-3.8-flash",
            Provider::OpenAi => "gpt-6-luna",
            Provider::DeepSeek => "deepseek-flash",
            Provider::Local => "qwen3.5:4b",
        }
    }

    /// The environment variable read when no key is saved.
    pub fn key_env(self) -> &'static str {
        match self {
            Provider::Anthropic => "ANTHROPIC_API_KEY",
            Provider::Google => "GEMINI_API_KEY",
            Provider::OpenAi => "OPENAI_API_KEY",
            Provider::DeepSeek => "DEEPSEEK_API_KEY",
            // Only for a server started with a key (llama-server --api-key).
            Provider::Local => "RAMBLE_LOCAL_API_KEY",
        }
    }

    /// Where to create an API key.
    pub fn key_url(self) -> &'static str {
        match self {
            Provider::Anthropic => "https://console.anthropic.com/settings/keys",
            Provider::Google => "https://aistudio.google.com/apikey",
            Provider::OpenAi => "https://platform.openai.com/api-keys",
            Provider::DeepSeek => "https://platform.deepseek.com/api_keys",
            Provider::Local => "https://ollama.com/download",
        }
    }

    /// Whether a request needs a key. A local server usually does not.
    pub fn needs_key(self) -> bool {
        self != Provider::Local
    }

    /// The server to talk to until one is set: Ollama's, for a local
    /// model. The others use their public API.
    pub fn default_base_url(self) -> &'static str {
        match self {
            Provider::Local => "http://localhost:11434/v1",
            _ => "",
        }
    }
}

/// What the LLM does with the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// A short summary of what was said.
    #[default]
    Summary,
    /// Everything that was said, tidied into readable text.
    Cleanup,
    /// The raw transcript; the LLM is not called.
    Transcript,
}

impl Mode {
    /// Every mode, in the order the record page lists them.
    pub const ALL: [Mode; 3] = [Mode::Summary, Mode::Cleanup, Mode::Transcript];

    /// The name the record page shows.
    pub fn label(self) -> &'static str {
        match self {
            Mode::Summary => "Summary",
            Mode::Cleanup => "Clean text",
            Mode::Transcript => "Transcript only",
        }
    }
}

/// The app's colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Light or dark, as the system is, following it when it changes.
    #[default]
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
}

impl Theme {
    /// Every theme, in the order the settings list them.
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];
}

/// What the global shortcut does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HotkeyMode {
    /// Record while held; letting go stops. A short tap records nothing.
    Hold,
    /// Each press starts, pauses or resumes, like the big button.
    #[default]
    Toggle,
}

impl HotkeyMode {
    /// Every mode, in the order the settings list them.
    pub const ALL: [HotkeyMode; 2] = [HotkeyMode::Toggle, HotkeyMode::Hold];

    /// The name the settings show.
    pub fn label(self) -> &'static str {
        match self {
            HotkeyMode::Hold => "Hold to record",
            HotkeyMode::Toggle => "Press to start or pause",
        }
    }
}

/// Languages offered for translation. Free text is accepted too: the
/// name goes into the prompt as written.
pub const LANGUAGES: [&str; 8] = [
    "English",
    "Spanish",
    "Portuguese",
    "French",
    "German",
    "Italian",
    "Dutch",
    "Polish",
];

/// One provider's key and model, kept apart so switching back and
/// forth keeps both.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSettings {
    /// Empty: use the environment variable ([`Provider::key_env`]).
    pub api_key: String,
    /// Empty: use [`Provider::default_model`].
    pub model: String,
    /// The server, for a local model. Empty: [`Provider::default_base_url`].
    #[serde(skip_serializing_if = "String::is_empty")]
    pub base_url: String,
}

/// Everything the app remembers. Fields missing from the file take
/// their defaults, so old files keep loading as fields are added.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Who writes the result.
    pub provider: Provider,
    /// Anthropic's key and model.
    pub anthropic: ProviderSettings,
    /// Google's key and model.
    pub google: ProviderSettings,
    /// OpenAI's key and model.
    pub openai: ProviderSettings,
    /// DeepSeek's key and model.
    pub deepseek: ProviderSettings,
    /// The local server, its model, and a key if it wants one.
    pub local: ProviderSettings,
    /// What to make of the transcript.
    pub mode: Mode,
    /// Empty: keep the language that was spoken.
    pub translate_to: String,
    /// Extra instructions appended to the prompt ("use bullet points").
    pub instructions: String,
    /// Recording stops by itself after this long without speech.
    pub silence_stop_secs: u32,
    /// Input device by name; empty is the system default.
    pub input_device: String,
    /// Put the result on the clipboard as soon as it arrives.
    pub auto_copy: bool,
    /// Send the transcript whenever recording stops: Stop, letting go
    /// of the shortcut, or the silence timeout. Pause never sends.
    pub auto_send: bool,
    /// Light, dark, or whatever the system uses.
    pub theme: Theme,
    /// Start hidden, with only the tray icon.
    pub start_in_tray: bool,
    /// Global shortcut ("" = none), in the `global-hotkey` format: a
    /// single key (`"F8"`) or a combination (`"ctrl+alt+Space"`).
    pub hotkey: String,
    /// Hold to record, or press to start and pause.
    pub hotkey_mode: HotkeyMode,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            provider: Provider::Anthropic,
            anthropic: ProviderSettings {
                model: Provider::Anthropic.default_model().into(),
                ..ProviderSettings::default()
            },
            google: ProviderSettings {
                model: Provider::Google.default_model().into(),
                ..ProviderSettings::default()
            },
            openai: ProviderSettings {
                model: Provider::OpenAi.default_model().into(),
                ..ProviderSettings::default()
            },
            deepseek: ProviderSettings {
                model: Provider::DeepSeek.default_model().into(),
                ..ProviderSettings::default()
            },
            local: ProviderSettings {
                model: Provider::Local.default_model().into(),
                base_url: Provider::Local.default_base_url().into(),
                ..ProviderSettings::default()
            },
            mode: Mode::Summary,
            translate_to: String::new(),
            instructions: String::new(),
            silence_stop_secs: 10,
            input_device: String::new(),
            auto_copy: true,
            auto_send: true,
            theme: Theme::System,
            start_in_tray: false,
            hotkey: "ctrl+T".into(),
            hotkey_mode: HotkeyMode::Toggle,
        }
    }
}

impl Config {
    /// Where the settings file lives, when the OS has a config folder.
    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("ramble").join("config.toml"))
    }

    /// The saved settings, or the defaults when there are none yet. A
    /// file that does not parse is kept aside as `config.toml.bad`
    /// rather than silently overwritten on the next save.
    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        match toml::from_str(&text) {
            Ok(cfg) => cfg,
            Err(e) => {
                log::warn!("{}: {e}; starting from defaults", path.display());
                let _ = std::fs::rename(&path, path.with_extension("toml.bad"));
                Self::default()
            }
        }
    }

    /// Writes the settings file, replacing it in one step.
    ///
    /// # Errors
    ///
    /// When the folder or the file cannot be written.
    pub fn save(&self) -> Result<(), Error> {
        let path = Self::path().ok_or_else(|| Error::Config("no config folder".into()))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| Error::Config(e.to_string()))?;
        // Write then rename, so a crash mid-write never leaves half a file.
        let tmp = path.with_extension("toml.tmp");
        write_private(&tmp, text.as_bytes())?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// `provider`'s key and model.
    pub fn provider_settings(&self, provider: Provider) -> &ProviderSettings {
        match provider {
            Provider::Anthropic => &self.anthropic,
            Provider::Google => &self.google,
            Provider::OpenAi => &self.openai,
            Provider::DeepSeek => &self.deepseek,
            Provider::Local => &self.local,
        }
    }

    /// `provider`'s key and model, to change.
    pub fn provider_settings_mut(&mut self, provider: Provider) -> &mut ProviderSettings {
        match provider {
            Provider::Anthropic => &mut self.anthropic,
            Provider::Google => &mut self.google,
            Provider::OpenAi => &mut self.openai,
            Provider::DeepSeek => &mut self.deepseek,
            Provider::Local => &mut self.local,
        }
    }

    /// The key to use: the saved one, else the environment's.
    pub fn api_key(&self, provider: Provider) -> Option<String> {
        let saved = self.provider_settings(provider).api_key.trim();
        if !saved.is_empty() {
            return Some(saved.to_owned());
        }
        std::env::var(provider.key_env())
            .ok()
            .map(|k| k.trim().to_owned())
            .filter(|k| !k.is_empty())
    }

    /// The server to call, without a trailing slash: the saved one,
    /// else the provider's default ("" for the public APIs).
    pub fn base_url(&self, provider: Provider) -> String {
        let url = self.provider_settings(provider).base_url.trim();
        let url = if url.is_empty() {
            provider.default_base_url()
        } else {
            url
        };
        url.trim_end_matches('/').to_owned()
    }

    /// The model to use: the saved one, else the provider's default.
    pub fn model(&self, provider: Provider) -> String {
        let model = self.provider_settings(provider).model.trim();
        if model.is_empty() {
            provider.default_model().to_owned()
        } else {
            model.to_owned()
        }
    }
}

#[cfg(unix)]
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)
}

#[cfg(not(unix))]
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    // %APPDATA% is already per-user on Windows.
    std::fs::write(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let mut cfg = Config {
            provider: Provider::Google,
            mode: Mode::Cleanup,
            translate_to: "Spanish".into(),
            ..Config::default()
        };
        cfg.google.model = "gemini-4-argon".into();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.provider, Provider::Google);
        assert_eq!(back.google.model, "gemini-4-argon");
        assert_eq!(back.mode, Mode::Cleanup);
        assert_eq!(back.translate_to, "Spanish");
    }

    #[test]
    fn missing_fields_take_defaults() {
        let back: Config = toml::from_str("provider = \"google\"\n").unwrap();
        assert_eq!(back.provider, Provider::Google);
        assert_eq!(back.silence_stop_secs, 10);
        assert_eq!(back.model(Provider::Anthropic), "claude-haiku-5-5");
        assert!(back.auto_send);
        assert_eq!(back.theme, Theme::System);
    }

    #[test]
    fn old_settings_still_load() {
        let old = "summarize_on_silence = true\nsend_on_release = true\ntheme = \"dark\"\n";
        let back: Config = toml::from_str(old).unwrap();
        assert!(back.auto_send);
        assert_eq!(back.theme, Theme::Dark);
    }

    #[test]
    fn empty_model_falls_back_to_default() {
        let mut cfg = Config::default();
        cfg.anthropic.model = "  ".into();
        assert_eq!(cfg.model(Provider::Anthropic), "claude-haiku-5-5");
    }
}
