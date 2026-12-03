//! Parakeet speech to text for audio the caller already has: 16 kHz
//! mono `f32`, usually one [`Segment`](crate::segmenter::Segment) at a
//! time. The desktop app's session runs on it, and so can a server.

use std::path::Path;
use std::time::Instant;

use transcribe_rs::onnx::Quantization;
use transcribe_rs::onnx::parakeet::{ParakeetModel, ParakeetParams, TimestampGranularity};

use crate::Error;

/// The loaded speech model, about 670 MB in memory. Load it once and
/// share it: [`transcribe`](Self::transcribe) takes `&mut self`, so
/// one thread does the transcribing (several speakers queue for it).
pub struct Transcriber {
    model: ParakeetModel,
    params: ParakeetParams,
}

/// What one piece of audio said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transcript {
    /// The text, trimmed; empty when nothing was said.
    pub text: String,
    /// Each word with its time, in order.
    pub words: Vec<Word>,
}

/// One word and when it was said, in milliseconds from the start of the
/// audio given to [`Transcriber::transcribe`]. For a segment, add the
/// segment's own start to place it in the whole stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// The word as written, with its punctuation ("Hello,").
    pub text: String,
    /// When it starts.
    pub start_ms: u32,
    /// When it ends.
    pub end_ms: u32,
}

impl Transcriber {
    /// Loads Parakeet (int8) from `dir`, usually
    /// [`models::parakeet_dir`](crate::models::parakeet_dir) after
    /// [`models::ensure`](crate::models::ensure). Takes a few seconds.
    ///
    /// # Errors
    ///
    /// [`Error::Stt`] when a model file is missing, damaged or can't be
    /// read, or ONNX Runtime can't start.
    pub fn load(dir: &Path) -> Result<Self, Error> {
        let started = Instant::now();
        let model = ParakeetModel::load(dir, &Quantization::Int8).map_err(|e| {
            Error::Stt(format!(
                "Could not load the speech model from {}: {e}",
                dir.display()
            ))
        })?;
        log::info!("Parakeet loaded in {:.1?}", started.elapsed());
        Ok(Self {
            model,
            params: ParakeetParams {
                timestamp_granularity: Some(TimestampGranularity::Word),
                ..ParakeetParams::default()
            },
        })
    }

    /// Transcribes `samples`: 16 kHz mono, any length the model takes
    /// (the segmenter's pieces, up to 30 s, are what it is tuned for).
    ///
    /// # Errors
    ///
    /// [`Error::Stt`] when the model fails on this audio. The model
    /// stays usable for the next piece.
    pub fn transcribe(&mut self, samples: &[f32]) -> Result<Transcript, Error> {
        let started = Instant::now();
        let result = self
            .model
            .transcribe_with(samples, &self.params)
            .map_err(|e| Error::Stt(format!("Could not transcribe the audio: {e}")))?;
        let transcript = Transcript {
            text: result.text.trim().to_owned(),
            words: result
                .segments
                .unwrap_or_default()
                .into_iter()
                .filter_map(|w| {
                    let text = w.text.trim();
                    (!text.is_empty()).then(|| Word {
                        text: text.to_owned(),
                        start_ms: to_ms(w.start),
                        end_ms: to_ms(w.end),
                    })
                })
                .collect(),
        };
        log::debug!(
            "{:.1} s of audio in {:.2?}: {:?}",
            samples.len() as f32 / 16_000.0,
            started.elapsed(),
            transcript.text
        );
        Ok(transcript)
    }
}

/// Seconds to whole milliseconds; negative (before the audio) is 0.
fn to_ms(secs: f32) -> u32 {
    (secs.max(0.0) * 1000.0).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transcriber_can_move_to_its_own_thread() {
        fn is_send<T: Send>() {}
        is_send::<Transcriber>();
    }

    #[test]
    fn times_round_to_milliseconds_and_never_go_negative() {
        assert_eq!(to_ms(1.2344), 1234);
        assert_eq!(to_ms(1.2346), 1235);
        assert_eq!(to_ms(-0.1), 0);
    }

    #[test]
    fn a_missing_model_is_an_error_naming_the_folder() {
        let dir = std::env::temp_dir().join("ramble-no-model-here");
        let Err(Error::Stt(msg)) = Transcriber::load(&dir) else {
            panic!("loading from an empty folder should fail");
        };
        assert!(msg.contains("ramble-no-model-here"), "got {msg}");
    }
}
