# ramble

Talk, stop, and paste. Ramble is a tray app for Windows, macOS and
Linux: it transcribes your speech **on your computer** with NVIDIA
Parakeet TDT 0.6B v3 (25 European languages, English and Spanish
included; it detects the language) or Canary 1B v2 (the same languages;
you pick the one you speak), then turns the transcript into a summary, clean text or a
translation with Claude, Gemini, GPT, DeepSeek or a model running
locally, and puts the result on your clipboard.

```
mic ─► 16 kHz ─► Silero VAD ─► segments ─► Parakeet or Canary (local) ─► transcript ─► Claude / Gemini / GPT / DeepSeek / local ─► clipboard
```

## Download

Every release has a download for each desktop:

| System | File | |
|---|---|---|
| macOS 14+, Apple silicon | `ramble-v…-macos.dmg` | Open it and drag Ramble into Applications |
| Windows 10/11, x64 | `ramble-v…-windows-amd64.zip` | Unzip and double-click `ramble.exe`. Keep `DirectML.dll` beside it |
| Windows 11, ARM64 | `ramble-v…-windows-arm64.zip` | The same |
| Linux x64 / ARM64, glibc 2.39+ (Ubuntu 24.04, Debian 13, Fedora 40 or newer) | `ramble-v…-linux-amd64.tar.gz` / `-arm64.tar.gz` | See below |

**macOS** opens a release that isn't signed with a Developer ID only
after you allow it: System Settings → Privacy & Security → *Open
Anyway*. Or, in Terminal:

```sh
xattr -dr com.apple.quarantine /Applications/Ramble.app
```

Ramble asks for the microphone the first time you record.

**Linux**: put `ramble` on your `PATH`. For the app menu, copy
`ramble.desktop` to `~/.local/share/applications` and `ramble.png` to
`~/.local/share/icons/hicolor/512x512/apps`. Ramble needs ALSA (or
PipeWire's ALSA plugin) and fontconfig; the tray icon needs a D-Bus
session.

**Updates**: each time Ramble opens, it asks GitHub for the latest
release, once. When there's a newer one, a banner at the top offers it:
*Update and restart* downloads it, checks it against the release's
`SHA256SUMS` (and, in builds that carry the release key, the signature
on it), puts it in place of the running app and starts it again once
nothing is being recorded or written. *Not now* hides the banner until the next start.
Ramble updates itself where it is, so its folder must be writable: put
it in your home folder rather than `Program Files`. If an update fails,
the banner links to the download page. Set `RAMBLE_NO_UPDATE_CHECK=1` to
turn the check off.

**One copy at a time**: opening Ramble while it runs, from the tray
or not, brings up the running one instead of starting another.

## Set up

Open Settings with the cogwheel, at the top right in the title bar.

**Result model** (Settings → Models → Result): pick a provider, paste
its API key and save. *Get a key at …* under the key field opens the
page that makes one, and *Show models* lists the models the key can
use, to pick from.
A key can also come from the environment: `ANTHROPIC_API_KEY`,
`GEMINI_API_KEY`, `OPENAI_API_KEY` or `DEEPSEEK_API_KEY`.

| Provider | Default model | Notes |
|---|---|---|
| Anthropic Claude | `claude-haiku-5-5` | |
| Google Gemini | `gemini-3.8-flash` | Has a free tier |
| OpenAI | `gpt-6-luna` | Sent with `reasoning_effort: none`; a model that refuses it is asked again without it |
| DeepSeek | `deepseek-flash` | Thinking turned off; the cheapest service |
| On this computer (Ollama, LM Studio) | `qwen3.5:4b` | No key, nothing leaves your computer; see below |

**Speech model** (Settings → Models → Speech): it loads in the
background when Ramble starts. If it is missing, your first recording
downloads it (about 670 MB from Hugging Face, plus the 1.8 MB Silero
VAD); *Download now* does that ahead of time, and *Delete model* frees the
space again, after asking. A download that breaks off carries on where it stopped,
and each file is checked against its known SHA-256 before use. It is kept in `%LOCALAPPDATA%\ramble\models`,
`~/Library/Application Support/ramble/models` or
`~/.local/share/ramble/models`; set `RAMBLE_MODELS_DIR` to keep it
elsewhere.

### Summaries on your computer

[Install Ollama](https://ollama.com/download), then in a terminal:

```sh
ollama pull qwen3.5:4b
```

In Settings → Models → Result, choose *On this computer (Ollama, LM
Studio)*. The server address starts as Ollama's,
`http://localhost:11434/v1`; LM Studio's is `http://localhost:1234/v1`,
and llama.cpp's `llama-server` works too. *Show models* lists the models
you have installed.

Requests ask the model not to think out loud (`reasoning_effort:
"none"`), and any `<think>…</think>` left in an answer is dropped. A
server started with a key reads it from `RAMBLE_LOCAL_API_KEY`.

On the CPU, a 4B model takes several seconds per summary and about 4 GB
of memory next to Parakeet. It is weaker than the services at
translation and at keeping your terms exactly as you said them.

## Use it

- **Record, pause, resume**: the round button at the top left, under
  the header, or the tray menu. Text appears as you talk; each stretch
  of speech is transcribed when you pause.
- **Shortcut**: Ctrl + Alt + Space by default (Control + T on macOS,
  where Ctrl means the Control key, not Command). To change it, click the shortcut
  field in Settings and press a key or a combination: any of Ctrl,
  Alt (Option), Shift and Cmd (Win) with a key, or an F-key on its own. *Press to start and pause* (the default) works like the round
  button. *Press to start and stop* starts on one press and stops on the
  next, which sends the transcript when sending is automatic. *Hold to
  record* records while the shortcut is held and stops
  when you let go; a tap shorter than 0.4 s records nothing and keeps
  the previous note.
- **Pause** closes the mic and finishes transcribing. The transcript is
  then yours to edit: delete the noise, fix a word, and resume. New
  words go at the end.
- **Stop** (the square button, beside it) ends the recording. It's
  always there, and usable during a recording. While a result is being
  written, it stops that instead.
- Beside them: what's happening, and under it the time recorded and
  when silence will stop it; before a recording, the shortcut. The line
  along the foot of that row is the mic's level while it records.
- The mic in use is named at the bottom left, in the status bar. Click
  it to pick another; the next recording uses it, and it is saved at
  once.
- When something goes wrong, a banner at the top says what and what to
  do. It stays until the next thing happens, or you close it.
- **Silence**: after 10 seconds without speech, recording stops by
  itself (Settings → Recording).
- **Send the transcript automatically** (Settings → General, on by
  default) sends the transcript to the model whenever recording stops:
  Stop, letting go of the shortcut, or the silence timeout. Pause never
  sends. With *Copy the result automatically*, just below it, on as
  well, you talk, stop and paste.
- **Send**, beside *Language*, sends the transcript as it
  stands in the window, once recording is paused or stopped. To get something else from the same words, pick
  another prompt and press Send again.
- **Prompt** and **Language**, between the transcript and the result:
  the prompt says what to make of what you said (see below), and the
  language keeps the one you spoke or translates. Each opens a list to
  choose from. **Edit**, beside *Prompt* (or **Edit prompts** at the
  foot of the prompt list), opens the picked prompt in Settings, ready
  to change.
- **Copy**: the clipboard icon at the top right of *Transcript* and
  *Result* copies that box.
- **Model**, at the top of the result box: picks who writes the next
  result. It lists each service you have a key for, at the model chosen
  in Settings, and every model on your local server while it is running
  (Ramble looks for it at startup, after you save settings, and every
  30 seconds while its window is open).
- **Tokens**, at the bottom right: what the last result took,
  as the service counted them, and the total for every result since
  Ramble started (it starts at zero each time).
- **Settings**, the gear at the top right, opens the settings with its
  sections down the left: General, Recording, Prompts and Models. Its
  buttons sit in a strip at the bottom that stays put while the page
  scrolls: *Close* when nothing has changed; *Discard changes* and
  *Save* once something has. The back arrow, or Escape, leaves too; with
  changes it asks whether to save them, close without them, or keep
  editing. **Theme** (General) is System, Light or Dark, and shows at
  once.
- Closing the window hides Ramble in the tray. Quit is in the tray menu.

Settings are kept in `config.toml` in your config folder; the log
(`ramble.log` in your local data folder) names the path when you save.
A file Ramble can't read is kept aside as `config.toml.bad` and Ramble
starts with the defaults, saying so. API keys are stored there in plain text,
readable only by your account.

## Prompts and vocabulary

Settings → Prompts holds both.

**Vocabulary** is one list of words the speech model gets wrong,
spelled the way you want them: `LiteLLM, Kubernetes, kubectl`. It goes
with every prompt, so "Light Telem" comes back as LiteLLM whichever you
pick.

**Prompts** say what to make of what you said. Ramble comes with
*Summary*, *Clean text* (everything you said, tidied, nothing cut),
*Agent tasks*, *Meeting notes*, *Message* and *Commit message*. Edit
them, add your own, delete what you don't use; *Restore built-in
prompts* puts the originals back and keeps yours. Write a prompt as you
would ask a person:

```
Write it as my standup update: Yesterday, Today, Blockers. One line each, no names.
```

Ramble already asks every prompt to be written as you, in the first
person, in the language you picked, without a title or a preamble, so
a prompt only needs to say what it is for. [More examples and
tips](docs/instructions.md).

Settings from before prompts carry over: the old output mode becomes
the picked prompt, and old *Style and vocabulary* text becomes a prompt
called *My instructions*, on top of the task it was used with.

## Build from source

Rust 1.95 or newer (edition 2024). The first build downloads ONNX
Runtime and links it into the binary, so `ramble` needs no separate
install (on Windows, `DirectML.dll` sits beside it).

```sh
cargo run --release -p ramble
```

The release build on Windows opens no console window and carries the
icon. On macOS, double-clicking a bare binary always opens Terminal, so
build the app and open that:

```sh
cargo build --release
NO_DMG=1 packaging/macos/package.sh dev target/release/ramble target/mac
open target/mac/Ramble.app     # or drag it into Applications
```

Built with `--no-default-features`, Ramble draws with Slint's software
renderer instead of Skia. That is how the Windows ARM64 build is made,
as Skia has no prebuilt library for it.

## Releases

Push a tag that matches the workspace version (`v0.2.0` for
`version = "0.2.0"`), or create a release with that new tag.
`.github/workflows/release.yml` then checks formatting, lints and
tests (`ci.yml`, which also runs on every push), builds Windows and Linux for x64 and ARM64 and the macOS app for
Apple silicon, and attaches every download with `SHA256SUMS` to the
release. The newest release (not a pre-release or a draft) is what
running copies update to; `ramble-v…-macos.zip` is there for them, as
an app can't install a disk image. The repository must be public:
GitHub serves a private one's downloads only with a token.

- **No Intel Mac build.** Transcription needs ONNX Runtime 1.24, which
  Microsoft doesn't publish for Intel Macs, and its source repository
  has been offline since 2026-11-18, so it can't be built either. On an
  Intel Mac, `cargo build` fails for the same reason.
- **Update signing** (optional). With the repository variable
  `RAMBLE_UPDATE_PUBLIC_KEY` set, the builds carry that minisign key and
  install only updates whose `SHA256SUMS` it signed; the secret
  `MINISIGN_SECRET_KEY` (and `MINISIGN_PASSWORD`, if the key has one)
  lets the workflow sign each release. Set all of them or none. Make
  the key pair yourself, on your own machine:
  `minisign -G -p ramble.pub -s ramble.key` (add `-W` for a key without
  a password). Keep `ramble.key` out of the repository.
- **Signing.** The Mac app is signed ad hoc unless the repository has
  the Developer ID secrets named in the workflow. With the App Store
  Connect key as well, it is notarized and opens without the warning.
- **Icons** come from `scripts/icons.py`, which draws them. When the icon
  changes, run it and commit the output.

## Layout

| Path | What |
|---|---|
| `crates/core` | The engine, no UI, versioned on its own (`CHANGELOG.md`, tags `core-v…`): `capture` (cpal), `segmenter` (resample, VAD, timed segments, silence clock), `models` (download), `Transcriber` (Parakeet with word times, or Canary told the language), `speech` (model and language choices), `session` (threads, events), `llm` (Anthropic, Gemini, and Chat Completions for OpenAI, DeepSeek and local servers), `config`. Features: `capture` (default) brings in `stt` and `llm`; a server takes `default-features = false, features = ["stt", "llm"]` |
| `crates/core/examples/transcribe_wav.rs` | Runs a WAV file through the same path as the mic, for testing without talking; `--words` prints each word's time |
| `crates/core/examples/headless_check.rs` | Checks a machine can run the headless build; CI runs it on Debian 13 (Linux needs glibc 2.38+, see the core's CHANGELOG) |
| `crates/desktop` | The Slint window, tray and global shortcut; `update` (GitHub Releases) and `instance` (one copy at a time) |
| `crates/desktop/ui` | The window: `theme` (colours, spacing, type), `controls`, `dialogs`, `transport` (record, stop, level), `window` (header and title bar) and `app` (the record page and the settings sheet) |
| `packaging/` | `Ramble.app` (macOS) and the `.desktop` entry (Linux) |
| `docs/instructions.md` | Examples and tips for prompts |

The engine has no UI on purpose: a LAN server for a phone app will sit
on top of `ramble-core` the same way the desktop app does.

## Checks

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo run --release -p ramble-core --example transcribe_wav -- talk.wav
```

- **Tested on Linux, under a virtual display**:
  - the whole flow (record, live transcript, stop on silence, summary,
    clipboard), with a file-backed ALSA microphone and stand-in servers
    for Claude, DeepSeek and Ollama
  - every provider's requests and errors, in unit tests
  - the global shortcut and the settings
  - both renderers
  - Parakeet and Silero on a mixed English and Spanish clip (20 s of
    speech in 3.5 s on 2 cores)
- **Used on macOS** (Apple silicon) with Gemini, Claude Haiku and Ollama.
- **Windows**: not yet tried by hand.

## Notes

- `ort` is pinned to `=2.0.0-rc.12`: rc.15 changed `Session::builder`,
  and `transcribe-rs` 0.3.12 doesn't build against it yet.
- Text is set in IBM Plex Sans and Plex Mono, built into the binary and
  drawn by Skia on every platform, so it looks the same everywhere. The
  default weight is Medium, because Regular read thin at 12–14 px.
- macOS: Ramble.app asks for the microphone itself. Started from a
  terminal instead, the bare binary's mic prompt is for the terminal
  app.
- Linux: the tray icon needs a D-Bus session (StatusNotifier). Without
  one, Ramble runs with its window only.
- Title bar: on macOS and Windows the app draws the title bar, on the
  window's own background; drag it to move the window, double-click it
  to maximize. On macOS the system's buttons stay on the left; on Windows the window has no
  system frame, and Ramble draws minimize, maximize and close itself,
  with Windows 11's shadow and rounded corners kept. Linux keeps the
  system's title bar above the header (`RAMBLE_OWN_TITLEBAR=1` draws
  the Windows one instead).
- The look takes a few things from the Nokia N9's (MeeGo Harmattan)
  guidelines, at a desktop's size: one quiet highlight colour, switches,
  group headers with a rule, and dialogues to choose in or to answer.
  The title bar, the record row, the status bar and the dialogues use
  the window's own colours. `crates/desktop/ui/theme.slint` holds every
  colour and size.
- Logs: each run writes `ramble.log`, and keeps the previous run's as
  `ramble.old.log`. They're in `%LOCALAPPDATA%\ramble` on Windows,
  `~/Library/Application Support/ramble` on macOS and
  `~/.local/share/ramble` on Linux. Set `RUST_LOG=debug` for more.
- Sharing the mic: Ramble opens it in shared mode, so it records while a
  call app is using the same mic. It fails only when the other app has
  taken the mic for itself (exclusive mode), or has muted the device
  itself rather than just its own call.

## Licenses

Code: Apache-2.0. Parakeet TDT 0.6B v3 and Canary 1B v2: CC-BY-4.0,
© NVIDIA, ONNX exports by [onnx-asr](https://github.com/istupakov/onnx-asr). Silero VAD: MIT.
IBM Plex fonts: SIL Open Font License 1.1, © IBM Corp., unmodified
(`crates/desktop/assets/fonts/OFL.txt`).
