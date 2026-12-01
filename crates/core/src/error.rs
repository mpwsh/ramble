//! The engine's error type. Every variant carries a message written for
//! the person using the app: the UI shows `to_string()` as it is.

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
    Llm(String),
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
