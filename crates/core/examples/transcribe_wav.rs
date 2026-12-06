//! Runs a WAV file through the same path as the microphone: resampling,
//! voice detection, segmenting, the speech model. Prints each segment
//! with where it starts in the file and how long it took, then the
//! whole transcript. `--words` adds each word's time (Parakeet only).
//! `--model canary --lang es` runs Canary, told the speaker uses
//! Spanish. Needs only the `stt` feature, so it also shows the headless
//! use.
//!
//!     cargo run --release -p ramble-core --example transcribe_wav -- talk.wav
//!     cargo run --release -p ramble-core --example transcribe_wav -- talk.wav --model canary --lang es
//!
//! Uses the models from the app's folder (or `RAMBLE_MODELS_DIR`),
//! downloading them first if they are missing.

use std::time::Instant;

use ramble_core::segmenter::{RATE, Segmenter, To16k, best_vad, smoothed};
use ramble_core::{Language, SpeechModel, Transcriber, models};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,ort=warn,transcribe_rs=warn"),
    )
    .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    const USAGE: &str =
        "usage: transcribe_wav <file.wav> [--words] [--model parakeet|canary] [--lang <code>]";
    let words = args.iter().any(|a| a == "--words");
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
    };
    let model = match value("--model").map(String::as_str) {
        None | Some("parakeet") => SpeechModel::Parakeet,
        Some("canary") => SpeechModel::Canary,
        Some(other) => return Err(format!("unknown model {other:?}; {USAGE}").into()),
    };
    let language: Option<Language> = value("--lang").map(|l| l.parse()).transpose()?;
    if model.takes_language() && language.is_none() {
        return Err(format!("{model} needs --lang; {USAGE}").into());
    }
    let mut skip_next = false;
    let path = args
        .iter()
        .find(|a| {
            let flag_value = std::mem::take(&mut skip_next);
            skip_next = matches!(a.as_str(), "--model" | "--lang");
            !flag_value && !a.starts_with("--")
        })
        .ok_or(USAGE)?;

    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels);
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|s| s as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    let mono: Vec<f32> = samples
        .chunks_exact(channels)
        .map(|f| f.iter().sum::<f32>() / channels as f32)
        .collect();
    println!(
        "{path}: {:.1} s at {} Hz",
        mono.len() as f32 / spec.sample_rate as f32,
        spec.sample_rate
    );

    if !models::ready(model) {
        models::ensure(model, &|f, done, total| eprintln!("{f}: {done}/{total}"))?;
    }
    let t = Instant::now();
    let mut transcriber = Transcriber::load(model, &models::dir(model))?;
    println!("{model} loaded in {:.1?}", t.elapsed());
    // Parakeet is never told the language, even when one is given.
    let language = language.filter(|_| model.takes_language());

    let mut resampler = To16k::new(spec.sample_rate)?;
    let mut segmenter = Segmenter::new(smoothed(best_vad()));
    let mut segments = Vec::new();
    // 10 ms pieces, as a sound card delivers them.
    for piece in mono.chunks((spec.sample_rate / 100) as usize) {
        let audio = resampler.push(piece);
        segments.extend(segmenter.push(audio));
    }
    let tail = resampler.flush();
    segments.extend(segmenter.push(&tail));
    segments.extend(segmenter.finish());

    let mut all = Vec::new();
    let mut audio_secs = 0.0;
    let started = Instant::now();
    for (i, seg) in segments.iter().enumerate() {
        let at = seg.start_sample as f32 / RATE as f32;
        let secs = seg.samples.len() as f32 / RATE as f32;
        audio_secs += secs;
        let t = Instant::now();
        let heard = transcriber.transcribe(&seg.samples, language)?;
        println!(
            "[{i}] at {at:.2} s, {secs:.1} s in {:.2?}: {}",
            t.elapsed(),
            heard.text
        );
        if words {
            let offset_ms = seg.start_sample * 1000 / u64::from(RATE);
            for w in &heard.words {
                let start = offset_ms + u64::from(w.start_ms);
                let end = offset_ms + u64::from(w.end_ms);
                println!("      {start:>7} … {end:>7} ms  {}", w.text);
            }
        }
        all.push(heard.text);
    }
    println!(
        "\n{} segments, {audio_secs:.1} s of speech in {:.1?}\n\n{}",
        segments.len(),
        started.elapsed(),
        all.join(" ")
    );
    Ok(())
}
