# ramble

Talk, stop, and get a summary on your clipboard. A tray app for Windows
and macOS (Linux works too): your speech is transcribed **locally** with
NVIDIA Parakeet TDT 0.6B v3 (25 European languages, Spanish and English
included, on the CPU), then summarized, cleaned up or translated by
Anthropic's Claude, Google's Gemini, OpenAI's GPT, DeepSeek, or a model
running on your own computer, so nothing leaves it.

```
mic ─► 16 kHz ─► Silero VAD ─► segments ─► Parakeet (local) ─► transcript ─► Claude / Gemini / GPT / DeepSeek / local ─► clipboard
```

## Download

Each release has a download for every desktop:

| System | File | |
|---|---|---|
| macOS 14+, Apple silicon | `ramble-v…-macos.dmg` | open it, drag Ramble into Applications |
| Windows 10/11, x64 | `ramble-v…-windows-amd64.zip` | unzip, double-click `ramble.exe` (keep `DirectML.dll` beside it) |
| Windows 11 on ARM | `ramble-v…-windows-arm64.zip` | the same |
| Linux x64 / arm64 (glibc 2.39+: Ubuntu 24.04, Debian 13, Fedora 40 or newer) | `ramble-v…-linux-amd64.tar.gz` / `-arm64` | below |

Unless the release was signed with a Developer ID, macOS refuses the
first launch: System Settings → Privacy & Security → *Open Anyway*.

You can also do
```bash
xattr -dr com.apple.quarantine "/Applications/Ramble.app"
```
It asks for the microphone on the first recording.

On Linux, put `ramble` on your `PATH` and, for the app menu,
`ramble.desktop` in `~/.local/share/applications` and `ramble.png` in
`~/.local/share/icons/hicolor/512x512/apps`. It needs ALSA (or PipeWire's
ALSA plugin) and fontconfig; the tray icon needs a D-Bus session.

## Build and run

Rust 1.88+ (edition 2024). The first build downloads ONNX Runtime
(statically linked, so the binary is self-contained).

```sh
cargo run --release -p ramble
```

On Windows the release build opens no console window and carries the
icon. On macOS, a bare binary always opens in Terminal and has no icon:
make the app instead, and double-click that.

```sh
cargo build --release
NO_DMG=1 packaging/macos/package.sh dev target/release/ramble target/mac
open target/mac/Ramble.app     # or drag it into Applications
```

Without Skia (`--no-default-features`), Slint's software renderer
draws the window; that is how Windows on ARM is built, as Skia has no
prebuilt library for it.

## Releases

Pushing a tag that matches the workspace version (`v0.2.0` for
`version = "0.2.0"`), or creating a release with that new tag, runs
`.github/workflows/release.yml`: format, lints and tests, then builds
for Windows and Linux on x86_64 and arm64 and for Apple silicon Macs,
`Ramble.app` in a disk image, and attaches everything with
`SHA256SUMS` to the release.

- No Intel Mac build: transcription needs ONNX Runtime 1.24, which
  Microsoft does not publish for Intel Macs, and its source repository
  has been offline since 2026-11-18, so it cannot be built either. On an
  Intel Mac, `cargo build` fails the same way.
- Signing: the Mac app is signed ad hoc unless the repository has the
  Developer ID secrets the workflow names; with the App Store Connect
  key too, it is notarized and opens without the warning.
- Icons come from `scripts/icons.py`, which draws them (run it and
  commit the output when the icon changes).

The speech model loads in the background at startup. The first
recording downloads it if it is missing (~670 MB, from
Hugging Face) and the Silero VAD (1.8 MB), or Settings → Models → Speech →
Download now does it ahead of time (Delete frees the space again), into
`%LOCALAPPDATA%\ramble\models` / `~/Library/Application Support/ramble/models`.
Set `RAMBLE_MODELS_DIR` to keep them elsewhere.

Settings → Models → Summary: pick a provider, paste its API key ("Get a
key at …" opens the page that makes one), pick a model (Fetch list asks
the API what's available) → Save. Keys can come from the environment
instead: `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENAI_API_KEY`,
`DEEPSEEK_API_KEY`.

| Provider | Default model | Notes |
|---|---|---|
| Anthropic | `claude-haiku-5-5` | |
| Google | `gemini-3.8-flash` | free tier |
| OpenAI | `gpt-6-luna` | sent with `reasoning_effort: none`; models that refuse it are asked again without |
| DeepSeek | `deepseek-flash` | thinking turned off; the cheapest service |
| On this computer | `qwen3.5:4b` | Ollama, LM Studio or llama.cpp; no key; see below |

OpenAI and DeepSeek share one client (Chat Completions); `OPENAI_BASE_URL`
and `DEEPSEEK_BASE_URL` point it elsewhere, like `ANTHROPIC_BASE_URL`
and `GEMINI_BASE_URL` do for the others.

### Fully local

Install [Ollama](https://ollama.com/download), then in a terminal:

```sh
ollama pull qwen3.5:4b
```

Settings → Models → Summary → Provider: *On this computer*. The server
defaults to Ollama's (`http://localhost:11434/v1`); LM Studio's is
`http://localhost:1234/v1`, and llama.cpp's `llama-server` works too.
Fetch list shows the installed models. Requests go out with
`reasoning_effort: "none"`, so thinking models answer straight away, and
any `<think>…</think>` left in the answer is dropped. A server started
with a key reads it from `RAMBLE_LOCAL_API_KEY`.

On the CPU a 4B model takes several seconds per summary and about 4 GB
of memory next to Parakeet; it is weaker than the services at
translation and at keeping your terms exactly as written.

## Using it

- **Record / pause / resume**: the big round button or the tray menu.
  Text appears as you talk: each stretch of speech is transcribed when
  you pause.
- **Shortcut**: in Settings, click the shortcut field and press a key or
  a combination (F-keys work alone); the default is Ctrl + T. *Press to
  start or pause* (default) works like the big button. *Hold to record*
  records while it is held and stops when it is let go; a tap shorter
  than 0.4 s records nothing and keeps the previous note.
- **Pause** closes the mic and finishes transcribing what you said. The
  transcript is then yours to edit: delete the noise, fix a word, and
  resume. New words are added at the end.
- **Stop** (the square button) ends the session. It sends the transcript
  only when "Send the transcript automatically" is on.
- **Summarize** (in the transcript's corner) sends the transcript, as it
  stands in the window, to the model. Pressed during a session, it stops
  first. The button is named for the output: *Summarize*, *Clean up* or
  *Use transcript*. The clipboard icon in the result's corner copies it.
- **Silence**: stop talking and the session stops after the silence
  timeout (Settings → Recording, default 10 s).
- **Send the transcript automatically** (Settings → Output, on by
  default): whenever recording stops, by Stop, letting go of the
  shortcut, or the silence timeout, the transcript goes to the model.
  Pause never sends. With it and "Copy the result automatically" on,
  you talk, stop, and paste.
- **Output**: *Summary*, *Clean text* (everything you said, tidied) or
  *Transcript only*; **Language** keeps the spoken one or translates.
- With "Copy the result automatically" on (default), you just paste.
- The cogwheel opens Settings: General, Recording, Output, then Models,
  with the summary provider and model, and the speech model last, where
  it can be downloaded, deleted or found on disk. While there is more
  below, the bottom edge fades and a down arrow scrolls on. **Theme**
  (General) is Light, Dark or the same as the system. Closing the window hides it to
  the tray; Quit is in the tray menu.

Settings live in `config.toml` in the user config folder (Settings shows
the path after Save). API keys are stored there in plain text, readable
only by your account.

## Layout

| path | what |
|---|---|
| `crates/core` | the engine, no UI: `capture` (cpal), `segmenter` (resample, VAD, silence clock), `models` (download), `session` (threads, events), `llm` (Anthropic, Gemini, and Chat Completions for OpenAI and DeepSeek), `config` |
| `crates/core/examples/transcribe_wav.rs` | a WAV file through the same path as the mic: handy for testing without talking |
| `crates/desktop` | the Slint window, tray and global shortcut |

The engine is UI-agnostic on purpose: the LAN server for the phone app
goes on top of `ramble-core` the same way the desktop does.

## Checks

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo run --release -p ramble-core --example transcribe_wav -- talk.wav
```

What was verified on Linux, under a virtual display: the full app flow
(record → live transcript → auto-stop on silence → summary → clipboard)
with a file-backed ALSA microphone and a mock Anthropic server; the
global shortcut; both API clients' requests and error handling against a
local mock (unit tests); Parakeet + Silero on a mixed English/Spanish
clip (`transcribe_wav`: 20 s of speech in 3.5 s on 2 cores). **Not yet
run on Windows or macOS, and not yet against the real APIs.**

## Notes

- `ort` is pinned to `=2.0.0-rc.12`: rc.15 changed `Session::builder`
  and `transcribe-rs` 0.3.12 doesn't build against it yet.
- Text is IBM Plex Sans and Plex Mono, built into the binary, drawn by
  Skia on every platform, so it looks the same on Windows, macOS and
  Linux. The default weight is Medium: Regular read thin at 12–14 px.
- macOS: run from a terminal, the mic permission prompt is for the
  terminal app. A bundled `.app` needs `NSMicrophoneUsageDescription`
  in its `Info.plist`.
- Windows: the exe has no embedded icon yet (the window and tray do).
- Linux: the tray needs a D-Bus session (StatusNotifier); without one
  the app runs with the window only.

## Licenses

Code: Apache-2.0. Parakeet TDT 0.6B v3: CC-BY-4.0, © NVIDIA, ONNX export
by [onnx-asr](https://github.com/istupakov/onnx-asr). Silero VAD: MIT.
IBM Plex fonts: SIL Open Font License 1.1, © IBM Corp., unmodified
(`crates/desktop/assets/fonts/OFL.txt`).
