//! Ramble's engine: voice activity → local speech-to-text (Parakeet or Canary) →
//! a result written by an LLM (Anthropic, Google, OpenAI, DeepSeek, or
//! a model on this computer), with the microphone and the recording
//! session the desktop app runs on top.
//!
//! # Features
//!
//! - `capture` (default): the microphone (`capture`) and the `Engine`
//!   that runs a recording session. Brings in the other two.
//! - `stt`: model downloads (`models`), resampling and voice activity
//!   (`segmenter`), and `Transcriber`, which runs Parakeet or Canary.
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
//! use ramble_core::{Language, SpeechModel, Transcriber, models};
//!
//! // Canary is told the language; Parakeet works it out (pass `None`).
//! let model = SpeechModel::Canary;
//! models::ensure(model, &|_, _, _| {})?;
//! let mut transcriber = Transcriber::load(model, &models::dir(model))?;
//! // Segments of at most 12 s, cut at pauses.
//! let mut segmenter = Segmenter::new(smoothed(best_vad())).max_segment_secs(12.0);
//! let audio_16k_mono: Vec<f32> = vec![0.0; RATE as usize * 5];
//! for segment in segmenter.push(&audio_16k_mono) {
//!     let started_ms = segment.start_sample * 1000 / u64::from(RATE);
//!     let heard = transcriber.transcribe(&segment.samples, Some(Language::Es))?;
//!     println!("{started_ms} ms: {}", heard.text);
//!     for word in &heard.words {
//!         // Word times count from the segment's start; Canary gives none.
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
//! use ramble_core::{Config, Engine, Event, StartOptions};
//!
//! let engine = Engine::new(Arc::new(|event: Event| match event {
//!     Event::Text(piece) => println!("heard: {piece}"),
//!     Event::Result { text, .. } => println!("result: {text}"),
//!     _ => {}
//! }));
//! let config = Config::load().config;
//! engine.start(StartOptions::from_config(&config));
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
pub mod speech;
#[cfg(feature = "stt")]
mod transcriber;

pub use config::{Config, HotkeyMode, LoadProblem, Loaded, Prompt, Provider, Theme};
pub use error::{Error, LlmError};
#[cfg(feature = "capture")]
pub use session::{Engine, Event, Sink, StartOptions, State, StopReason};
pub use speech::{Language, SpeechModel};
#[cfg(feature = "stt")]
pub use transcriber::{Transcriber, Transcript, Word};
