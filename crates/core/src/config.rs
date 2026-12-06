//! Settings, kept as TOML in the user's config folder
//! (`%APPDATA%\ramble\config.toml`, `~/Library/Application Support/ramble/config.toml`).
//!
//! API keys live here in plain text, readable only by the user's own
//! account. If a key field is empty, the provider's environment
//! variable is used instead (`ANTHROPIC_API_KEY`, `GEMINI_API_KEY`,
//! `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::speech::{Language, SpeechModel};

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

/// A saved prompt: what the summary model makes of the transcript.
/// The record page picks one; Settings → Prompts edits them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prompt {
    /// Shown in the picker.
    pub name: String,
    /// The instructions, in plain words, as to a person.
    pub text: String,
}

impl Prompt {
    fn new(name: &str, text: &str) -> Self {
        Self {
            name: name.to_owned(),
            text: text.to_owned(),
        }
    }

    /// The prompts Ramble comes with, in the order it lists them.
    /// Settings → Prompts → Restore puts these back.
    pub fn builtins() -> Vec<Prompt> {
        vec![
            Prompt::new(
                "Summary",
                "Turn it into my own concise notes: the main points, decisions, questions \
                 and to-dos, in the order they came up. Leave out filler, repetition and \
                 false starts.",
            ),
            Prompt::new(
                "Clean text",
                "Turn it into what I would have typed: keep everything I meant, drop filler \
                 words, false starts and repetition, fix the punctuation, and split it into \
                 paragraphs.",
            ),
            Prompt::new(
                "Agent tasks",
                "Write it as work for a coding agent:\n\
                 - Context: one or two sentences on what this is about and why.\n\
                 - Tasks: one change per bullet, starting with a verb. Keep any detail I \
                 gave about how, or how to know it's done.\n\
                 - Don't change: anything I said to keep as is.\n\
                 - Questions: anything I asked rather than asked for.\n\
                 When I correct myself, keep only the final version. Keep file names, \
                 settings, flags, versions and error messages exactly as I said them, in \
                 backticks. Don't add tasks I didn't mention; mark unclear ones with (?). \
                 Leave out any section that would be empty.",
            ),
            Prompt::new(
                "Meeting notes",
                "Write it as meeting notes:\n\
                 - Decisions: what we agreed.\n\
                 - Actions: who does what, by when, one per line, owner first.\n\
                 - Open: what is still undecided.\n\
                 Use people's names as I said them. Don't guess a date or an owner I \
                 didn't say; write \"(no owner)\" or \"(no date)\".",
            ),
            Prompt::new(
                "Message",
                "Write it as a message from me, ready to send: a short greeting, then the \
                 point in the first sentence. Friendly and plain. Under 120 words unless I \
                 list several things, then use bullets.",
            ),
            Prompt::new(
                "Commit message",
                "Write a commit message: a subject line under 60 characters in the \
                 imperative (\"Add …\", \"Fix …\"), a blank line, then what changed and \
                 why in short lines. Code names in backticks.",
            ),
        ]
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
    /// One press starts, the next stops (and sends, when sending is
    /// automatic).
    #[serde(rename = "start-stop")]
    StartStop,
}

impl HotkeyMode {
    /// Every mode, in the order the settings list them.
    pub const ALL: [HotkeyMode; 3] = [HotkeyMode::Toggle, HotkeyMode::StartStop, HotkeyMode::Hold];

    /// The name the settings show.
    pub fn label(self) -> &'static str {
        match self {
            HotkeyMode::Toggle => "Press to start and pause",
            HotkeyMode::StartStop => "Press to start and stop",
            HotkeyMode::Hold => "Hold to record",
        }
    }
}

/// The shortest silence timeout: anything shorter stops a recording
/// while you think.
pub const MIN_SILENCE_STOP_SECS: u32 = 10;

/// The shortcut a new install starts with. On macOS, Control+T: apps
/// there use Command for their own shortcuts, so Control+T is free. On
/// Windows and Linux Ctrl+T opens a tab in every browser, and a global
/// shortcut takes the key from every app, so it is a chord nothing
/// common uses.
pub fn default_hotkey() -> &'static str {
    if cfg!(target_os = "macos") {
        "ctrl+T"
    } else {
        "ctrl+alt+Space"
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
/// forth keeps both. Its `Debug` says whether there is a key, never the
/// key: a `{:?}` of the settings in a log must not leak it.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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

impl std::fmt::Debug for ProviderSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderSettings")
            .field("api_key", &redacted(&self.api_key))
            .field("model", &self.model)
            .field("base_url", &self.base_url)
            .finish()
    }
}

/// What a `Debug` shows in place of a key: that there is one, or not.
pub(crate) fn redacted(key: &str) -> &'static str {
    if key.is_empty() { "" } else { "[key]" }
}

/// Everything the app remembers. Fields missing from the file take
/// their defaults, so old files keep loading as fields are added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// The saved prompts. Never empty once loaded.
    pub prompts: Vec<Prompt>,
    /// The name of the prompt the record page has picked.
    pub prompt: String,
    /// Words the speech model gets wrong, spelled right: added to every
    /// prompt ("LiteLLM, Kubernetes, kubectl").
    pub vocabulary: String,
    /// Empty: keep the language that was spoken.
    pub translate_to: String,
    /// Before prompts (0.1): "summary", "cleanup" or "transcript".
    /// Read once by [`Config::migrate`], never written.
    #[serde(rename = "mode", skip_serializing)]
    pub(crate) legacy_mode: String,
    /// Before prompts (0.1): extra instructions for every request.
    /// Read once by [`Config::migrate`], never written.
    #[serde(rename = "instructions", skip_serializing)]
    pub(crate) legacy_instructions: String,
    /// The model that turns speech into the transcript.
    pub speech_model: SpeechModel,
    /// The language spoken, for a model that is told it
    /// ([`SpeechModel::takes_language`]); kept while another is used.
    pub spoken_language: Language,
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
            prompts: Prompt::builtins(),
            prompt: "Summary".into(),
            vocabulary: String::new(),
            translate_to: String::new(),
            legacy_mode: String::new(),
            legacy_instructions: String::new(),
            speech_model: SpeechModel::Parakeet,
            spoken_language: Language::En,
            silence_stop_secs: 10,
            input_device: String::new(),
            auto_copy: true,
            auto_send: true,
            theme: Theme::System,
            start_in_tray: false,
            hotkey: default_hotkey().into(),
            hotkey_mode: HotkeyMode::Toggle,
        }
    }
}

impl Config {
    /// Where the settings file lives, when the OS has a config folder.
    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("ramble").join("config.toml"))
    }

    /// Where this run's log goes: `%LOCALAPPDATA%\ramble\ramble.log` on
    /// Windows, `~/Library/Application Support/ramble/` on macOS,
    /// `~/.local/share/ramble/` on Linux. The last run's is kept beside
    /// it as `ramble.old.log`.
    pub fn log_path() -> Option<PathBuf> {
        dirs::data_local_dir().map(|d| d.join("ramble").join("ramble.log"))
    }

    /// The saved settings, or the defaults when there are none yet. See
    /// [`Config::load_from`].
    pub fn load() -> Loaded {
        match Self::path() {
            Some(path) => Self::load_from(&path),
            None => Loaded {
                config: Self::default(),
                problem: None,
            },
        }
    }

    /// The settings in `path`. No file is the defaults, with no problem.
    /// A file that exists but can't be read or doesn't parse is never
    /// taken for "no settings": it is moved aside to `config.toml.bad`
    /// before the defaults are used, or, if it can't be moved either,
    /// [`LoadProblem::Stuck`] says not to save over it.
    pub fn load_from(path: &Path) -> Loaded {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Loaded {
                    config: Self::default(),
                    problem: None,
                };
            }
            Err(e) => {
                log::warn!("{}: can't read it: {e}", path.display());
                return Loaded {
                    config: Self::default(),
                    problem: Some(set_aside(path)),
                };
            }
        };
        match toml::from_str::<Self>(&text) {
            Ok(mut config) => {
                config.migrate();
                Loaded {
                    config,
                    problem: None,
                }
            }
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                Loaded {
                    config: Self::default(),
                    problem: Some(set_aside(path)),
                }
            }
        }
    }

    /// Brings a file from before prompts up to date, and makes sure a
    /// prompt is picked. The old instructions are kept as a prompt of
    /// their own ("My instructions"), on top of the task they were used
    /// with, and picked, so the next result reads as the last one did.
    fn migrate(&mut self) {
        if self.prompts.is_empty() {
            self.prompts = Prompt::builtins();
        }
        let mode = std::mem::take(&mut self.legacy_mode);
        let instructions = std::mem::take(&mut self.legacy_instructions);
        if !mode.is_empty() || !instructions.trim().is_empty() {
            let base = if mode == "cleanup" {
                "Clean text"
            } else {
                "Summary"
            };
            self.prompt = base.to_owned();
            if !instructions.trim().is_empty() {
                let task = self.prompt_named(base).map(|p| p.text.clone());
                let name = self.unused_prompt_name("My instructions");
                self.prompts.push(Prompt {
                    name: name.clone(),
                    text: match task {
                        Some(task) => format!("{task}\n\n{}", instructions.trim()),
                        None => instructions.trim().to_owned(),
                    },
                });
                self.prompt = name;
            }
        }
        if self.prompt_named(&self.prompt).is_none() {
            self.prompt = self.prompts[0].name.clone();
        }
    }

    /// The prompt called `name`, if there is one.
    pub fn prompt_named(&self, name: &str) -> Option<&Prompt> {
        self.prompts.iter().find(|p| p.name == name)
    }

    /// The picked prompt's instructions (the first prompt's, if the
    /// picked one is gone; empty if there are none).
    pub fn prompt_text(&self) -> &str {
        self.prompt_named(&self.prompt)
            .or_else(|| self.prompts.first())
            .map_or("", |p| p.text.as_str())
    }

    /// `name`, or `name 2`, `name 3`… whichever no prompt has yet.
    pub fn unused_prompt_name(&self, name: &str) -> String {
        if self.prompt_named(name).is_none() {
            return name.to_owned();
        }
        (2..)
            .map(|n| format!("{name} {n}"))
            .find(|candidate| self.prompt_named(candidate).is_none())
            .expect("an endless range always has a free name")
    }

    /// Writes the settings file, replacing it in one step.
    ///
    /// # Errors
    ///
    /// When the folder or the file cannot be written.
    pub fn save(&self) -> Result<(), Error> {
        let path = Self::path().ok_or_else(|| Error::Config("no config folder".into()))?;
        self.save_to(&path)
    }

    /// [`Config::save`], to `path`.
    ///
    /// # Errors
    ///
    /// When the folder or the file cannot be written.
    pub fn save_to(&self, path: &Path) -> Result<(), Error> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| Error::Config(e.to_string()))?;
        // Write then rename, so a crash mid-write never leaves half a file.
        let tmp = path.with_extension("toml.tmp");
        write_private(&tmp, text.as_bytes())?;
        std::fs::rename(&tmp, path)?;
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

/// What [`Config::load`] read, and what went wrong with the file.
#[derive(Debug)]
pub struct Loaded {
    /// The settings: the file's, or the defaults.
    pub config: Config,
    /// `None` when the file was read, or there was none yet.
    pub problem: Option<LoadProblem>,
}

/// The settings file was there but could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadProblem {
    /// It was moved here (`config.toml.bad`), and the defaults are in use.
    SetAside(PathBuf),
    /// It could not be moved aside either. Saving now would overwrite
    /// it, so nothing should be saved until the next start.
    Stuck(PathBuf),
}

/// Moves an unusable settings file out of the way of the next save.
fn set_aside(path: &Path) -> LoadProblem {
    let bad = path.with_extension("toml.bad");
    match std::fs::rename(path, &bad) {
        Ok(()) => {
            log::warn!("kept it as {}; starting from defaults", bad.display());
            LoadProblem::SetAside(bad)
        }
        Err(e) => {
            log::warn!("can't move it aside ({e}); not saving over it");
            LoadProblem::Stuck(path.to_path_buf())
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
    f.write_all(bytes)?;
    // On disk before the rename makes it the settings: otherwise a power
    // cut can leave the renamed file empty.
    f.sync_all()
}

#[cfg(not(unix))]
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // %APPDATA% is already per-user on Windows.
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_modes_keep_their_saved_names() {
        for (mode, saved) in [
            (HotkeyMode::Toggle, "toggle"),
            (HotkeyMode::StartStop, "start-stop"),
            (HotkeyMode::Hold, "hold"),
        ] {
            let cfg = Config {
                hotkey_mode: mode,
                ..Config::default()
            };
            let text = toml::to_string_pretty(&cfg).unwrap();
            assert!(
                text.contains(&format!("hotkey_mode = \"{saved}\"")),
                "{text}"
            );
            assert_eq!(toml::from_str::<Config>(&text).unwrap().hotkey_mode, mode);
        }
    }

    #[test]
    fn round_trips_through_toml() {
        let mut cfg = Config {
            provider: Provider::Google,
            prompt: "Clean text".into(),
            translate_to: "Spanish".into(),
            ..Config::default()
        };
        cfg.google.model = "gemini-4-argon".into();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.provider, Provider::Google);
        assert_eq!(back.google.model, "gemini-4-argon");
        assert_eq!(back.prompt, "Clean text");
        assert_eq!(back.prompts, Prompt::builtins());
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
    fn settings_from_before_the_speech_choice_keep_using_parakeet() {
        let back: Config = toml::from_str("provider = \"google\"\n").unwrap();
        assert_eq!(
            (back.speech_model, back.spoken_language),
            (SpeechModel::Parakeet, Language::En)
        );
    }

    #[test]
    fn the_speech_choice_round_trips_through_toml() {
        let cfg = Config {
            speech_model: SpeechModel::Canary,
            spoken_language: Language::Es,
            ..Config::default()
        };
        let back: Config = toml::from_str(&toml::to_string_pretty(&cfg).unwrap()).unwrap();
        assert_eq!(
            (back.speech_model, back.spoken_language),
            (SpeechModel::Canary, Language::Es)
        );
    }

    #[test]
    fn old_settings_still_load() {
        let old = "summarize_on_silence = true\nsend_on_release = true\ntheme = \"dark\"\n";
        let back: Config = toml::from_str(old).unwrap();
        assert!(back.auto_send);
        assert_eq!(back.theme, Theme::Dark);
    }

    #[test]
    fn old_instructions_become_a_prompt_of_their_own() {
        let old =
            "mode = \"summary\"\ninstructions = \"Use bullet points. LiteLLM, not Light Telem.\"\n";
        let mut cfg: Config = toml::from_str(old).unwrap();
        cfg.migrate();
        assert_eq!(cfg.prompt, "My instructions");
        let text = cfg.prompt_text();
        assert!(
            text.starts_with("Turn it into my own concise notes"),
            "{text}"
        );
        assert!(
            text.ends_with("Use bullet points. LiteLLM, not Light Telem."),
            "{text}"
        );
        // Built-ins are all still there, before it.
        assert_eq!(cfg.prompts.len(), Prompt::builtins().len() + 1);
        // Read once, never written back.
        let saved = toml::to_string_pretty(&cfg).unwrap();
        assert!(!saved.contains("instructions ="), "{saved}");
        assert!(!saved.contains("\nmode ="), "{saved}");
    }

    #[test]
    fn old_clean_up_mode_picks_clean_text() {
        let mut cfg: Config = toml::from_str("mode = \"cleanup\"\n").unwrap();
        cfg.migrate();
        assert_eq!(cfg.prompt, "Clean text");
        // Transcript only is gone: it falls back to Summary.
        let mut cfg: Config = toml::from_str("mode = \"transcript\"\n").unwrap();
        cfg.migrate();
        assert_eq!(cfg.prompt, "Summary");
    }

    #[test]
    fn a_deleted_pick_falls_back_to_the_first_prompt() {
        let mut cfg = Config {
            prompt: "Gone".into(),
            ..Config::default()
        };
        cfg.migrate();
        assert_eq!(cfg.prompt, "Summary");
        assert_eq!(cfg.unused_prompt_name("Summary"), "Summary 2");
        assert_eq!(cfg.unused_prompt_name("New prompt"), "New prompt");
    }

    /// A fresh folder under the system's temp folder.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ramble-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn no_file_is_the_defaults_and_no_problem() {
        let dir = scratch("none");
        let loaded = Config::load_from(&dir.join("config.toml"));
        assert_eq!(loaded.problem, None);
        assert_eq!(loaded.config.prompt, "Summary");
    }

    #[test]
    fn a_file_that_does_not_parse_is_kept_aside() {
        let dir = scratch("parse");
        let path = dir.join("config.toml");
        std::fs::write(&path, "provider = [not toml").unwrap();
        let loaded = Config::load_from(&path);
        let bad = dir.join("config.toml.bad");
        assert_eq!(loaded.problem, Some(LoadProblem::SetAside(bad.clone())));
        assert!(!path.exists(), "the next save must not land on it");
        assert_eq!(
            std::fs::read_to_string(bad).unwrap(),
            "provider = [not toml"
        );
    }

    #[test]
    fn a_file_that_is_not_text_is_kept_aside_not_overwritten() {
        let dir = scratch("bytes");
        let path = dir.join("config.toml");
        let original = b"[google]\napi_key = \"AIza-real\"\n# caf\xe9\n";
        std::fs::write(&path, original).unwrap();
        let loaded = Config::load_from(&path);
        assert!(
            matches!(loaded.problem, Some(LoadProblem::SetAside(_))),
            "problem was {:?}",
            loaded.problem
        );
        // What used to happen next: a save over the old file.
        loaded.config.save_to(&path).unwrap();
        assert_eq!(
            std::fs::read(dir.join("config.toml.bad")).unwrap(),
            original
        );
    }

    #[test]
    fn the_default_shortcut_leaves_browser_tabs_alone_off_macos() {
        let default = default_hotkey();
        if cfg!(target_os = "macos") {
            assert_eq!(default, "ctrl+T");
        } else {
            assert!(
                default.matches('+').count() >= 2,
                "{default} needs two modifiers"
            );
        }
    }

    #[test]
    fn a_key_never_shows_in_debug_output() {
        let mut cfg = Config::default();
        cfg.anthropic.api_key = "sk-ant-secret".into();
        let shown = format!("{cfg:?}");
        assert!(!shown.contains("sk-ant-secret"), "{shown}");
        assert!(shown.contains("[key]"), "{shown}");
    }

    #[test]
    fn empty_model_falls_back_to_default() {
        let mut cfg = Config::default();
        cfg.anthropic.model = "  ".into();
        assert_eq!(cfg.model(Provider::Anthropic), "claude-haiku-5-5");
    }
}
