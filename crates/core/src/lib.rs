//! Ramble's engine: voice activity → local speech-to-text (Parakeet) →
//! a result written by an LLM (Anthropic, Google, OpenAI, DeepSeek, or
//! a model on this computer), with the microphone and the recording
//! session the desktop app runs on top.
//!
//! # Features
//!
//! - `capture` (default): the microphone (`capture`) and the `Engine`
//!   that runs a recording session. Brings in the other two.
//! - `stt`: model downloads (`models`), resampling and voice activity
//!   (`segmenter`), and `Transcriber`.
//! - `llm`: requests to the LLM services (`llm`).
//!
//! A server with its own audio takes `default-features = false,
//! features = ["stt", "llm"]`: no audio devices, no cpal.
//!
//! # Transcribing audio you already have
//!
//! ```no_run
//! # #[cfg(feature = "stt")]
//! # fn main() -> Result<(), ramble_core::Error> {
//! use ramble_core::segmenter::{RATE, Segmenter, best_vad, smoothed};
//! use ramble_core::{Transcriber, models};
//!
//! models::ensure(&|_, _, _| {})?;
//! let mut transcriber = Transcriber::load(&models::parakeet_dir())?;
//! // Segments of at most 12 s, cut at pauses.
//! let mut segmenter = Segmenter::new(smoothed(best_vad())).max_segment_secs(12.0);
//! let audio_16k_mono: Vec<f32> = vec![0.0; RATE as usize * 5];
//! for segment in segmenter.push(&audio_16k_mono) {
//!     let started_ms = segment.start_sample * 1000 / u64::from(RATE);
//!     let heard = transcriber.transcribe(&segment.samples)?;
//!     println!("{started_ms} ms: {}", heard.text);
//!     for word in &heard.words {
//!         // Word times count from the segment's start.
//!         println!("  {} {}..{} ms", word.text, word.start_ms, word.end_ms);
//!     }
//! }
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "stt"))]
//! # fn main() {}
//! ```
//!
//! # A recording session from the microphone
//!
//! ```no_run
//! # #[cfg(feature = "capture")]
//! # fn main() {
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
//! # }
//! # #[cfg(not(feature = "capture"))]
//! # fn main() {}
//! ```

#[cfg(feature = "capture")]
pub mod capture;
pub mod config;
mod error;
#[cfg(feature = "llm")]
pub mod llm;
#[cfg(feature = "stt")]
pub mod models;
#[cfg(feature = "net")]
pub mod net;
#[cfg(feature = "stt")]
pub mod segmenter;
#[cfg(feature = "capture")]
pub mod session;
#[cfg(feature = "stt")]
mod transcriber;

pub use config::{Config, HotkeyMode, LoadProblem, Loaded, Prompt, Provider, Theme};
pub use error::{Error, LlmError};
#[cfg(feature = "capture")]
pub use session::{Engine, Event, Sink, State, StopReason};
#[cfg(feature = "stt")]
pub use transcriber::{Transcriber, Transcript, Word};
