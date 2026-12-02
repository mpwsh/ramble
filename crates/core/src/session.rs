//! The engine: one controller thread that records, pauses, resumes and
//! stops a session, and one transcription thread that keeps the
//! Parakeet model loaded between sessions.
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

use std::cell::RefCell;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, never, select, unbounded};
use transcribe_rs::onnx::Quantization;
use transcribe_rs::onnx::parakeet::{ParakeetModel, ParakeetParams};
use transcribe_rs::vad::Vad;

use crate::Error;
use crate::capture::{self, Chunk};
use crate::config::{Config, MIN_SILENCE_STOP_SECS};
use crate::llm;
use crate::models;
use crate::segmenter::{Segmenter, To16k, best_vad, smoothed};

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

enum Cmd {
    Start {
        input_device: String,
        stop_after_secs: u32,
    },
    Pause,
    Resume,
    Stop,
    Summarize(Box<Result<llm::Request, Error>>),
    Preload,
    DownloadModels,
    DeleteModels,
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

    /// Starts a session on `input_device` ("" for the system default)
    /// that stops by itself after `stop_after_secs` without speech (at
    /// least [`MIN_SILENCE_STOP_SECS`]). A result still being written
    /// is given up.
    pub fn start(&self, input_device: String, stop_after_secs: u32) {
        let _ = self.tx.send(Cmd::Start {
            input_device,
            stop_after_secs,
        });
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

    /// Loads the speech model in the background, if it is on disk, so
    /// the first recording doesn't wait for it; [`Event::ModelReady`]
    /// follows. Called at startup.
    pub fn preload(&self) {
        let _ = self.tx.send(Cmd::Preload);
    }

    /// Downloads whatever model files are missing, now rather than at
    /// the first recording. Progress comes as [`Event::ModelProgress`],
    /// then [`Event::ModelsChanged`]. Only when idle.
    pub fn download_models(&self) {
        let _ = self.tx.send(Cmd::DownloadModels);
    }

    /// Unloads the speech model and deletes its files; then
    /// [`Event::ModelsChanged`]. Only when idle.
    pub fn delete_models(&self) {
        let _ = self.tx.send(Cmd::DeleteModels);
    }
}

// ── Transcription worker ───────────────────────────────────────────────

enum Job {
    /// Loads the model if it is not loaded yet, and starts counting the
    /// new session's pieces from zero.
    Begin(Sender<Result<(), String>>),
    Segment(Vec<f32>),
    /// Answers, once every segment sent before it is done, with how
    /// many pieces of text the session has produced.
    Flush(Sender<usize>),
    /// Drops the loaded model, so its files can be deleted; answers once
    /// it is gone.
    Unload(Sender<()>),
    /// Loads the model ahead of the first recording.
    Preload,
}

/// Loads Parakeet from the models folder.
fn load_model() -> Result<ParakeetModel, String> {
    let started = Instant::now();
    let model = ParakeetModel::load(&models::parakeet_dir(), &Quantization::Int8)
        .map_err(|e| e.to_string())?;
    log::info!("Parakeet loaded in {:.1?}", started.elapsed());
    Ok(model)
}

/// Owns the model; transcribes segments in order.
fn stt_worker(rx: &Receiver<Job>, sink: &Sink) {
    let mut model: Option<ParakeetModel> = None;
    let mut pieces = 0usize;
    let params = ParakeetParams::default();
    for job in rx {
        match job {
            Job::Begin(reply) => {
                pieces = 0;
                let result = if model.is_some() {
                    Ok(())
                } else {
                    match load_model() {
                        Ok(m) => {
                            model = Some(m);
                            Ok(())
                        }
                        Err(e) => {
                            log::error!("loading Parakeet: {e}");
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
                let Some(m) = model.as_mut() else { continue };
                let started = Instant::now();
                match m.transcribe_with(&samples, &params) {
                    Ok(r) => {
                        let text = r.text.trim().to_owned();
                        log::debug!(
                            "{:.1} s of audio in {:.2?}: {text:?}",
                            samples.len() as f32 / 16_000.0,
                            started.elapsed()
                        );
                        if !text.is_empty() {
                            pieces += 1;
                            sink(Event::Text(text));
                        }
                    }
                    Err(e) => {
                        log::error!("transcribing a segment: {e}");
                        sink(Event::Error(
                            "Part of the recording could not be transcribed. Restart Ramble \
                             if it keeps happening."
                                .into(),
                        ));
                    }
                }
            }
            Job::Flush(reply) => {
                let _ = reply.send(pieces);
            }
            Job::Unload(reply) => {
                model = None;
                let _ = reply.send(());
            }
            Job::Preload => {
                if model.is_none() && models::parakeet_ready() {
                    match load_model() {
                        Ok(m) => {
                            model = Some(m);
                            sink(Event::ModelReady);
                        }
                        // A recording will try again and say what failed.
                        Err(e) => log::warn!("preloading Parakeet: {e}"),
                    }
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
    vad: RefCell<Option<Box<dyn Vad>>>,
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
            vad: RefCell::new(None),
        }
    }

    fn emit(&self, e: Event) {
        (self.sink)(e);
    }

    fn run(self, rx: &Receiver<Cmd>) {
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
                    Ok(Cmd::Start { input_device, stop_after_secs }) => {
                        if session.is_none() {
                            if summary.take().is_some() {
                                log::info!("a new recording started: the result is dropped");
                            }
                            session = self.begin(input_device, stop_after_secs);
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
                    Ok(Cmd::Preload) => {
                        let _ = self.stt.send(Job::Preload);
                    }
                    Ok(Cmd::DownloadModels) => {
                        if session.is_none() && summary.is_none() {
                            self.download_models();
                        }
                    }
                    Ok(Cmd::DeleteModels) => {
                        if session.is_none() && summary.is_none() {
                            self.delete_models();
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
    fn begin(&self, input_device: String, stop_after_secs: u32) -> Option<Session> {
        self.emit(Event::State(State::Preparing));
        match self.prepare(&input_device) {
            Ok(live) => {
                self.emit(Event::Mic(live.capture.device_name.clone()));
                self.emit(Event::Status("Listening".into()));
                self.emit(Event::State(State::Listening));
                Some(Session {
                    stop_after_secs: stop_after_secs.max(MIN_SILENCE_STOP_SECS),
                    input_device,
                    live: Some(live),
                })
            }
            Err(e) => {
                // The message is for the window; the detail, for the log.
                log::warn!("could not start recording: {e:?}");
                self.emit(Event::Error(e.to_string()));
                self.emit(Event::State(State::Idle));
                None
            }
        }
    }

    /// Fetches missing model files, reporting progress both as the
    /// status line and as [`Event::ModelProgress`] for the settings.
    fn fetch_models(&self) -> Result<(), Error> {
        let sink = self.sink.clone();
        let result = models::ensure(&|file, done, total| {
            let mb = |b: u64| b as f64 / 1_048_576.0;
            let msg = if total > 0 {
                format!("Downloading {file}: {:.0} of {:.0} MB", mb(done), mb(total))
            } else {
                format!("Downloading {file}: {:.0} MB", mb(done))
            };
            sink(Event::Status(msg.clone()));
            sink(Event::ModelProgress(msg));
        });
        // Silero may be there now: the next recording looks again.
        self.vad.borrow_mut().take();
        self.emit(Event::ModelsChanged);
        result
    }

    fn download_models(&self) {
        self.emit(Event::State(State::Preparing));
        match self.fetch_models() {
            Ok(()) => {
                self.emit(Event::Status("Speech model downloaded".into()));
                let _ = self.stt.send(Job::Preload);
            }
            Err(e) => {
                log::warn!("model download: {e:?}");
                self.emit(Event::ModelError(e.to_string()));
                self.emit(Event::Status("Ready to record".into()));
            }
        }
        self.emit(Event::State(State::Idle));
    }

    fn delete_models(&self) {
        let (tx, done) = bounded(1);
        let _ = self.stt.send(Job::Unload(tx));
        let _ = done.recv();
        self.vad.borrow_mut().take();
        match models::delete() {
            Ok(()) => self.emit(Event::Status("Speech model deleted".into())),
            Err(e) => {
                log::warn!("deleting models: {e:?}");
                self.emit(Event::ModelError(
                    "Could not delete the speech model. Delete it from the models folder.".into(),
                ));
            }
        }
        self.emit(Event::ModelsChanged);
    }

    fn prepare(&self, input_device: &str) -> Result<Live, Error> {
        if !models::parakeet_ready() {
            self.fetch_models()?;
        }
        self.emit(Event::Status("Loading the speech model…".into()));
        let (tx, rx) = bounded(1);
        let _ = self.stt.send(Job::Begin(tx));
        rx.recv()
            .map_err(|_| Error::Stt("Transcription stopped working. Restart Ramble.".into()))?
            .map_err(Error::Stt)?;
        self.open_mic(input_device)
    }

    /// Opens `input_device` with a fresh resampler and segmenter, and
    /// the voice detector kept from the last recording, reset.
    fn open_mic(&self, input_device: &str) -> Result<Live, Error> {
        let capture = capture::start(input_device)?;
        let resampler = To16k::new(capture.sample_rate)?;
        let vad = match self.vad.borrow_mut().take() {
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
            let _ = self.stt.send(Job::Segment(seg));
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
    fn close_mic(&self, live: Live) {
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
                    let _ = self.stt.send(Job::Segment(seg));
                }
            }
        }
        let tail = resampler.flush();
        for seg in segmenter.push(&tail) {
            let _ = self.stt.send(Job::Segment(seg));
        }
        if let Some(seg) = segmenter.finish() {
            let _ = self.stt.send(Job::Segment(seg));
        }
        *self.vad.borrow_mut() = Some(segmenter.into_vad());
    }

    /// How many pieces the session has produced, once every segment
    /// sent so far is transcribed.
    fn flush(&self) -> usize {
        let (tx, done) = bounded(1);
        let _ = self.stt.send(Job::Flush(tx));
        done.recv().unwrap_or(0)
    }

    fn pause(&self, s: &mut Session) {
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
    fn resume(&self, s: &mut Session) -> bool {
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
                self.emit(Event::Error(e.to_string()));
                false
            }
        }
    }

    fn finish(&self, s: Session, reason: StopReason) {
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
                self.emit(Event::Error(e.to_string()));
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
                    "Could not send the transcript. Restart Ramble and run it again.".into(),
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
            Err(e) => self.emit(Event::Error(e.to_string())),
        }
        self.emit(Event::State(State::Idle));
    }
}
