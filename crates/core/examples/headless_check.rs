//! Checks that ramble-core works on this machine without a desktop: a
//! server's image, say. CI runs it on Debian 13 (see ci.yml). Linux
//! needs glibc 2.38 or newer, for ONNX Runtime.
//!
//!     cargo run -p ramble-core --no-default-features --features stt,llm \
//!         --example headless_check [-- --speech]
//!
//! 1. Downloads the voice detector (1.8 MB) over HTTPS, which needs the
//!    system's certificates (`ca-certificates` on Debian).
//! 2. Loads it, which starts ONNX Runtime, and runs it on a few frames.
//! 3. With `--speech`, also downloads Parakeet (~670 MB) and transcribes
//!    a second of silence.
//!
//! Set `RAMBLE_MODELS_DIR` to keep the models somewhere else. Exits
//! with an error at the first step that fails.

use std::time::Instant;

use ramble_core::segmenter::{FRAME, RATE, Segmenter, silero_vad, smoothed};
use ramble_core::{Transcriber, models};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,ort=warn,transcribe_rs=warn"),
    )
    .init();
    let speech = std::env::args().any(|a| a == "--speech");
    println!("models in {}", models::models_dir().display());

    let t = Instant::now();
    models::ensure_vad(&|_, _, _| {})?;
    println!("ok  voice detector on disk ({:.1?})", t.elapsed());

    let t = Instant::now();
    let mut vad = silero_vad()?;
    let quiet = vad.is_speech(&[0.0; FRAME])?;
    println!(
        "ok  ONNX Runtime runs Silero ({:.1?}; silence is speech: {quiet})",
        t.elapsed()
    );

    let mut segmenter = Segmenter::new(smoothed(vad)).max_segment_secs(12.0);
    let closed = segmenter.push(&vec![0.0; RATE as usize * 2]);
    println!(
        "ok  segmenter: {} segments in 2 s of silence, quiet for {:.1} s",
        closed.len(),
        segmenter.quiet_secs()
    );

    if speech {
        let t = Instant::now();
        models::ensure(&|_, _, _| {})?;
        let mut transcriber = Transcriber::load(&models::parakeet_dir())?;
        println!("ok  Parakeet loaded ({:.1?})", t.elapsed());
        let heard = transcriber.transcribe(&vec![0.0; RATE as usize])?;
        println!("ok  transcribed 1 s of silence: {:?}", heard.text);
    }
    println!("all checks passed");
    Ok(())
}
