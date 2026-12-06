//! From raw microphone audio to speech segments: resampling to 16 kHz,
//! voice activity detection, and the silence clock that ends a
//! recording by itself.
//!
//! A [`Segment`] is one stretch of speech between pauses (VAD
//! hangover, ~0.75 s), cut near the segmenter's maximum length
//! ([`DEFAULT_MAX_SEGMENT_SECS`] unless set) if the speaker never
//! pauses: at the quietest moment of its last two seconds, most likely
//! between two words. Each segment is transcribed as soon as it closes,
//! which is what makes the transcript appear while you talk.

use std::mem;

use rubato::{FftFixedIn, Resampler};
use transcribe_rs::vad::{SileroVad, SmoothedVad, Vad};

use crate::Error;

/// The rate everything after resampling runs at, in Hz.
pub const RATE: u32 = 16_000;
/// 30 ms at 16 kHz: Silero's frame.
pub const FRAME: usize = 480;
const FRAMES_PER_SEC: f32 = RATE as f32 / FRAME as f32;
/// A segment longer than this is cut even mid-speech, unless
/// [`Segmenter::max_segment_secs`] says otherwise.
pub const DEFAULT_MAX_SEGMENT_SECS: f32 = 30.0;
/// How far back from the maximum length a cut looks for the gap between
/// two words: 66 frames, 2 s. Never more than half the maximum.
const CUT_SEARCH_FRAMES: usize = 66;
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

/// Silero, from [`models::silero_path`](crate::models::silero_path),
/// once it has answered a test frame (a wrong or damaged file fails
/// there, not at load). Not yet smoothed: see [`smoothed`].
///
/// # Errors
///
/// [`Error::Stt`] when the model is missing or damaged, or ONNX Runtime
/// can't run it.
pub fn silero_vad() -> Result<Box<dyn Vad>, Error> {
    let path = crate::models::silero_path();
    let mut vad = SileroVad::new(&path, 0.4).map_err(|e| {
        Error::Stt(format!(
            "Could not load the voice detector from {}: {e}",
            path.display()
        ))
    })?;
    vad.is_speech(&[0.0; FRAME])
        .map_err(|e| Error::Stt(format!("The voice detector failed its test frame: {e}")))?;
    vad.reset();
    Ok(Box::new(vad))
}

/// [`silero_vad`] when it loads; else the energy detector, which needs
/// no model. Not yet smoothed: see [`smoothed`].
pub fn best_vad() -> Box<dyn Vad> {
    match silero_vad() {
        Ok(vad) => {
            log::info!("voice detection: Silero VAD");
            vad
        }
        Err(e) => {
            log::info!("{e}; voice detection: energy detector");
            Box::new(AdaptiveEnergyVad::default())
        }
    }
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

/// One stretch of speech, 16 kHz mono.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    /// Where the segment starts in everything given to this segmenter,
    /// counted in 16 kHz samples from the first: divide by [`RATE`] for
    /// seconds. Includes the audio kept from just before the voice was
    /// detected, so two segments with a short pause between them can
    /// overlap by up to that much (0.45 s).
    pub start_sample: u64,
    /// The audio.
    pub samples: Vec<f32>,
}

/// 16 kHz audio in, closed speech segments out, plus the silence clock.
pub struct Segmenter {
    vad: Box<dyn Vad>,
    frame: Vec<f32>,
    current: Vec<f32>,
    /// Where `current` starts, in samples since the first push.
    current_start: u64,
    /// Samples taken in whole frames so far: where the next frame starts.
    position: u64,
    /// Samples at the head of `current` that came from before the onset.
    prefill_len: usize,
    in_speech: bool,
    /// The open segment carries on from one cut mid-speech: however
    /// short, it is the end of a sentence, not a click.
    after_cut: bool,
    /// Frames since the VAD last said "speech".
    quiet_frames: u64,
    level: f32,
    /// A segment this long is cut, in samples.
    max_samples: usize,
}

impl Segmenter {
    /// A segmenter deciding speech with `vad`, which must take
    /// [`FRAME`]-sample frames (wrap it with [`smoothed`] first). It
    /// cuts segments at [`DEFAULT_MAX_SEGMENT_SECS`].
    pub fn new(vad: Box<dyn Vad>) -> Self {
        debug_assert_eq!(vad.frame_size(), FRAME);
        Self {
            vad,
            frame: Vec::with_capacity(FRAME),
            current: Vec::new(),
            current_start: 0,
            position: 0,
            prefill_len: 0,
            in_speech: false,
            after_cut: false,
            quiet_frames: 0,
            level: 0.0,
            max_samples: secs_to_samples(DEFAULT_MAX_SEGMENT_SECS),
        }
    }

    /// Cuts segments at `secs` instead (at the quietest moment of the
    /// last two seconds before it), even mid-speech. Values under 1 s
    /// are taken as 1 s.
    #[must_use]
    pub fn max_segment_secs(mut self, secs: f32) -> Self {
        self.max_samples = secs_to_samples(secs.max(1.0));
        self
    }

    /// The voice detector, back, for the next recording to reuse (after
    /// [`Vad::reset`]).
    pub fn into_vad(self) -> Box<dyn Vad> {
        self.vad
    }

    /// Feeds 16 kHz audio; returns the segments that closed.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Segment> {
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

    /// One frame, which starts at `self.position`.
    fn on_frame(&mut self, frame: &[f32]) -> Option<Segment> {
        let closed = self.decide(frame);
        self.position += frame.len() as u64;
        closed
    }

    fn decide(&mut self, frame: &[f32]) -> Option<Segment> {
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
                // The frames just before this one, back to back.
                self.current = self.vad.drain_prefill();
                self.prefill_len = self.current.len();
                self.current_start = self.position.saturating_sub(self.prefill_len as u64);
            }
            self.current.extend_from_slice(frame);
            if self.current.len() >= self.max_samples {
                // Still talking: cut between two words, and carry on in a
                // new segment that starts with what came after the cut.
                let cut = self.quietest_cut();
                let rest = self.current.split_off(cut);
                let seg = self.take(0);
                self.current = rest;
                self.current_start += cut as u64;
                self.prefill_len = 0;
                self.after_cut = true;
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

    /// Where to cut the open segment once it reaches the maximum length:
    /// the frame boundary in its last stretch with the least energy on
    /// either side, most likely the gap between two words. A word split
    /// across two segments is decoded in two halves, each without the
    /// other, and comes out wrong in both. A boundary must be clearly
    /// quieter than the stretch (under half its mean energy) to be a
    /// gap; without one, the cut stays at the maximum, as before.
    fn quietest_cut(&self) -> usize {
        let frames = self.current.len() / FRAME;
        let window = CUT_SEARCH_FRAMES.min(self.max_samples / FRAME / 2);
        // Never inside the prefill: the piece before the cut keeps voice.
        let first = frames
            .saturating_sub(window)
            .max(self.prefill_len / FRAME + 1);
        let energy = |i: usize| -> f32 {
            self.current[i * FRAME..(i + 1) * FRAME]
                .iter()
                .map(|s| s * s)
                .sum()
        };
        if first >= frames {
            return self.current.len();
        }
        let mean = (first..frames).map(energy).sum::<f32>() / (frames - first) as f32;
        // Strictly under: a stretch with no energy at all has no gap.
        let gap = mean * 0.5;
        let mut best: Option<(usize, f32)> = None;
        for boundary in first..frames {
            // The frames on either side of it.
            let quiet = (energy(boundary - 1) + energy(boundary)) / 2.0;
            // Of equally quiet boundaries, the latest: longer pieces.
            if quiet < gap && best.is_none_or(|(_, least)| quiet <= least) {
                best = Some((boundary, quiet));
            }
        }
        best.map_or(self.current.len(), |(boundary, _)| boundary * FRAME)
    }

    /// The open segment, unless what it holds of actual voice (less the
    /// prefill and `tail` samples of trailing pause) is too short to be
    /// speech. What follows a cut is speech already, so any voice at all
    /// is kept: dropping it lost the last syllables of a long sentence.
    fn take(&mut self, tail: usize) -> Option<Segment> {
        let samples = mem::take(&mut self.current);
        let voiced = samples.len().saturating_sub(self.prefill_len + tail);
        let least = if mem::take(&mut self.after_cut) {
            1
        } else {
            secs_to_samples(MIN_SEGMENT_SECS)
        };
        (voiced >= least).then_some(Segment {
            start_sample: self.current_start,
            samples,
        })
    }

    /// The open segment, at the end of a recording.
    pub fn finish(&mut self) -> Option<Segment> {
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

fn secs_to_samples(secs: f32) -> usize {
    (secs * RATE as f32) as usize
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
        let secs = closed[0].samples.len() as f32 / RATE as f32;
        // 2 s of tone, plus prefill and hangover.
        assert!((2.0..3.5).contains(&secs), "segment was {secs} s");
        assert!(s.quiet_secs() > 0.5);
    }

    #[test]
    fn long_speech_is_cut() {
        let mut s = segmenter();
        let closed = s.push(&tone(DEFAULT_MAX_SEGMENT_SECS + 5.0, 0.3));
        assert_eq!(closed.len(), 1);
        assert!(s.finish().is_some(), "the rest stays open until the end");
    }

    #[test]
    fn a_shorter_maximum_cuts_sooner_and_the_pieces_follow_on() {
        let mut s = segmenter().max_segment_secs(12.0);
        let mut closed = s.push(&tone(1.0, 0.0));
        closed.extend(s.push(&tone(30.0, 0.3)));
        closed.extend(s.finish());
        let lengths: Vec<u64> = closed.iter().map(|c| c.samples.len() as u64).collect();
        assert_eq!(closed.len(), 3, "lengths {lengths:?}");
        assert_eq!(closed[0].samples.len(), secs_to_samples(12.0));
        for pair in closed.windows(2) {
            let end = pair[0].start_sample + pair[0].samples.len() as u64;
            assert_eq!(
                pair[1].start_sample, end,
                "a cut piece starts where the last ended"
            );
        }
    }

    #[test]
    fn a_long_sentence_is_cut_in_the_gap_between_two_words() {
        let mut s = segmenter();
        let mut stream = tone(1.0, 0.0);
        stream.extend(tone(DEFAULT_MAX_SEGMENT_SECS - 1.5, 0.3));
        // A breath between two words, a second before the maximum: too
        // short to close the segment, long enough to cut in.
        let gap = stream.len() as u64..(stream.len() + secs_to_samples(0.2)) as u64;
        stream.extend(tone(0.2, 0.0));
        stream.extend(tone(5.0, 0.3));
        let closed = s.push(&stream);
        let first = closed.first().expect("the long sentence is cut");
        let cut = first.start_sample + first.samples.len() as u64;
        assert!(
            gap.contains(&cut),
            "cut at sample {cut}, the gap is {gap:?}"
        );
    }

    #[test]
    fn a_stretch_with_no_energy_is_cut_at_the_maximum() {
        let mut s = segmenter();
        s.current = vec![0.0; secs_to_samples(DEFAULT_MAX_SEGMENT_SECS)];
        assert_eq!(s.quietest_cut(), s.current.len());
    }

    #[test]
    fn what_follows_a_cut_starts_the_next_segment() {
        let mut s = segmenter();
        let mut stream = tone(1.0, 0.0);
        stream.extend(tone(DEFAULT_MAX_SEGMENT_SECS - 1.5, 0.3));
        stream.extend(tone(0.2, 0.0));
        stream.extend(tone(5.0, 0.3));
        stream.extend(tone(2.0, 0.0));
        let closed = s.push(&stream);
        assert_eq!(closed.len(), 2, "the cut piece, then the rest");
        let first_end = closed[0].start_sample + closed[0].samples.len() as u64;
        assert_eq!(closed[1].start_sample, first_end);
        let at = closed[1].start_sample as usize;
        assert_eq!(
            closed[1].samples[..],
            stream[at..at + closed[1].samples.len()],
            "the next segment holds the stream's own audio from the cut"
        );
    }

    #[test]
    fn a_segment_starts_where_its_audio_was_in_the_stream() {
        let mut s = segmenter();
        // Pushed in uneven pieces, as audio arrives.
        let mut stream = tone(2.0, 0.0);
        stream.extend(tone(1.5, 0.3));
        stream.extend(tone(1.5, 0.0));
        let speech_starts = secs_to_samples(2.0);
        let mut closed = Vec::new();
        for piece in stream.chunks(1234) {
            closed.extend(s.push(piece));
        }
        assert_eq!(closed.len(), 1);
        let seg = &closed[0];
        // It starts a little before the voice (the prefill)…
        let lead = speech_starts as u64 - seg.start_sample;
        assert!(lead <= (PREFILL_FRAMES * FRAME) as u64, "lead {lead}");
        // …and its samples are the stream's own, from there.
        let at = seg.start_sample as usize;
        assert_eq!(seg.samples[..], stream[at..at + seg.samples.len()]);
    }

    #[test]
    fn segments_later_in_the_stream_count_from_its_start() {
        let mut s = segmenter();
        let mut stream = tone(1.0, 0.0);
        stream.extend(tone(1.0, 0.3));
        stream.extend(tone(2.0, 0.0));
        stream.extend(tone(1.0, 0.3));
        stream.extend(tone(2.0, 0.0));
        let closed = s.push(&stream);
        assert_eq!(closed.len(), 2);
        for seg in &closed {
            let at = seg.start_sample as usize;
            assert_eq!(seg.samples[..], stream[at..at + seg.samples.len()]);
        }
        let second = closed[1].start_sample as f32 / RATE as f32;
        assert!((3.4..4.0).contains(&second), "second segment at {second} s");
    }

    #[test]
    fn the_end_of_a_cut_sentence_is_kept_however_short() {
        // Speech that runs a little past the cut, by every amount from
        // nothing to most of a second: wherever the cut falls, the words
        // after it are speech, not a click.
        for extra_ms in (0..800).step_by(50) {
            let mut s = segmenter();
            let mut stream = tone(1.0, 0.0);
            stream.extend(tone(
                DEFAULT_MAX_SEGMENT_SECS - 0.5 + extra_ms as f32 / 1000.0,
                0.3,
            ));
            let speech_ends = stream.len() as u64;
            stream.extend(tone(2.0, 0.0));
            let closed = s.push(&stream);
            let last = closed.last().expect("at least the cut piece");
            let last_end = last.start_sample + last.samples.len() as u64;
            assert!(
                last_end >= speech_ends,
                "{extra_ms} ms: {} segments; the last ends at sample {last_end}, the speech at \
                 {speech_ends}",
                closed.len()
            );
        }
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
