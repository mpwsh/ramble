//! The engine's error type. Every variant's `to_string()` is a message a
//! person can read as it is, without naming an app or its screens: an
//! app that has a Settings page points there with
//! [`Error::pointing_to_settings`].

use std::fmt;

/// What went wrong, by the stage that failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The microphone could not be found, opened or read.
    #[error("{0}")]
    Audio(String),
    /// The speech model could not be loaded or run.
    #[error("{0}")]
    Stt(String),
    /// The summary request failed, or had nothing to send it with.
    #[error("{0}")]
    Llm(LlmError),
    /// A model file could not be fetched. The detail is for the log.
    #[error("Could not download the speech model. Check your connection and try again.")]
    Download(String),
    /// The settings file could not be written. The detail is for the log.
    #[error("Could not save the settings. Check that your config folder can be written to.")]
    Config(String),
    /// A file operation failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// An LLM request or model-list failure: what happened, and what to
/// change ("… Check the API key."), if anything. An app shows
/// [`pointing_to_settings`](Self::pointing_to_settings) where the fix
/// is on its Settings page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmError {
    what: String,
    /// What to do in Settings ("Check the API key"), if anything.
    fix_in_settings: Option<String>,
}

impl LlmError {
    /// A failure with nothing to change in Settings.
    pub fn plain(what: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            fix_in_settings: None,
        }
    }

    /// A failure fixed by changing a setting: `what` happened, `fix` is
    /// what to change ("Check the API key"), without a full stop.
    pub fn fix_in_settings(what: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            fix_in_settings: Some(fix.into()),
        }
    }

    /// The message with the fix placed on a Settings page ("… Check the
    /// API key in Settings."), for an app's status line.
    pub fn pointing_to_settings(&self) -> String {
        match &self.fix_in_settings {
            Some(fix) => format!("{} {fix} in Settings.", self.what),
            None => self.what.clone(),
        }
    }
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.fix_in_settings {
            Some(fix) => write!(f, "{} {fix}.", self.what),
            None => f.write_str(&self.what),
        }
    }
}

impl Error {
    /// An [`Error::Llm`] with nothing to change in Settings.
    #[cfg(feature = "llm")]
    pub(crate) fn llm(what: impl Into<String>) -> Self {
        Self::Llm(LlmError::plain(what))
    }

    /// The message, with an LLM error's fix placed on a Settings page
    /// (see [`LlmError::pointing_to_settings`]); others as they are.
    pub fn pointing_to_settings(&self) -> String {
        match self {
            Self::Llm(e) => e.pointing_to_settings(),
            other => other.to_string(),
        }
    }
}
