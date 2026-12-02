//! Ramble's engine: microphone → voice activity → local speech-to-text
//! (Parakeet) → an LLM summary (Anthropic or Google). No UI here; the
//! desktop app and, later, the LAN server for phones sit on top.

pub mod capture;
pub mod config;
mod error;
pub mod llm;
pub mod models;
pub mod segmenter;
pub mod session;

pub use config::{Config, HotkeyMode, Prompt, Provider, Theme};
pub use error::Error;
pub use session::{Engine, Event, Sink, State, StopReason};
