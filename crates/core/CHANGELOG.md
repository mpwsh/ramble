# ramble-core changelog

ramble-core has its own version, apart from the Ramble app's. Each
release is tagged `core-v<version>`; pin that tag:

```toml
ramble-core = { git = "https://github.com/mpwsh/ramble", tag = "core-v0.3.1", default-features = false, features = ["stt", "llm"] }
```

## Unreleased

Breaking: `Transcriber`, `models` and `Engine` take the speech model.

### Added

- **Canary 1B v2**, a second speech model: the same 25 languages as
  Parakeet, told which one is spoken rather than detecting it. About
  1 GB, from istupakov's ONNX export at a pinned revision; its audio
  front end (`nemo128.onnx`) is Parakeet's, pinned the same way.
- `speech`: `SpeechModel` (`Parakeet`, `Canary`) and `Language` (the 25
  languages, saved as their ISO 639-1 code), both re-exported at the
  crate root.
- `Config::speech_model` and `Config::spoken_language`. Settings files
  without them load as Parakeet, as before.
- `StartOptions`, with `StartOptions::from_config`.
- `models::on_disk(model)`: whether any of its files are on disk, a
  partial download included.

### Changed

- `Transcriber::load(model, dir)` and `Transcriber::transcribe(samples,
  language)`. `language` is `None` for Parakeet and `Some` for Canary;
  the other way round is an `Error::Stt`, so a language is never
  dropped, nor one made up, without a word. `Transcriber::model()`
  says which is loaded. Canary gives no word times: `Transcript::words`
  is empty from it.
- `models::ensure`, `models::delete` and `models::disk_usage` take the
  model; `models::dir(model)` and `models::ready(model)` replace
  `parakeet_dir()` and `parakeet_ready()`. `SPEECH_MODEL_NAME` is gone:
  use `SpeechModel::name()`. `delete` removes the voice detector only
  once no speech model is left.
- `llm::system_prompt` takes the language the speech model was told
  (`None` when it detected it), and says so to the LLM: words said in
  another language may come out spelled as if in that one. The fixed
  part no longer says speech "may mix Spanish and English".
- `Segmenter` cuts speech that runs past the maximum length at the
  quietest moment of its last two seconds (a boundary under half the
  stretch's mean energy), most likely between two words, instead of
  wherever the maximum falls. The rest starts the next segment, so no
  audio is lost or repeated. With no such moment, the cut stays at the
  maximum, as before.
- `Engine::delete_models(model)` unloads that model only if it is the
  one loaded; the other stays in memory.
- `Engine::start(StartOptions)` replaces `start(input_device,
  stop_after_secs)`. `Engine::preload`, `download_models` and
  `delete_models` take the model; the transcription thread keeps one
  model in memory, and lets the other go when the choice changes.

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
