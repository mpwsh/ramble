//! The local models: where they live, and fetching them on first use.
//!
//! - Parakeet TDT 0.6B v3, int8 ONNX export by istupakov (onnx-asr),
//!   ~670 MB, CC-BY-4.0 (NVIDIA). 25 European languages, with
//!   punctuation and casing.
//! - Silero VAD v4 (MIT), 1.8 MB.
//!
//! Each file downloads to `<name>.part` and is renamed when complete,
//! so an interrupted download never looks finished.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::Error;

const PARAKEET_DIR: &str = "parakeet-tdt-0.6b-v3-int8";
const PARAKEET_BASE: &str =
    "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/main";
/// The files `transcribe_rs::onnx::parakeet::ParakeetModel` loads with
/// `Quantization::Int8`.
const PARAKEET_FILES: [&str; 4] = [
    "encoder-model.int8.onnx",
    "decoder_joint-model.int8.onnx",
    "nemo128.onnx",
    "vocab.txt",
];

const SILERO_FILE: &str = "silero_vad_v4.onnx";
const SILERO_URL: &str = "https://github.com/snakers4/silero-vad/raw/v4.0/files/silero_vad.onnx";

/// `RAMBLE_MODELS_DIR` if set, else `ramble/models` in the user's local
/// data folder (`%LOCALAPPDATA%`, `~/Library/Application Support`).
pub fn models_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("RAMBLE_MODELS_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("ramble")
        .join("models")
}

/// Parakeet's folder inside [`models_dir`].
pub fn parakeet_dir() -> PathBuf {
    models_dir().join(PARAKEET_DIR)
}

/// The Silero VAD model file inside [`models_dir`].
pub fn silero_path() -> PathBuf {
    models_dir().join(SILERO_FILE)
}

/// Whether every Parakeet file is on disk.
pub fn parakeet_ready() -> bool {
    let dir = parakeet_dir();
    PARAKEET_FILES.iter().all(|f| dir.join(f).is_file())
}

/// The speech model's name, as the settings show it.
pub const SPEECH_MODEL_NAME: &str = "Parakeet TDT 0.6B v3";

/// Bytes the downloaded models take, partial downloads included.
pub fn disk_usage() -> u64 {
    fn walk(dir: &Path) -> u64 {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return 0;
        };
        entries
            .flatten()
            .map(|e| match e.file_type() {
                Ok(t) if t.is_dir() => walk(&e.path()),
                Ok(_) => e.metadata().map_or(0, |m| m.len()),
                Err(_) => 0,
            })
            .sum()
    }
    walk(&models_dir())
}

/// Removes the downloaded models; the next recording (or a download)
/// fetches them again. The caller makes sure nothing has them open.
///
/// # Errors
///
/// When a file cannot be removed.
pub fn delete() -> Result<(), Error> {
    let dir = parakeet_dir();
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    let silero = silero_path();
    if silero.exists() {
        std::fs::remove_file(&silero)?;
    }
    Ok(())
}

/// Progress of a download: the file's name, bytes so far, total (0
/// when the server did not say).
pub type Progress<'a> = &'a dyn Fn(&str, u64, u64);

/// Fetches whatever is missing. Silero is optional: if it fails, the
/// caller falls back to the energy VAD.
pub fn ensure(progress: Progress<'_>) -> Result<(), Error> {
    let dir = parakeet_dir();
    std::fs::create_dir_all(&dir)?;
    let parts = PARAKEET_FILES.len();
    for (i, file) in PARAKEET_FILES.iter().enumerate() {
        let dest = dir.join(file);
        if !dest.is_file() {
            let label = format!("the speech model, part {} of {parts}", i + 1);
            download(&format!("{PARAKEET_BASE}/{file}"), &dest, &label, progress)?;
        }
    }
    let silero = silero_path();
    if !silero.is_file()
        && let Err(e) = download(SILERO_URL, &silero, "the voice detector", progress)
    {
        log::warn!("Silero VAD download failed ({e}); using the energy detector");
    }
    Ok(())
}

fn download(url: &str, dest: &Path, label: &str, progress: Progress<'_>) -> Result<(), Error> {
    log::info!("downloading {url}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        // Per read, not for the whole 600 MB.
        .timeout_recv_body(None)
        .build()
        .into();
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| Error::Download(format!("{label}: {e}")))?;
    let total: u64 = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let part = dest.with_extension("part");
    let mut out = std::fs::File::create(&part)?;
    let mut body = resp.body_mut().as_reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    let mut last_report = 0u64;
    progress(label, 0, total);
    loop {
        let n = body
            .read(&mut buf)
            .map_err(|e| Error::Download(format!("{label}: {e}")))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        done += n as u64;
        if done - last_report >= 4 * 1024 * 1024 {
            progress(label, done, total);
            last_report = done;
        }
    }
    out.sync_all()?;
    drop(out);
    if total > 0 && done != total {
        let _ = std::fs::remove_file(&part);
        return Err(Error::Download(format!(
            "{label}: got {done} of {total} bytes"
        )));
    }
    std::fs::rename(&part, dest)?;
    progress(label, done, total.max(done));
    Ok(())
}
