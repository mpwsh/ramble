//! The engine's error type. Every variant carries a message written for
//! the person using the app: the UI shows `to_string()` as it is.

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

/// A summary or model-list failure, worded for where it is shown: the
/// status line says where to fix it ("… Check it in Settings."), the
/// settings page, being that place, doesn't.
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

    /// A failure fixed in Settings: `what` happened, `fix` is what to do
    /// there, without "in Settings" and without a full stop.
    pub fn fix_in_settings(what: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            fix_in_settings: Some(fix.into()),
        }
    }

    /// The message for the settings page itself.
    pub fn on_settings_page(&self) -> String {
        match &self.fix_in_settings {
            Some(fix) => format!("{} {fix}.", self.what),
            None => self.what.clone(),
        }
    }
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.fix_in_settings {
            Some(fix) => write!(f, "{} {fix} in Settings.", self.what),
            None => f.write_str(&self.what),
        }
    }
}

impl Error {
    /// An [`Error::Llm`] with nothing to change in Settings.
    pub(crate) fn llm(what: impl Into<String>) -> Self {
        Self::Llm(LlmError::plain(what))
    }
}
