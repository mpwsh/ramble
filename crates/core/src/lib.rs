//! Ramble's engine: microphone → voice activity → local speech-to-text
//! (Parakeet) → a result written by an LLM (Anthropic, Google, OpenAI,
//! DeepSeek, or a model on this computer). No UI here; the desktop app
//! and, later, the LAN server for phones sit on top.
//!
//! ```no_run
//! use std::sync::Arc;
//!
//! use ramble_core::{Config, Engine, Event};
//!
//! let engine = Engine::new(Arc::new(|event: Event| match event {
//!     Event::Text(piece) => println!("heard: {piece}"),
//!     Event::Result { text, .. } => println!("result: {text}"),
//!     _ => {}
//! }));
//! let config = Config::load().config;
//! engine.start(config.input_device.clone(), config.silence_stop_secs);
//! // … later: stop, then send what was heard.
//! engine.stop();
//! engine.summarize(&config, "what the person said".into());
//! ```

pub mod capture;
pub mod config;
mod error;
pub mod llm;
pub mod models;
pub mod net;
pub mod segmenter;
pub mod session;

pub use config::{Config, HotkeyMode, LoadProblem, Loaded, Prompt, Provider, Theme};
pub use error::{Error, LlmError};
pub use session::{Engine, Event, Sink, State, StopReason};
