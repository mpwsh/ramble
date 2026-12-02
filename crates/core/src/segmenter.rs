//! From raw microphone audio to speech segments: resampling to 16 kHz,
//! voice activity detection, and the silence clock that ends a
//! recording by itself.
//!
//! A segment is one stretch of speech between pauses (VAD hangover,
//! ~0.75 s), cut at [`MAX_SEGMENT_SECS`] if the speaker never pauses.
//! Each segment is transcribed as soon as it closes, which is what
//! makes the transcript appear while you talk.

use std::mem;

use rubato::{FftFixedIn, Resampler};
use transcribe_rs::vad::{SileroVad, SmoothedVad, Vad};

use crate::Error;

/// The rate everything after resampling runs at, in Hz.
pub const RATE: u32 = 16_000;
/// 30 ms at 16 kHz: Silero's frame.
pub const FRAME: usize = 480;
const FRAMES_PER_SEC: f32 = RATE as f32 / FRAME as f32;
/// A segment longer than this is cut even mid-speech.
pub const MAX_SEGMENT_SECS: f32 = 30.0;
/// Shorter "speech" is a click or a cough: dropped.
const MIN_SEGMENT_SECS: f32 = 0.3;

/// Audio kept from before the onset, so the first syllable survives.
const PREFILL_FRAMES: usize = 15;
/// Pause that closes a segment (25 × 30 ms = 750 ms).
const HANGOVER_FRAMES: usize = 25;
const ONSET_FRAMES: usize = 2;

/// Wraps a frame-level VAD in onset/hangover smoothing.
pub fn smoothed(inner: Box<dyn Vad>) -> Box<dyn Vad> {
    Box::new(SmoothedVad::new(
        inner,
        PREFILL_FRAMES,
        HANGOVER_FRAMES,
        ONSET_FRAMES,
    ))
}

/// Silero when its model is on disk and answers a test frame (a wrong
/// or damaged file fails there, not at load); else the energy detector.
/// Not yet smoothed: see [`smoothed`].
pub fn best_vad() -> Box<dyn Vad> {
    let probe = vec![0.0f32; FRAME];
    match SileroVad::new(crate::models::silero_path(), 0.4) {
        Ok(mut v) => match v.is_speech(&probe) {
            Ok(_) => {
                v.reset();
                log::info!("voice detection: Silero VAD");
                return Box::new(v);
            }
            Err(e) => log::warn!("Silero VAD failed its test frame ({e})"),
        },
        Err(e) => log::info!("Silero VAD unavailable ({e})"),
    }
    log::info!("voice detection: energy detector");
    Box::new(AdaptiveEnergyVad::default())
}

/// Device rate → 16 kHz mono. Its buffers are reused from one push to
/// the next, so a recording allocates nothing per callback once warm.
pub struct To16k {
    inner: Option<FftFixedIn<f32>>,
    pending: Vec<f32>,
    /// One chunk's output, as the resampler writes it.
    chunk_out: Vec<Vec<f32>>,
    out: Vec<f32>,
}

impl To16k {
    /// A converter from `rate_in` Hz.
    ///
    /// # Errors
    ///
    /// When the resampler cannot be built for that ratio.
    pub fn new(rate_in: u32) -> Result<Self, Error> {
        let inner = if rate_in == RATE {
            None
        } else {
            Some(
                FftFixedIn::<f32>::new(rate_in as usize, RATE as usize, 1024, 2, 1)
                    .map_err(|e| Error::Audio(format!("resampler: {e}")))?,
            )
        };
        let chunk_out = inner
            .as_ref()
            .map_or_else(Vec::new, |rs| rs.output_buffer_allocate(true));
        Ok(Self {
            inner,
            pending: Vec::new(),
            chunk_out,
            out: Vec::new(),
        })
    }

    /// Feeds device-rate samples; returns whatever 16 kHz audio is ready,
    /// valid until the next push.
    pub fn push(&mut self, samples: &[f32]) -> &[f32] {
        self.out.clear();
        let Some(rs) = self.inner.as_mut() else {
            self.out.extend_from_slice(samples);
            return &self.out;
        };
        self.pending.extend_from_slice(samples);
        let mut used = 0;
        loop {
            let need = rs.input_frames_next();
            if self.pending.len() - used < need {
                break;
            }
            let chunk = &self.pending[used..used + need];
            match rs.process_into_buffer(&[chunk], &mut self.chunk_out, None) {
                Ok((_, written)) => self.out.extend_from_slice(&self.chunk_out[0][..written]),
                Err(e) => log::warn!("resampler: {e}"),
            }
            used += need;
        }
        self.pending.drain(..used);
        &self.out
    }

    /// Whatever is left at the end of a recording.
    pub fn flush(&mut self) -> Vec<f32> {
        let Some(rs) = self.inner.as_mut() else {
            return Vec::new();
        };
        if self.pending.is_empty() {
            return Vec::new();
        }
        let rest = mem::take(&mut self.pending);
        match rs.process_partial(Some(&[rest]), None) {
            Ok(mut out) => mem::take(&mut out[0]),
            Err(e) => {
                log::warn!("resampler flush: {e}");
                Vec::new()
            }
        }
    }
}

/// 16 kHz audio in, closed speech segments out, plus the silence clock.
pub struct Segmenter {
    vad: Box<dyn Vad>,
    frame: Vec<f32>,
    current: Vec<f32>,
    /// Samples at the head of `current` that came from before the onset.
    prefill_len: usize,
    in_speech: bool,
    /// Frames since the VAD last said "speech".
    quiet_frames: u64,
    level: f32,
}

impl Segmenter {
    /// A segmenter deciding speech with `vad`, which must take
    /// [`FRAME`]-sample frames (wrap it with [`smoothed`] first).
    pub fn new(vad: Box<dyn Vad>) -> Self {
        debug_assert_eq!(vad.frame_size(), FRAME);
        Self {
            vad,
            frame: Vec::with_capacity(FRAME),
            current: Vec::new(),
            prefill_len: 0,
            in_speech: false,
            quiet_frames: 0,
            level: 0.0,
        }
    }

    /// The voice detector, back, for the next recording to reuse (after
    /// [`Vad::reset`]).
    pub fn into_vad(self) -> Box<dyn Vad> {
        self.vad
    }

    /// Feeds 16 kHz audio; returns the segments that closed.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        let mut closed = Vec::new();
        let mut rest = samples;
        while !rest.is_empty() {
            let take = (FRAME - self.frame.len()).min(rest.len());
            self.frame.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if self.frame.len() == FRAME {
                // Lent out and given back: no new buffer per frame.
                let mut frame = mem::take(&mut self.frame);
                if let Some(seg) = self.on_frame(&frame) {
                    closed.push(seg);
                }
                frame.clear();
                self.frame = frame;
            }
        }
        closed
    }

    fn on_frame(&mut self, frame: &[f32]) -> Option<Vec<f32>> {
        self.level = rms(frame);
        let speech = match self.vad.is_speech(frame) {
            Ok(s) => s,
            Err(e) => {
                log::warn!("vad: {e}");
                false
            }
        };
        if speech {
            self.quiet_frames = 0;
            if !self.in_speech {
                self.in_speech = true;
                self.current = self.vad.drain_prefill();
                self.prefill_len = self.current.len();
            }
            self.current.extend_from_slice(frame);
            if self.current.len() as f32 >= MAX_SEGMENT_SECS * RATE as f32 {
                // Still talking: cut here and carry on in a new segment.
                let seg = self.take(0);
                self.prefill_len = 0;
                return seg;
            }
            None
        } else {
            self.quiet_frames += 1;
            if self.in_speech {
                self.in_speech = false;
                // The VAD held "speech" through the hangover: that tail
                // is pause, not voice.
                return self.take(HANGOVER_FRAMES * FRAME);
            }
            None
        }
    }

    /// The open segment, unless what it holds of actual voice (less the
    /// prefill and `tail` samples of trailing pause) is too short.
    fn take(&mut self, tail: usize) -> Option<Vec<f32>> {
        let seg = mem::take(&mut self.current);
        let voiced = seg.len().saturating_sub(self.prefill_len + tail);
        (voiced as f32 >= MIN_SEGMENT_SECS * RATE as f32).then_some(seg)
    }

    /// The open segment, at the end of a recording.
    pub fn finish(&mut self) -> Option<Vec<f32>> {
        if self.in_speech {
            self.current.append(&mut self.frame);
        }
        self.in_speech = false;
        self.take(0)
    }

    /// Seconds since speech was last heard (since the start if never).
    pub fn quiet_secs(&self) -> f32 {
        self.quiet_frames as f32 / FRAMES_PER_SEC
    }

    /// The last frame's loudness for a meter, 0..1 over −60..0 dBFS.
    pub fn level(&self) -> f32 {
        let db = 20.0 * self.level.max(1e-6).log10();
        ((db + 60.0) / 60.0).clamp(0.0, 1.0)
    }
}

fn rms(frame: &[f32]) -> f32 {
    (frame.iter().map(|s| s * s).sum::<f32>() / frame.len().max(1) as f32).sqrt()
}

/// Energy VAD whose threshold follows the room's noise floor: the
/// fallback when the Silero model is not available.
pub struct AdaptiveEnergyVad {
    floor: f32,
}

impl Default for AdaptiveEnergyVad {
    fn default() -> Self {
        Self { floor: 0.002 }
    }
}

impl Vad for AdaptiveEnergyVad {
    fn frame_size(&self) -> usize {
        FRAME
    }

    fn is_speech(&mut self, frame: &[f32]) -> Result<bool, transcribe_rs::TranscribeError> {
        let e = rms(frame);
        // Falls fast toward quieter frames, creeps up slowly, so speech
        // itself barely moves it.
        if e < self.floor {
            self.floor = 0.8 * self.floor + 0.2 * e;
        } else {
            // Doubles in ~40 s of unbroken sound: a fan that starts up
            // is learned, a long sentence is not.
            self.floor *= 1.0005;
        }
        self.floor = self.floor.clamp(1e-4, 0.02);
        Ok(e > (self.floor * 3.5).max(0.006))
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32, amp: f32) -> Vec<f32> {
        let n = (secs * RATE as f32) as usize;
        (0..n)
            .map(|i| amp * (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / RATE as f32).sin())
            .collect()
    }

    fn segmenter() -> Segmenter {
        Segmenter::new(smoothed(Box::new(AdaptiveEnergyVad::default())))
    }

    #[test]
    fn speech_between_pauses_is_one_segment() {
        let mut s = segmenter();
        let mut closed = s.push(&tone(1.0, 0.0));
        closed.extend(s.push(&tone(2.0, 0.3)));
        closed.extend(s.push(&tone(1.5, 0.0)));
        assert_eq!(closed.len(), 1);
        let secs = closed[0].len() as f32 / RATE as f32;
        // 2 s of tone, plus prefill and hangover.
        assert!((2.0..3.5).contains(&secs), "segment was {secs} s");
        assert!(s.quiet_secs() > 0.5);
    }

    #[test]
    fn long_speech_is_cut() {
        let mut s = segmenter();
        let closed = s.push(&tone(MAX_SEGMENT_SECS + 5.0, 0.3));
        assert_eq!(closed.len(), 1);
        assert!(s.finish().is_some(), "the rest stays open until the end");
    }

    #[test]
    fn clicks_are_dropped() {
        let mut s = segmenter();
        let mut closed = s.push(&tone(1.0, 0.0));
        closed.extend(s.push(&tone(0.07, 0.5)));
        closed.extend(s.push(&tone(0.1, 0.0)));
        assert!(closed.is_empty());
        assert!(s.finish().is_none());
    }

    #[test]
    fn silence_clock_runs_without_speech() {
        let mut s = segmenter();
        s.push(&tone(3.0, 0.0));
        assert!((s.quiet_secs() - 3.0).abs() < 0.1);
    }

    #[test]
    fn resampling_in_small_pushes_matches_one_big_push() {
        let input: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.01).sin()).collect();
        let mut whole = To16k::new(48_000).unwrap();
        let all_at_once = whole.push(&input).to_vec();
        let mut pieces = To16k::new(48_000).unwrap();
        let mut in_pieces = Vec::new();
        // 10 ms callbacks, as a device sends them.
        for chunk in input.chunks(480) {
            in_pieces.extend_from_slice(pieces.push(chunk));
        }
        assert_eq!(in_pieces, all_at_once);
    }

    #[test]
    fn resamples_48k_to_16k() {
        let mut r = To16k::new(48_000).unwrap();
        let mut out = r.push(&vec![0.0; 48_000]).to_vec();
        out.extend(r.flush());
        let n = out.len() as i64;
        assert!((n - 16_000).abs() < 1200, "got {n} samples");
    }
}
