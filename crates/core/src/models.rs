//! The local models: where they live, and fetching them on first use.
//!
//! - Parakeet TDT 0.6B v3, int8 ONNX export by istupakov (onnx-asr),
//!   ~670 MB, CC-BY-4.0 (NVIDIA). 25 European languages, with
//!   punctuation and casing.
//! - Silero VAD v4 (MIT), 1.8 MB.
//!
//! Each file downloads to `<name>.part` and is renamed when complete,
//! so an interrupted download never looks finished. A download that
//! broke off carries on from where it stopped the next time. Files come
//! from a fixed revision and are checked against their SHA-256 before
//! they are used: a changed or damaged file is refused.

use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::Error;

const PARAKEET_DIR: &str = "parakeet-tdt-0.6b-v3-int8";
/// The model repository at the commit that added these files
/// (`b9f397c`, "Upload folder using huggingface_hub"), not `main`,
/// which can move.
const PARAKEET_BASE: &str = "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/b9f397cabffdcdbe8672b9e5af22220c9f66412b";
/// The files `transcribe_rs::onnx::parakeet::ParakeetModel` loads with
/// `Quantization::Int8`, and the SHA-256 Hugging Face lists for each.
/// `vocab.txt` is kept in git, not LFS, and has none listed: the fixed
/// revision is what pins it.
const PARAKEET_FILES: [(&str, Option<&str>); 4] = [
    (
        "encoder-model.int8.onnx",
        Some("6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09"),
    ),
    (
        "decoder_joint-model.int8.onnx",
        Some("eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70"),
    ),
    (
        "nemo128.onnx",
        Some("a9fde1486ebfcc08f328d75ad4610c67835fea58c73ba57e3209a6f6cf019e9f"),
    ),
    ("vocab.txt", None),
];

const SILERO_FILE: &str = "silero_vad_v4.onnx";
const SILERO_URL: &str = "https://github.com/snakers4/silero-vad/raw/v4.0/files/silero_vad.onnx";
const SILERO_SHA256: &str = "a35ebf52fd3ce5f1469b2a36158dba761bc47b973ea3382b3186ca15b1f5af28";

/// How long a download may go without a single byte arriving before it
/// gives up. The whole file may take as long as it takes.
#[cfg(not(test))]
const STALL: Duration = Duration::from_secs(30);
/// Short in tests, which wait it out.
#[cfg(test)]
const STALL: Duration = Duration::from_secs(2);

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
    PARAKEET_FILES.iter().all(|(f, _)| dir.join(f).is_file())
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
/// caller falls back to the energy VAD ([`segmenter::best_vad`](crate::segmenter::best_vad)).
///
/// # Errors
///
/// When a speech model file can't be downloaded, doesn't match its
/// checksum, or can't be written.
pub fn ensure(progress: Progress<'_>) -> Result<(), Error> {
    let dir = parakeet_dir();
    std::fs::create_dir_all(&dir)?;
    let parts = PARAKEET_FILES.len();
    for (i, (file, sha256)) in PARAKEET_FILES.iter().enumerate() {
        let dest = dir.join(file);
        if !dest.is_file() {
            let label = format!("the speech model, part {} of {parts}", i + 1);
            let url = format!("{PARAKEET_BASE}/{file}");
            download(&url, &dest, *sha256, &label, progress)?;
        }
    }
    if let Err(e) = ensure_vad(progress) {
        log::warn!("Silero VAD download failed ({e:?}); using the energy detector");
    }
    Ok(())
}

/// Fetches the voice detector (Silero, 1.8 MB) alone, if it is missing.
/// [`ensure`] does this too, but carries on without it.
///
/// # Errors
///
/// When the file can't be downloaded, doesn't match its checksum, or
/// can't be written.
pub fn ensure_vad(progress: Progress<'_>) -> Result<(), Error> {
    let silero = silero_path();
    if silero.is_file() {
        return Ok(());
    }
    if let Some(dir) = silero.parent() {
        std::fs::create_dir_all(dir)?;
    }
    download(
        SILERO_URL,
        &silero,
        Some(SILERO_SHA256),
        "the voice detector",
        progress,
    )
}

/// Downloads `url` to `dest` by way of `<dest>.part`, carrying on from
/// a `.part` an earlier attempt left, and checks the whole file against
/// `sha256` before it takes `dest`'s name.
fn download(
    url: &str,
    dest: &Path,
    sha256: Option<&str>,
    label: &str,
    progress: Progress<'_>,
) -> Result<(), Error> {
    let fail = |what: &dyn std::fmt::Display| Error::Download(format!("{label}: {what}"));
    let agent: ureq::Agent = crate::net::config()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(STALL))
        // No limit on the whole body (600 MB on a slow line takes a
        // while), but one on each read: a stalled transfer fails.
        .timeout_recv_body(None)
        .timeout_per_read(Some(STALL))
        .build()
        .into();
    let part = dest.with_extension("part");
    let have = std::fs::metadata(&part).map_or(0, |m| m.len());
    let mut request = agent.get(url);
    if have > 0 {
        log::info!("downloading {url}, from byte {have}");
        request = request.header("range", &format!("bytes={have}-"));
    } else {
        log::info!("downloading {url}");
    }
    let mut resp = match request.call() {
        // The part already holds the whole file (a check failed after
        // it, or the rename did): start over.
        Err(ureq::Error::StatusCode(416)) if have > 0 => {
            std::fs::remove_file(&part)?;
            return download(url, dest, sha256, label, progress);
        }
        other => other.map_err(|e| fail(&e))?,
    };
    // 206: the server carries on from `have`. 200: it sends it all
    // again, so the part starts over.
    let resumed = have > 0 && resp.status().as_u16() == 206;
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(!resumed)
        .open(&part)?;
    let mut done = if resumed {
        out.seek(std::io::SeekFrom::End(0))?
    } else {
        0
    };
    let length: u64 = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let total = if length > 0 { done + length } else { 0 };
    let mut body = resp.body_mut().as_reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut last_report = done;
    progress(label, done, total);
    loop {
        let n = body.read(&mut buf).map_err(|e| fail(&e))?;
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
        // Kept: the next attempt carries on from here.
        return Err(fail(&format_args!("got {done} of {total} bytes")));
    }
    if let Some(expected) = sha256 {
        let got = sha256_of(&part)?;
        if got != expected {
            let _ = std::fs::remove_file(&part);
            return Err(fail(&format_args!(
                "checksum {got} is not the expected {expected}"
            )));
        }
    }
    std::fs::rename(&part, dest)?;
    progress(label, done, total.max(done));
    Ok(())
}

/// A file's SHA-256, as lowercase hex.
fn sha256_of(path: &Path) -> Result<String, Error> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    /// A server that answers each connection with the next of
    /// `replies` (raw HTTP), and hands back each request's head.
    fn serve(replies: Vec<Vec<u8>>) -> (String, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let mut heads = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    head.push_str(&line);
                }
                heads.push(head);
                stream.write_all(&reply).unwrap();
            }
            heads
        });
        (base, handle)
    }

    fn reply(status: &str, body: &[u8]) -> Vec<u8> {
        let mut r = format!(
            "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        r.extend_from_slice(body);
        r
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ramble-models-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sha(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    #[test]
    fn a_broken_off_download_carries_on_where_it_stopped() {
        let dir = scratch("resume");
        let dest = dir.join("model.onnx");
        std::fs::write(dest.with_extension("part"), b"hello ").unwrap();
        let (base, seen) = serve(vec![reply("206 Partial Content", b"world")]);
        let expected = sha(b"hello world");
        download(
            &format!("{base}/m"),
            &dest,
            Some(&expected),
            "test",
            &|_, _, _| {},
        )
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello world");
        let heads = seen.join().unwrap();
        assert!(
            heads[0].to_lowercase().contains("range: bytes=6-"),
            "request was: {}",
            heads[0]
        );
    }

    #[test]
    fn a_server_that_ignores_the_range_starts_the_file_over() {
        let dir = scratch("restart");
        let dest = dir.join("model.onnx");
        std::fs::write(dest.with_extension("part"), b"stale bytes").unwrap();
        let (base, seen) = serve(vec![reply("200 OK", b"hello world")]);
        download(
            &format!("{base}/m"),
            &dest,
            Some(&sha(b"hello world")),
            "test",
            &|_, _, _| {},
        )
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello world");
        seen.join().unwrap();
    }

    #[test]
    fn a_file_with_the_wrong_checksum_is_refused() {
        let dir = scratch("checksum");
        let dest = dir.join("model.onnx");
        let (base, seen) = serve(vec![reply("200 OK", b"not the model")]);
        let err = download(
            &format!("{base}/m"),
            &dest,
            Some(&sha(b"the model")),
            "test",
            &|_, _, _| {},
        )
        .unwrap_err();
        assert!(format!("{err:?}").contains("checksum"), "error was {err:?}");
        assert!(!dest.exists(), "a refused file must not look downloaded");
        assert!(!dest.with_extension("part").exists(), "nor be resumed from");
        seen.join().unwrap();
    }

    #[test]
    fn a_stalled_download_gives_up_instead_of_waiting_forever() {
        let dir = scratch("stall");
        let dest = dir.join("model.onnx");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\nfirst");
            // Then nothing, for longer than the test would wait.
            thread::sleep(STALL + Duration::from_secs(10));
        });
        let started = std::time::Instant::now();
        let err = download(&format!("{base}/m"), &dest, None, "test", &|_, _, _| {}).unwrap_err();
        let took = started.elapsed();
        assert!(
            took < STALL + Duration::from_secs(5),
            "waited {took:?}: {err:?}"
        );
        assert!(
            dest.with_extension("part").exists(),
            "what arrived is kept to carry on from"
        );
        drop(server);
    }
}
