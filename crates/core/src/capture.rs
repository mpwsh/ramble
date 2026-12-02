//! Microphone capture: one cpal input stream, downmixed to mono f32 at
//! the device's own rate and handed to the pipeline over a channel.
//!
//! The stream lives on a thread of its own, since a cpal `Stream` is
//! not `Send` on every platform; dropping [`Capture`] stops that thread
//! and closes the device.

use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};

use crate::Error;

/// What the capture thread sends: audio, or the stream's failure.
pub enum Chunk {
    /// Mono audio at [`Capture::sample_rate`], as the device delivered it.
    Samples(Vec<f32>),
    /// The stream failed; the text is the OS's reason.
    Failed(String),
}

/// An open microphone. Audio arrives on `rx` until this is dropped.
pub struct Capture {
    /// The device's own rate, in Hz.
    pub sample_rate: u32,
    /// The device's name, as the OS gives it.
    pub device_name: String,
    /// Where the audio arrives.
    pub rx: Receiver<Chunk>,
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Names of the input devices, for the settings list.
pub fn input_device_names() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| d.description().ok().map(|desc| desc.name().to_owned()))
        .collect()
}

/// The name of the microphone "System default" means right now.
pub fn default_input_name() -> Option<String> {
    cpal::default_host()
        .default_input_device()?
        .description()
        .ok()
        .map(|d| d.name().to_owned())
}

fn find_device(name: &str) -> Result<cpal::Device, Error> {
    let host = cpal::default_host();
    if !name.is_empty() {
        if let Ok(mut devices) = host.input_devices()
            && let Some(d) = devices.find(|d| d.description().is_ok_and(|desc| desc.name() == name))
        {
            return Ok(d);
        }
        log::warn!("input device {name:?} not found; using the default");
    }
    host.default_input_device()
        .ok_or_else(|| Error::Audio("No microphone found. Connect one, then record again.".into()))
}

/// Opens the microphone named `device` ("" = system default) and starts
/// sending audio. Each callback's samples cross to the caller as their
/// own `Vec`: that one allocation per callback is the price of the
/// channel.
///
/// # Errors
///
/// When there is no microphone, or it can't be opened: the message says
/// what to do (allow it, free it, pick another one).
pub fn start(device: &str) -> Result<Capture, Error> {
    let device_wanted = device.to_owned();
    // ~10 s of 10 ms callbacks: room for the pipeline to fall behind
    // briefly without dropping audio.
    let (tx, rx) = bounded::<Chunk>(1024);
    let (stop_tx, stop_rx) = bounded::<()>(0);
    let (ready_tx, ready_rx) = bounded::<Result<DeviceInfo, Error>>(1);

    let thread = std::thread::Builder::new()
        .name("ramble-capture".into())
        .spawn(move || {
            let stream = match open(&device_wanted, tx) {
                Ok(Opened { stream, info }) => {
                    let _ = ready_tx.send(Ok(info));
                    stream
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            // Parked until the Capture is dropped (the sender closes).
            let _ = stop_rx.recv();
            drop(stream);
        })
        .map_err(|e| Error::Audio(e.to_string()))?;

    let info = ready_rx
        .recv()
        .map_err(|_| Error::Audio("The microphone could not be opened. Record again.".into()))??;
    log::info!("recording from {:?} at {} Hz", info.name, info.sample_rate);
    Ok(Capture {
        sample_rate: info.sample_rate,
        device_name: info.name,
        rx,
        stop: Some(stop_tx),
        thread: Some(thread),
    })
}

/// What the capture thread tells the caller once the device is open.
struct DeviceInfo {
    sample_rate: u32,
    name: String,
}

/// An open, playing stream. The stream stays on the capture thread
/// (it is not `Send` everywhere); only `info` crosses over.
struct Opened {
    stream: cpal::Stream,
    info: DeviceInfo,
}

/// The microphone would not open: say which, and the likely fix for
/// the OS's reason. The reason itself goes to the log.
fn cannot_open(device_name: &str, e: &cpal::Error) -> Error {
    log::warn!("opening {device_name}: {e} ({:?})", e.kind());
    Error::Audio(match e.kind() {
        cpal::ErrorKind::PermissionDenied => format!(
            "Ramble may not use {device_name}. Allow it in your system's privacy \
             settings, then record again."
        ),
        cpal::ErrorKind::DeviceBusy => format!(
            "Another app has {device_name} to itself. Close that app, or turn off \
             its exclusive use of the mic, then record again."
        ),
        cpal::ErrorKind::DeviceNotAvailable => format!(
            "{device_name} is not available. Check that it is connected, then record again."
        ),
        _ => format!(
            "Could not open {device_name}. Pick another microphone in Settings, or \
             restart Ramble and record again."
        ),
    })
}

/// Whether a stream error ends the recording. Glitches (a buffer the
/// app or the OS missed: common when another app shares the mic), a
/// rerouted default device and a refused real-time priority all leave
/// the stream running.
fn is_fatal(kind: cpal::ErrorKind) -> bool {
    !matches!(
        kind,
        cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::RealtimeDenied
    )
}

fn open(name: &str, tx: Sender<Chunk>) -> Result<Opened, Error> {
    let device = find_device(name)?;
    let device_name = device
        .description()
        .map(|d| d.name().to_owned())
        .unwrap_or_else(|_| "microphone".into());
    let supported = device
        .default_input_config()
        .map_err(|e| cannot_open(&device_name, &e))?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.config();
    let rate = config.sample_rate;
    let channels = usize::from(config.channels);

    let stream = match format {
        cpal::SampleFormat::F32 => build::<f32>(&device, &config, channels, tx),
        cpal::SampleFormat::I16 => build::<i16>(&device, &config, channels, tx),
        cpal::SampleFormat::U16 => build::<u16>(&device, &config, channels, tx),
        cpal::SampleFormat::I32 => build::<i32>(&device, &config, channels, tx),
        cpal::SampleFormat::U8 => build::<u8>(&device, &config, channels, tx),
        other => {
            log::warn!("{device_name}: sample format {other}");
            return Err(Error::Audio(format!(
                "Ramble can't read audio from {device_name}. Pick another microphone in Settings."
            )));
        }
    }
    .map_err(|e| cannot_open(&device_name, &e))?;
    stream.play().map_err(|e| cannot_open(&device_name, &e))?;
    Ok(Opened {
        stream,
        info: DeviceInfo {
            sample_rate: rate,
            name: device_name,
        },
    })
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    tx: Sender<Chunk>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let err_tx = tx.clone();
    let mut warned = false;
    let mut glitches: u32 = 0;
    device.build_input_stream::<T, _, _>(
        *config,
        move |data: &[T], _| {
            let mono = downmix(data, channels);
            match tx.try_send(Chunk::Samples(mono)) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}
                Err(TrySendError::Full(_)) => {
                    if !warned {
                        log::warn!("audio queue full; dropping input");
                        warned = true;
                    }
                }
            }
        },
        move |e| {
            if is_fatal(e.kind()) {
                log::error!("input stream: {e}");
                let _ = err_tx.try_send(Chunk::Failed(e.to_string()));
            } else {
                // The first, then every hundredth: a shared mic can glitch
                // often, and each one is harmless.
                glitches += 1;
                if glitches == 1 || glitches.is_multiple_of(100) {
                    log::warn!("input stream, carrying on: {e} (×{glitches})");
                }
            }
        },
        None,
    )
}

/// Interleaved frames of `channels` samples → their mean, as f32.
fn downmix<T>(data: &[T], channels: usize) -> Vec<f32>
where
    T: Copy,
    f32: FromSample<T>,
{
    if channels <= 1 {
        return data.iter().map(|&s| f32::from_sample(s)).collect();
    }
    let scale = 1.0 / channels as f32;
    data.chunks_exact(channels)
        .map(|frame| frame.iter().map(|&s| f32::from_sample(s)).sum::<f32>() * scale)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmixes_stereo_to_mean() {
        let stereo = [0.5f32, -0.5, 1.0, 0.0];
        assert_eq!(downmix(&stereo, 2), vec![0.0, 0.5]);
    }

    #[test]
    fn glitches_do_not_end_a_recording() {
        assert!(!is_fatal(cpal::ErrorKind::Xrun));
        assert!(!is_fatal(cpal::ErrorKind::DeviceChanged));
        assert!(!is_fatal(cpal::ErrorKind::RealtimeDenied));
        assert!(is_fatal(cpal::ErrorKind::DeviceNotAvailable));
        assert!(is_fatal(cpal::ErrorKind::StreamInvalidated));
    }

    #[test]
    fn converts_integer_samples() {
        let mono = [i16::MAX, 0];
        let out = downmix(&mono, 1);
        assert!((out[0] - 1.0).abs() < 1e-3);
        assert_eq!(out[1], 0.0);
    }
}
