//! Runs a WAV file through the same path as the microphone: resampling,
//! voice detection, segmenting, Parakeet. Prints each segment with where
//! it starts in the file and how long it took, then the whole
//! transcript. `--words` adds each word's time. Needs only the `stt`
//! feature, so it also shows the headless use.
//!
//!     cargo run --release -p ramble-core --example transcribe_wav -- talk.wav
//!
//! Uses the models from the app's folder (or `RAMBLE_MODELS_DIR`),
//! downloading them first if they are missing.

use std::time::Instant;

use ramble_core::segmenter::{RATE, Segmenter, To16k, best_vad, smoothed};
use ramble_core::{Transcriber, models};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,ort=warn,transcribe_rs=warn"),
    )
    .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words = args.iter().any(|a| a == "--words");
    let path = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .ok_or("usage: transcribe_wav <file.wav> [--words]")?;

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

    if !models::parakeet_ready() {
        models::ensure(&|f, done, total| eprintln!("{f}: {done}/{total}"))?;
    }
    let t = Instant::now();
    let mut transcriber = Transcriber::load(&models::parakeet_dir())?;
    println!("model loaded in {:.1?}", t.elapsed());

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
        let heard = transcriber.transcribe(&seg.samples)?;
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
