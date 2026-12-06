//! The engine: one controller thread that records, pauses, resumes and
//! stops a session, and one transcription thread that keeps the speech
//! model loaded between sessions.
//!
//! The UI talks to it with [`Engine::start`], [`Engine::pause`],
//! [`Engine::resume`], [`Engine::stop`] and [`Engine::summarize`];
//! everything comes back as [`Event`]s through the sink given to
//! [`Engine::new`], called on the engine's threads.
//!
//! The transcript belongs to the UI: the engine sends each new piece as
//! [`Event::Text`] and never sends the whole text back, so whatever the
//! person deleted or fixed while paused stays deleted and fixed.
//! Stopping never calls the LLM; [`Engine::summarize`] does, with the
//! transcript the UI hands it. The request runs on a thread of its own,
//! so the controller stays free: [`Engine::stop`] drops a request that
//! is taking too long, and [`Engine::start`] records at once.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, never, select, unbounded};
use transcribe_rs::vad::Vad;

use crate::capture::{self, Chunk};
use crate::config::{Config, MIN_SILENCE_STOP_SECS};
use crate::llm;
use crate::models;
use crate::segmenter::{Segmenter, To16k, best_vad, smoothed};
use crate::speech::{Language, SpeechModel};
use crate::{Error, Transcriber};

/// Where the engine is; each change arrives as [`Event::State`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No session: ready to record or to summarize.
    Idle,
    /// Downloading or loading models, opening the mic.
    Preparing,
    /// Recording.
    Listening,
    /// A session is open but the mic is closed; the transcript can be
    /// edited before resuming.
    Paused,
    /// The mic just closed; the last words are being transcribed.
    Finishing,
    /// Waiting for the LLM. [`Engine::stop`] gives up on it;
    /// [`Engine::start`] gives up on it and records.
    Summarizing,
}

/// Why a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// The person stopped it.
    Asked,
    /// Nobody spoke for the silence timeout.
    Silence,
    /// The microphone failed or went away.
    Failed,
}

/// What the engine tells the UI.
#[derive(Debug, Clone)]
pub enum Event {
    /// The engine moved to another [`State`].
    State(State),
    /// A line for the status bar.
    Status(String),
    /// The microphone a recording opened, by the name the OS gives it.
    Mic(String),
    /// Mic level 0..1, about ten times a second while listening.
    Level(f32),
    /// Seconds without speech, once a second while listening.
    /// (The level, above, comes ten times a second: a UI that isn't
    /// showing can drop it.)
    Quiet {
        /// Seconds since speech was last heard.
        secs: u32,
        /// The silence timeout: recording stops when `secs` reaches it.
        stop_at: u32,
    },
    /// A newly transcribed piece, to append to the transcript.
    Text(String),
    /// The session ended and every piece has been sent.
    Stopped {
        /// Why it ended.
        reason: StopReason,
        /// Whether any speech was transcribed in the whole session.
        heard_speech: bool,
    },
    /// What the model made of the transcript, ready to copy, and the
    /// tokens it took when the provider said.
    Result {
        /// The text.
        text: String,
        /// Tokens in and out.
        usage: Option<llm::Usage>,
    },
    /// A model download moved on: "Downloading the speech model, part 1
    /// of 4: 120 of 622 MB".
    ModelProgress(String),
    /// The models on disk changed (downloaded or deleted): look again.
    ModelsChanged,
    /// A download or delete asked for from the settings failed; the
    /// text says what to do. Shown there, not in the status line.
    ModelError(String),
    /// The speech model is loaded: the next recording starts at once.
    ModelReady,
    /// Something failed; the text says what to do about it.
    Error(String),
}

/// Where events go. Called on the engine's threads, so a UI hands each
/// event over to its own loop.
pub type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// What a recording runs with. [`StartOptions::from_config`] takes it
/// from the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOptions {
    /// The microphone by name; "" for the system default.
    pub input_device: String,
    /// It stops by itself after this long without speech (at least
    /// [`MIN_SILENCE_STOP_SECS`]).
    pub stop_after_secs: u32,
    /// Which speech model transcribes it.
    pub model: SpeechModel,
    /// The language spoken, for a model that is told it; ignored by one
    /// that detects it.
    pub language: Language,
}

impl StartOptions {
    /// The microphone, silence timeout and speech choice from `cfg`.
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            input_device: cfg.input_device.clone(),
            stop_after_secs: cfg.silence_stop_secs,
            model: cfg.speech_model,
            language: cfg.spoken_language,
        }
    }

    /// The language to tell the model: `None` for one that detects it.
    fn language_hint(&self) -> Option<Language> {
        self.model.takes_language().then_some(self.language)
    }
}

enum Cmd {
    Start(StartOptions),
    Pause,
    Resume,
    Stop,
    Summarize(Box<Result<llm::Request, Error>>),
    Preload(SpeechModel),
    DownloadModels(SpeechModel),
    DeleteModels(SpeechModel),
}

/// The handle the UI keeps. Dropping it closes the command channel,
/// which ends the controller once it is idle; nothing waits for that,
/// so quitting never waits out an LLM call.
pub struct Engine {
    tx: Sender<Cmd>,
}

impl Engine {
    /// Starts the engine's threads; events go to `sink`.
    ///
    /// # Panics
    ///
    /// When the OS cannot start a thread.
    pub fn new(sink: Sink) -> Self {
        let (tx, rx) = unbounded();
        thread::Builder::new()
            .name("ramble-engine".into())
            .spawn(move || Controller::new(sink).run(&rx))
            .expect("the OS starts the engine thread");
        Self { tx }
    }

    /// Starts a session with `options`: its microphone, silence timeout
    /// and speech model, downloaded first if it is missing. A result
    /// still being written is given up.
    pub fn start(&self, options: StartOptions) {
        let _ = self.tx.send(Cmd::Start(options));
    }

    /// Closes the mic but keeps the session: what was said so far is
    /// transcribed first, so it can be edited before [`Engine::resume`].
    pub fn pause(&self) {
        let _ = self.tx.send(Cmd::Pause);
    }

    /// Opens the mic again in the paused session.
    pub fn resume(&self) {
        let _ = self.tx.send(Cmd::Resume);
    }

    /// Ends the session; [`Event::Stopped`] follows once every word is
    /// transcribed. Nothing goes to the LLM. With no session but a
    /// result being written, gives up on the result.
    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }

    /// Sends `transcript` to the LLM with `cfg`'s prompt, language and
    /// provider; [`Event::State`] goes to [`State::Summarizing`] at once,
    /// even when the request can't be made, and the answer comes as
    /// [`Event::Result`] (or [`Event::Error`]), then [`State::Idle`].
    /// Only when no session is open.
    pub fn summarize(&self, cfg: &Config, transcript: String) {
        let request = llm::Request::from_config(cfg, &transcript);
        let _ = self.tx.send(Cmd::Summarize(Box::new(request)));
    }

    /// Loads `model` in the background, if it is on disk, so the next
    /// recording doesn't wait for it; [`Event::ModelReady`] follows. Any
    /// other model loaded is let go. Called at startup, and when the
    /// model is switched.
    pub fn preload(&self, model: SpeechModel) {
        let _ = self.tx.send(Cmd::Preload(model));
    }

    /// Downloads whatever of `model` is missing, now rather than at the
    /// first recording. Progress comes as [`Event::ModelProgress`],
    /// then [`Event::ModelsChanged`]. Only when idle.
    pub fn download_models(&self, model: SpeechModel) {
        let _ = self.tx.send(Cmd::DownloadModels(model));
    }

    /// Deletes `model`'s files, unloading it first if it is the one
    /// loaded; then [`Event::ModelsChanged`]. Only when idle.
    pub fn delete_models(&self, model: SpeechModel) {
        let _ = self.tx.send(Cmd::DeleteModels(model));
    }
}

// ── Transcription worker ───────────────────────────────────────────────

enum Job {
    /// Loads the model if it is not loaded yet (letting another go), and
    /// starts the new session: its language, and its pieces counted from
    /// zero.
    Begin {
        model: SpeechModel,
        language: Option<Language>,
        reply: Sender<Result<(), String>>,
    },
    Segment(Vec<f32>),
    /// Answers, once every segment sent before it is done, with how
    /// many pieces of text the session has produced.
    Flush(Sender<usize>),
    /// Drops `model` if it is the one loaded, so its files can be
    /// deleted; answers once it is gone.
    Unload {
        model: SpeechModel,
        reply: Sender<()>,
    },
    /// Loads the model ahead of the next recording.
    Preload(SpeechModel),
}

/// Loads `model` from the models folder.
fn load_model(model: SpeechModel) -> Result<Transcriber, Error> {
    Transcriber::load(model, &models::dir(model))
}

/// Owns the model; transcribes segments in order.
fn stt_worker(rx: &Receiver<Job>, sink: &Sink) {
    let mut loaded: Option<Transcriber> = None;
    let mut language: Option<Language> = None;
    let mut pieces = 0usize;
    for job in rx {
        match job {
            Job::Begin {
                model,
                language: spoken,
                reply,
            } => {
                pieces = 0;
                language = spoken;
                // One model in memory at a time: the other goes first.
                if loaded.as_ref().is_some_and(|m| m.model() != model) {
                    loaded = None;
                }
                let result = if loaded.is_some() {
                    Ok(())
                } else {
                    match load_model(model) {
                        Ok(m) => {
                            loaded = Some(m);
                            Ok(())
                        }
                        Err(e) => {
                            log::error!("loading {model}: {e}");
                            Err(
                                "Could not load the speech model. Delete it from the models \
                                 folder to download it again."
                                    .to_owned(),
                            )
                        }
                    }
                };
                let _ = reply.send(result);
            }
            Job::Segment(samples) => {
                let Some(m) = loaded.as_mut() else { continue };
                match m.transcribe(&samples, language) {
                    // The words' times are for callers that place them;
                    // the app keeps the text.
                    Ok(heard) => {
                        if !heard.text.is_empty() {
                            pieces += 1;
                            sink(Event::Text(heard.text));
                        }
                    }
                    Err(e) => {
                        log::error!("transcribing a segment: {e}");
                        sink(Event::Error(
                            "Part of the recording could not be transcribed. If it keeps \
                             happening, restart the app."
                                .into(),
                        ));
                    }
                }
            }
            Job::Flush(reply) => {
                let _ = reply.send(pieces);
            }
            Job::Unload { model, reply } => {
                // The other model, if loaded, stays loaded.
                if loaded.as_ref().is_some_and(|m| m.model() == model) {
                    loaded = None;
                }
                let _ = reply.send(());
            }
            Job::Preload(model) => {
                if loaded.as_ref().is_some_and(|m| m.model() == model) || !models::ready(model) {
                    continue;
                }
                loaded = None;
                match load_model(model) {
                    Ok(m) => {
                        loaded = Some(m);
                        sink(Event::ModelReady);
                    }
                    // A recording will try again and say what failed.
                    Err(e) => log::warn!("preloading {model}: {e}"),
                }
            }
        }
    }
}

// ── Controller ─────────────────────────────────────────────────────────

/// An open session. `live` is there while the mic is open, and gone
/// while paused.
struct Session {
    /// The microphone to open again on resume.
    input_device: String,
    stop_after_secs: u32,
    live: Option<Live>,
}

/// A result being written, on its own thread.
struct Pending {
    /// Which request this is: a newer one, or a stop, makes this one's
    /// answer arrive to no one.
    id: u64,
    started: Instant,
}

/// A finished request, from its thread: its id and what came back.
type Done = (u64, Result<llm::Completion, Error>);

/// The open mic and what turns its audio into segments.
struct Live {
    capture: capture::Capture,
    resampler: To16k,
    segmenter: Segmenter,
    last_level: Instant,
    last_quiet_report: u32,
}

struct Controller {
    sink: Sink,
    /// The transcription thread's queue. Dropping it, with the
    /// controller, ends that thread too.
    stt: Sender<Job>,
    /// The voice detector between recordings, so Silero is loaded once
    /// rather than on every start and resume. Dropped when the models
    /// change.
    vad: Option<Box<dyn Vad>>,
}

impl Controller {
    fn new(sink: Sink) -> Self {
        let (stt, stt_rx) = unbounded();
        let worker_sink = sink.clone();
        thread::Builder::new()
            .name("ramble-stt".into())
            .spawn(move || stt_worker(&stt_rx, &worker_sink))
            .expect("the OS starts the transcription thread");
        Self {
            sink,
            stt,
            vad: None,
        }
    }

    fn emit(&self, e: Event) {
        (self.sink)(e);
    }

    fn run(mut self, rx: &Receiver<Cmd>) {
        let mut session: Option<Session> = None;
        let mut summary: Option<Pending> = None;
        let mut next_id = 0u64;
        let (done_tx, done_rx) = unbounded::<Done>();
        loop {
            let audio = session
                .as_ref()
                .and_then(|s| s.live.as_ref())
                .map_or_else(never, |l| l.capture.rx.clone());
            select! {
                recv(rx) -> cmd => match cmd {
                    Ok(Cmd::Start(options)) => {
                        if session.is_none() {
                            if summary.take().is_some() {
                                log::info!("a new recording started: the result is dropped");
                            }
                            session = self.begin(options);
                        }
                    }
                    Ok(Cmd::Pause) => {
                        if let Some(s) = session.as_mut() {
                            self.pause(s);
                        }
                    }
                    Ok(Cmd::Resume) => {
                        if let Some(s) = session.as_mut()
                            && s.live.is_none()
                            && !self.resume(s)
                        {
                            // The mic would not open again: end the session
                            // with what it has.
                            if let Some(s) = session.take() {
                                self.finish(s, StopReason::Failed);
                            }
                        }
                    }
                    Ok(Cmd::Stop) => {
                        if let Some(s) = session.take() {
                            self.finish(s, StopReason::Asked);
                        } else if summary.take().is_some() {
                            log::info!("result given up");
                            self.emit(Event::Status("Stopped".into()));
                            self.emit(Event::State(State::Idle));
                        }
                    }
                    Ok(Cmd::Summarize(request)) => {
                        if session.is_none() {
                            next_id += 1;
                            summary = self.summarize(*request, next_id, &done_tx);
                        }
                    }
                    Ok(Cmd::Preload(model)) => {
                        let _ = self.stt.send(Job::Preload(model));
                    }
                    Ok(Cmd::DownloadModels(model)) => {
                        if session.is_none() && summary.is_none() {
                            self.download_models(model);
                        }
                    }
                    Ok(Cmd::DeleteModels(model)) => {
                        if session.is_none() && summary.is_none() {
                            self.delete_models(model);
                        }
                    }
                    Err(_) => return,
                },
                recv(done_rx) -> done => {
                    // Only the request still waited for: a stopped or
                    // replaced one's answer goes nowhere.
                    if let Ok((id, result)) = done
                        && let Some(pending) = summary.take_if(|p| p.id == id)
                    {
                        self.summarized(&pending, result);
                    }
                },
                recv(audio) -> chunk => {
                    let Some(s) = session.as_mut() else { continue };
                    let Some(live) = s.live.as_mut() else { continue };
                    let stop = match chunk {
                        Ok(Chunk::Samples(samples)) => {
                            self.feed(live, s.stop_after_secs, &samples)
                                .then_some(StopReason::Silence)
                        }
                        Ok(Chunk::Failed(e)) => {
                            log::error!("input stream: {e}");
                            self.emit(Event::Error(
                                "The microphone failed. Check that it is connected, then \
                                 record again."
                                    .into(),
                            ));
                            Some(StopReason::Failed)
                        }
                        Err(_) => {
                            self.emit(Event::Error(
                                "The microphone stopped. Check that it is connected, then \
                                 record again."
                                    .into(),
                            ));
                            Some(StopReason::Failed)
                        }
                    };
                    if let Some(reason) = stop
                        && let Some(s) = session.take()
                    {
                        self.finish(s, reason);
                    }
                },
            }
        }
    }

    /// Models, then the mic. On failure: an error event, back to idle.
    fn begin(&mut self, options: StartOptions) -> Option<Session> {
        self.emit(Event::State(State::Preparing));
        match self.prepare(&options) {
            Ok(live) => {
                self.emit(Event::Mic(live.capture.device_name.clone()));
                self.emit(Event::Status("Listening".into()));
                self.emit(Event::State(State::Listening));
                Some(Session {
                    stop_after_secs: options.stop_after_secs.max(MIN_SILENCE_STOP_SECS),
                    input_device: options.input_device,
                    live: Some(live),
                })
            }
            Err(e) => {
                // The message is for the window; the detail, for the log.
                log::warn!("could not start recording: {e:?}");
                self.emit(Event::Error(e.pointing_to_settings()));
                self.emit(Event::State(State::Idle));
                None
            }
        }
    }

    /// Fetches missing model files, reporting progress both as the
    /// status line and as [`Event::ModelProgress`] for the settings.
    fn fetch_models(&mut self, model: SpeechModel) -> Result<(), Error> {
        let sink = self.sink.clone();
        let result = models::ensure(model, &|file, done, total| {
            // Decimal megabytes, as the "about 670 MB" the app quotes.
            let mb = |b: u64| b as f64 / 1_000_000.0;
            let msg = if total > 0 {
                format!("Downloading {file}: {:.0} of {:.0} MB", mb(done), mb(total))
            } else {
                format!("Downloading {file}: {:.0} MB", mb(done))
            };
            sink(Event::Status(msg.clone()));
            sink(Event::ModelProgress(msg));
        });
        // Silero may be there now: the next recording looks again.
        self.vad.take();
        self.emit(Event::ModelsChanged);
        result
    }

    fn download_models(&mut self, model: SpeechModel) {
        self.emit(Event::State(State::Preparing));
        match self.fetch_models(model) {
            Ok(()) => {
                self.emit(Event::Status("Speech model downloaded".into()));
                let _ = self.stt.send(Job::Preload(model));
            }
            Err(e) => {
                log::warn!("model download: {e:?}");
                self.emit(Event::ModelError(e.to_string()));
                self.emit(Event::Status("Ready to record".into()));
            }
        }
        self.emit(Event::State(State::Idle));
    }

    fn delete_models(&mut self, model: SpeechModel) {
        let (tx, done) = bounded(1);
        let _ = self.stt.send(Job::Unload { model, reply: tx });
        let _ = done.recv();
        // Silero goes with the last speech model, and Windows won't
        // delete a file that is open.
        self.vad.take();
        match models::delete(model) {
            Ok(()) => self.emit(Event::Status(format!("{} deleted", model.name()))),
            Err(e) => {
                log::warn!("deleting {model}: {e:?}");
                self.emit(Event::ModelError(format!(
                    "Could not delete {}. Delete it from the models folder.",
                    model.name()
                )));
            }
        }
        self.emit(Event::ModelsChanged);
    }

    fn prepare(&mut self, options: &StartOptions) -> Result<Live, Error> {
        if !models::ready(options.model) {
            self.fetch_models(options.model)?;
        }
        self.emit(Event::Status("Loading the speech model…".into()));
        let (tx, rx) = bounded(1);
        let _ = self.stt.send(Job::Begin {
            model: options.model,
            language: options.language_hint(),
            reply: tx,
        });
        rx.recv()
            .map_err(|_| Error::Stt("Transcription stopped working. Restart the app.".into()))?
            .map_err(Error::Stt)?;
        self.open_mic(&options.input_device)
    }

    /// Opens `input_device` with a fresh resampler and segmenter, and
    /// the voice detector kept from the last recording, reset.
    fn open_mic(&mut self, input_device: &str) -> Result<Live, Error> {
        let capture = capture::start(input_device)?;
        let resampler = To16k::new(capture.sample_rate)?;
        let vad = match self.vad.take() {
            Some(mut vad) => {
                vad.reset();
                vad
            }
            None => smoothed(best_vad()),
        };
        Ok(Live {
            capture,
            resampler,
            segmenter: Segmenter::new(vad),
            last_level: Instant::now(),
            last_quiet_report: 0,
        })
    }

    /// Feeds audio; true when the silence timeout has run out.
    fn feed(&self, live: &mut Live, stop_after_secs: u32, samples: &[f32]) -> bool {
        let audio = live.resampler.push(samples);
        for seg in live.segmenter.push(audio) {
            let _ = self.stt.send(Job::Segment(seg.samples));
        }
        if live.last_level.elapsed() >= Duration::from_millis(100) {
            live.last_level = Instant::now();
            self.emit(Event::Level(live.segmenter.level()));
        }
        let quiet = live.segmenter.quiet_secs() as u32;
        if quiet != live.last_quiet_report {
            live.last_quiet_report = quiet;
            self.emit(Event::Quiet {
                secs: quiet,
                stop_at: stop_after_secs,
            });
        }
        quiet >= stop_after_secs
    }

    /// Closes the mic, sends what was still open to transcription, and
    /// waits for it, so the transcript is complete before anyone edits it.
    fn close_mic(&mut self, live: Live) {
        let Live {
            capture,
            mut resampler,
            mut segmenter,
            ..
        } = live;
        let rx = capture.rx.clone();
        drop(capture);
        for chunk in rx.try_iter() {
            if let Chunk::Samples(s) = chunk {
                let audio = resampler.push(&s);
                for seg in segmenter.push(audio) {
                    let _ = self.stt.send(Job::Segment(seg.samples));
                }
            }
        }
        let tail = resampler.flush();
        for seg in segmenter.push(&tail) {
            let _ = self.stt.send(Job::Segment(seg.samples));
        }
        if let Some(seg) = segmenter.finish() {
            let _ = self.stt.send(Job::Segment(seg.samples));
        }
        self.vad = Some(segmenter.into_vad());
    }

    /// How many pieces the session has produced, once every segment
    /// sent so far is transcribed.
    fn flush(&self) -> usize {
        let (tx, done) = bounded(1);
        let _ = self.stt.send(Job::Flush(tx));
        done.recv().unwrap_or(0)
    }

    fn pause(&mut self, s: &mut Session) {
        let Some(live) = s.live.take() else { return };
        self.emit(Event::State(State::Finishing));
        self.emit(Event::Level(0.0));
        self.close_mic(live);
        self.emit(Event::Status("Finishing…".into()));
        self.flush();
        self.emit(Event::Status("Paused".into()));
        self.emit(Event::State(State::Paused));
    }

    /// Opens the mic again; false when it would not open.
    fn resume(&mut self, s: &mut Session) -> bool {
        match self.open_mic(&s.input_device) {
            Ok(live) => {
                self.emit(Event::Mic(live.capture.device_name.clone()));
                self.emit(Event::Status("Listening".into()));
                s.live = Some(live);
                self.emit(Event::State(State::Listening));
                true
            }
            Err(e) => {
                log::warn!("could not resume: {e:?}");
                self.emit(Event::Error(e.pointing_to_settings()));
                false
            }
        }
    }

    fn finish(&mut self, s: Session, reason: StopReason) {
        if let Some(live) = s.live {
            self.emit(Event::State(State::Finishing));
            self.emit(Event::Level(0.0));
            self.close_mic(live);
            self.emit(Event::Status("Finishing…".into()));
        }
        let heard_speech = self.flush() > 0;
        match reason {
            StopReason::Silence => {
                let secs = s.stop_after_secs;
                self.emit(Event::Status(format!(
                    "Stopped after {}:{:02} of silence",
                    secs / 60,
                    secs % 60
                )));
            }
            StopReason::Asked => self.emit(Event::Status("Stopped".into())),
            // The error already said what happened.
            StopReason::Failed => {}
        }
        self.emit(Event::Stopped {
            reason,
            heard_speech,
        });
        self.emit(Event::State(State::Idle));
    }

    /// Starts `request` on a thread of its own; its answer comes back
    /// on `done` with `id`. `None` when there is nothing to wait for.
    fn summarize(
        &self,
        request: Result<llm::Request, Error>,
        id: u64,
        done: &Sender<Done>,
    ) -> Option<Pending> {
        self.emit(Event::State(State::Summarizing));
        let request = match request {
            Ok(request) => request,
            Err(e) => {
                self.emit(Event::Error(e.pointing_to_settings()));
                self.emit(Event::State(State::Idle));
                return None;
            }
        };
        self.emit(Event::Status(format!("Asking {}…", request.model)));
        let done = done.clone();
        let spawned = thread::Builder::new()
            .name("ramble-summary".into())
            .spawn(move || {
                // Nobody may be waiting any more: the send just fails.
                let _ = done.send((id, request.run()));
            });
        match spawned {
            Ok(_) => Some(Pending {
                id,
                started: Instant::now(),
            }),
            Err(e) => {
                log::error!("starting the request's thread: {e}");
                self.emit(Event::Error(
                    "Could not send the transcript. Restart the app and run it again.".into(),
                ));
                self.emit(Event::State(State::Idle));
                None
            }
        }
    }

    /// The request's answer, for the UI. Status first: the UI adds
    /// "copied" to it when the result goes to the clipboard. The model is
    /// named under the result.
    fn summarized(&self, pending: &Pending, result: Result<llm::Completion, Error>) {
        match result {
            Ok(llm::Completion {
                text,
                usage,
                truncated,
            }) => {
                let secs = pending.started.elapsed().as_secs_f32();
                self.emit(Event::Status(if truncated {
                    format!("Done in {secs:.1} s · cut short at the model's length limit")
                } else {
                    format!("Done in {secs:.1} s")
                }));
                self.emit(Event::Result { text, usage });
            }
            Err(e) => self.emit(Event::Error(e.pointing_to_settings())),
        }
        self.emit(Event::State(State::Idle));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(model: SpeechModel) -> StartOptions {
        StartOptions::from_config(&Config {
            speech_model: model,
            spoken_language: Language::Es,
            ..Config::default()
        })
    }

    #[test]
    fn canary_is_told_the_spoken_language() {
        assert_eq!(
            options(SpeechModel::Canary).language_hint(),
            Some(Language::Es)
        );
    }

    #[test]
    fn parakeet_is_left_to_detect_the_language() {
        assert_eq!(options(SpeechModel::Parakeet).language_hint(), None);
    }
}
