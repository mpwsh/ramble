//! The summary request: what goes to the provider, and running it.

use super::{anthropic, google, openai, prompt};
use crate::Error;
use crate::config::{Config, Provider};

/// Tokens one request used, as the provider counted them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usage {
    /// The prompt and the transcript.
    pub input: u64,
    /// The answer, thinking included where the provider counts it.
    pub output: u64,
}

/// What came back: the text, and the tokens it took when the provider
/// said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    /// The answer, trimmed.
    pub text: String,
    /// `None` when the provider did not report it.
    pub usage: Option<Usage>,
    /// The model stopped at its output limit: the end is missing.
    pub truncated: bool,
}

/// The most a result may run to, in tokens: far more than a summary
/// needs. A result that reaches it comes back with
/// [`Completion::truncated`] set.
pub(super) const MAX_OUTPUT_TOKENS: u32 = 8192;

/// One request's worth of settings, copied out of [`Config`] so the
/// thread that runs it never holds the config. Its `Debug` leaves the
/// key out.
#[derive(Clone)]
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

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("provider", &self.provider)
            .field("api_key", &crate::config::redacted(&self.api_key))
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("system", &self.system)
            .field("transcript", &self.transcript)
            .finish()
    }
}

impl Request {
    /// The request for `transcript` under `cfg`: its provider and model,
    /// and the prompt picked on the record page.
    ///
    /// # Errors
    ///
    /// When the transcript is empty, or the chosen provider has no API
    /// key.
    pub fn from_config(cfg: &Config, transcript: &str) -> Result<Self, Error> {
        if transcript.trim().is_empty() {
            return Err(Error::llm(
                "The transcript is empty. Record something first.",
            ));
        }
        let provider = cfg.provider;
        let api_key = match cfg.api_key(provider) {
            Some(key) => key,
            None if !provider.needs_key() => String::new(),
            None => {
                return Err(Error::Llm(crate::LlmError::fix_in_settings(
                    format!("No {} API key is set.", provider.label()),
                    "Add one",
                )));
            }
        };
        Ok(Self {
            provider,
            api_key,
            base_url: cfg.base_url(provider),
            // Never empty: an empty setting falls back to the default.
            model: cfg.model(provider),
            system: prompt::system_prompt(
                cfg.prompt_text(),
                &cfg.translate_to,
                &cfg.vocabulary,
                cfg.speech_model
                    .takes_language()
                    .then_some(cfg.spoken_language),
            ),
            transcript: transcript.to_owned(),
        })
    }

    /// Sends the request and returns the model's text, trimmed, with
    /// the tokens it took.
    ///
    /// # Errors
    ///
    /// The provider's own message when it refuses or fails, or a
    /// network error, or an empty reply.
    pub fn run(&self) -> Result<Completion, Error> {
        let Completion {
            text,
            usage,
            truncated,
        } = match self.provider {
            Provider::Anthropic => anthropic::complete(self)?,
            Provider::Google => google::complete(self)?,
            Provider::OpenAi | Provider::DeepSeek | Provider::Local => {
                openai::complete(openai::service(self.provider), self)?
            }
        };
        let text = text.trim().to_owned();
        if text.is_empty() {
            return Err(Error::Llm(crate::LlmError::fix_in_settings(
                "The model returned no text. Run it again, or",
                "pick another model",
            )));
        }
        if truncated {
            log::warn!("{}: the result reached the output limit", self.model);
        }
        Ok(Completion {
            text,
            usage,
            truncated,
        })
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
