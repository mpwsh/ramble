//! The summary request: what goes to the provider, and running it.

use super::{anthropic, google, openai, prompt};
use crate::Error;
use crate::config::{Config, Mode, Provider};

/// One request's worth of settings, copied out of [`Config`] so the
/// worker thread never holds the config.
#[derive(Debug, Clone)]
pub struct Request {
    /// Who runs it.
    pub provider: Provider,
    /// The provider's API key; empty for a local server without one.
    pub api_key: String,
    /// The server, for a local model; empty for the public APIs.
    pub base_url: String,
    /// The model id, as the provider names it.
    pub model: String,
    /// The instructions: see [`prompt::system_prompt`].
    pub system: String,
    /// What was said.
    pub transcript: String,
}

impl Request {
    /// The request for `transcript` under `cfg`, or `None` when the mode
    /// needs no LLM (transcript only).
    ///
    /// # Errors
    ///
    /// When the chosen provider has no API key.
    pub fn from_config(cfg: &Config, transcript: &str) -> Result<Option<Self>, Error> {
        if cfg.mode == Mode::Transcript {
            return Ok(None);
        }
        let provider = cfg.provider;
        let api_key = match cfg.api_key(provider) {
            Some(key) => key,
            None if !provider.needs_key() => String::new(),
            None => {
                return Err(Error::Llm(format!(
                    "Add your {} API key in Settings, then run it again.",
                    provider.label()
                )));
            }
        };
        let model = cfg.model(provider);
        if model.is_empty() {
            return Err(Error::Llm(
                "Pick a model in Settings: Fetch list shows what the server has.".into(),
            ));
        }
        Ok(Some(Self {
            provider,
            api_key,
            base_url: cfg.base_url(provider),
            model,
            system: prompt::system_prompt(cfg.mode, &cfg.translate_to, &cfg.instructions),
            transcript: transcript.to_owned(),
        }))
    }

    /// Sends the request and returns the model's text, trimmed.
    ///
    /// # Errors
    ///
    /// The provider's own message when it refuses or fails, or a
    /// network error, or an empty reply.
    pub fn run(&self) -> Result<String, Error> {
        let text = match self.provider {
            Provider::Anthropic => anthropic::complete(self)?,
            Provider::Google => google::complete(self)?,
            Provider::OpenAi | Provider::DeepSeek | Provider::Local => {
                openai::complete(openai::service(self.provider), self)?
            }
        };
        let text = text.trim().to_owned();
        if text.is_empty() {
            return Err(Error::Llm(
                "The model returned no text. Run it again, or pick another model in Settings."
                    .into(),
            ));
        }
        Ok(text)
    }
}

/// The model ids `provider` offers for text generation, newest first
/// as the API lists them. `base_url` is the server for a local model,
/// empty for the public APIs.
///
/// # Errors
///
/// The provider's message when the key is refused, or a network error.
pub fn list_models(
    provider: Provider,
    api_key: &str,
    base_url: &str,
) -> Result<Vec<String>, Error> {
    match provider {
        Provider::Anthropic => anthropic::list_models(api_key),
        Provider::Google => google::list_models(api_key),
        Provider::OpenAi | Provider::DeepSeek | Provider::Local => {
            openai::list_models(openai::service(provider), api_key, base_url)
        }
    }
}
