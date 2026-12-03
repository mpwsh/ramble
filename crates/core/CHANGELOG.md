# ramble-core changelog

ramble-core has its own version, apart from the Ramble app's. Each
release is tagged `core-v<version>`; pin that tag:

```toml
ramble-core = { git = "https://github.com/mpwsh/ramble", tag = "core-v0.3.1", default-features = false, features = ["stt", "llm"] }
```

## 0.3.1

Ships with Ramble 0.3.0. No API change.

### Fixed

- **`Segmenter`: the words just after a cut were dropped.** A segment
  cut mid-speech at its maximum length carries on in a new one; when
  the speaker stopped within 0.3 s of the cut, that new one was taken
  for a click and thrown away, with the end of the sentence in it.
  What follows a cut is now kept however short.

### Changed

- `HotkeyMode::label()` reads "Press to start and pause" and "Press to
  start and stop" (was "Toggle start / pause", "Toggle start / stop").
- `Debug` for `ProviderSettings` and `llm::Request` shows `[key]` in
  place of the API key, so a `{:?}` in a log can't leak it. Both were
  derived before; code that parsed their `Debug` text would notice.
- Download progress counts decimal megabytes ("640 of 670 MB"), the
  unit of the size the app quotes elsewhere; it used to divide by
  1,048,576 and call the result MB.

## 0.3.0

For use without the desktop app, on a server with its own audio.

### Added

- **Features.** `capture` (default) is the microphone and the `Engine`;
  it brings in `stt` (models, `segmenter`, `Transcriber`) and `llm`
  (`llm`). `default-features = false, features = ["stt", "llm"]` builds
  without cpal or any audio-device library.
- **`Transcriber`.** `Transcriber::load(dir)` loads Parakeet;
  `transcribe(&mut self, &[f32])` returns a `Transcript` with the text
  and each `Word`'s `start_ms` and `end_ms`, counted from the start of
  the audio given. Load it once and transcribe from one thread.
- **`segmenter::Segment`.** Segments carry `start_sample`: where they
  begin in everything given to that segmenter, in 16 kHz samples.
- **`Segmenter::max_segment_secs(secs)`** sets the length at which a
  segment is cut mid-speech (default `DEFAULT_MAX_SEGMENT_SECS`, 30 s).
- **`segmenter::silero_vad()`** loads the voice detector or says why
  it couldn't; `best_vad()` still falls back to the energy detector.
- **`models::ensure_vad()`** fetches only the voice detector (1.8 MB).
- **`Error::pointing_to_settings()`** and
  **`LlmError::pointing_to_settings()`**: the message with the fix
  placed on a Settings page, for an app that has one.
- **`examples/headless_check.rs`**: checks a machine can run the
  headless build (CI runs it on Debian 13).

### Changed (breaking)

- `Segmenter::push` returns `Vec<Segment>` and `Segmenter::finish`
  returns `Option<Segment>`, not raw `Vec<f32>`: use `.samples`.
- `segmenter::MAX_SEGMENT_SECS` is now `DEFAULT_MAX_SEGMENT_SECS`.
- Errors name no app and no Settings page. `LlmError`'s `to_string()`
  reads "… Check the API key." (was "… in Settings."); the old
  `on_settings_page()` is gone, as `to_string()` now says the same.
  A missing API key reads "No Anthropic API key is set. Add one."

### Checked in CI

On every push (`ci.yml`, jobs `debian13-build` and `debian13-run`): the
headless build, made on Debian 13, needs no newer C library than glibc
2.41 nor C++ library than GCC 14's; in a bare `debian:trixie-slim`
with `ca-certificates`, it downloads the voice detector over HTTPS and
ONNX Runtime loads and runs it.

### Platform floor

Linux needs glibc 2.38 or newer: Debian 13, Ubuntu 24.04, Fedora 39,
or later. The ONNX Runtime library that `ort` links (pyke's 1.24.2
build) calls glibc 2.38's `__isoc23_strtol` family, so on Debian 12
(glibc 2.36) or Ubuntu 22.04 (2.35) the link fails with "undefined
symbol: __isoc23_strtoll". This comes with ONNX Runtime, not with
ramble-core's own code.

## 0.2.4 and before

Versioned with the Ramble app; no separate releases.
